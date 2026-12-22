//! The context reading of a Codex run whose log is built from its rollout.
//!
//! A session synced from the Codex CLI has no live stream, so its log held no context
//! measurement and the meter showed "unknown". The rollout records one at every turn
//! (`event_msg` / `token_count`): the last usable one is appended to the run's log as the
//! `context_usage` scope + sample pair the host writes for a live Codex turn
//! (`runs/sidecar/context_usage.rs`), so desktop and Remote Control fold it unchanged.
//!
//! - Same definition as the live sidecar (`sidecar-codex/context-usage.mjs`): tokens are the
//!   last request's `total_tokens` (else input + output), the window is `model_context_window`
//!   as reported. The cumulative `total_token_usage` is never a reading.
//! - The model is the one of that turn: a session can switch model, and windows differ.
//! - A compaction after the reading leaves its window only: the old count is not current.
//! - Append-only: earlier lines keep their bytes and order (bookmarks and quotes by position).
//!   A log that already holds a Codex sample (live, or appended before) is left alone; a
//!   failed append is cut back so no half pair stays.
//! - The stream id `rollout:<bytes>` names no path; a later live init retires it.

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;

use serde_json::{json, Value};
use sqlx::Row;

use crate::commands::sessions::SyncOutcome;
use crate::db::Db;
use crate::runs::RunRegistry;

const MAX_SAFE: u64 = 9_007_199_254_740_991;

/// Only these lines can change the reading; the others are not parsed.
const KEYS: [&str; 4] = ["token_count", "turn_context", "session_meta", "compacted"];

/// Backfill and sync hooks never append to one log at the same time.
static APPEND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How full the window was at the rollout's last measured turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reading {
    pub tokens: Option<u64>,
    pub window: Option<u64>,
    pub model: Option<String>,
}

fn positive(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| (1..=MAX_SAFE).contains(n))
}

/// `requestTokens` of the live sidecar, on the rollout's snake_case `last_token_usage`.
fn request_tokens(last: &Value) -> Option<u64> {
    let last = last.as_object()?;
    if let Some(total) = last.get("total_tokens") {
        return positive(total);
    }
    // Absent counts as 0; present but not a count makes the sum unknown.
    let part = |key: &str| match last.get(key) {
        None => Some(0),
        Some(v) => v.as_u64().filter(|n| *n <= MAX_SAFE),
    };
    let sum = part("input_tokens")?.checked_add(part("output_tokens")?)?;
    (1..=MAX_SAFE).contains(&sum).then_some(sum)
}

fn model_of(v: &Value) -> Option<String> {
    v.get("payload")?
        .get("model")?
        .as_str()
        .filter(|m| !m.trim().is_empty())
        .map(str::to_owned)
}

/// The reading of the last `token_count` with a usable `info`, in one streaming pass.
/// None when no turn was measured. A read error is returned: a reading from the part read
/// before it may be an old one.
pub(crate) fn last_reading(rollout: impl BufRead) -> io::Result<Option<Reading>> {
    let mut model_now: Option<String> = None;
    let mut reading: Option<Reading> = None;
    let mut compacted_after = false;
    for bytes in rollout.split(b'\n') {
        let bytes = bytes.map_err(|e| io::Error::new(e.kind(), format!("reading the rollout: {e}")))?;
        let Ok(line) = std::str::from_utf8(&bytes) else { continue };
        if !KEYS.iter().any(|k| line.contains(k)) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "session_meta" | "turn_context" => {
                if let Some(model) = model_of(&v) {
                    model_now = Some(model);
                }
            }
            "compacted" => compacted_after = reading.is_some(),
            "event_msg" => {
                let Some(payload) = v.get("payload") else { continue };
                if payload.get("type").and_then(Value::as_str) != Some("token_count") {
                    continue;
                }
                let Some(info) = payload.get("info").filter(|i| i.is_object()) else { continue };
                let tokens = info.get("last_token_usage").and_then(request_tokens);
                let window = info.get("model_context_window").and_then(positive);
                if tokens.is_some() || window.is_some() {
                    reading = Some(Reading { tokens, window, model: model_now.clone() });
                    compacted_after = false;
                }
            }
            _ => {}
        }
    }
    let Some(mut reading) = reading else { return Ok(None) };
    if compacted_after {
        reading.tokens = None;
    }
    Ok((reading.tokens.is_some() || reading.window.is_some()).then_some(reading))
}

/// The scope + sample lines (each ending in '\n') for `thread`'s log. None when the reading
/// has neither tokens nor window, or there is no thread to bind it to.
pub(crate) fn reading_lines(r: &Reading, thread: &str, account: Option<&str>, stream: &str) -> Option<String> {
    if (r.tokens.is_none() && r.window.is_none()) || thread.trim().is_empty() || stream.trim().is_empty() {
        return None;
    }
    // The meter compares with the run's `codex_account_id || undefined`: blank is no account.
    let account = account.filter(|a| !a.trim().is_empty());
    let line = |seq: u64, phase: &str, tokens: Option<u64>, window: Option<u64>| {
        json!({
            "type": "context_usage", "engine": "codex", "accountId": account,
            "threadId": thread, "model": r.model, "streamId": stream, "seq": seq,
            "turnId": null, "phase": phase, "totalTokens": tokens, "maxTokens": window,
        })
    };
    Some(format!("{}\n{}\n", line(1, "scope", None, None), line(2, "sample", r.tokens, r.window)))
}

/// What appending to one run needs, read from its row.
struct Target {
    log: PathBuf,
    rollout: PathBuf,
    thread: String,
    account: Option<String>,
}

async fn target(db: &Db, run_id: &str) -> Option<Target> {
    let row = sqlx::query(
        "SELECT r.engine, r.status, r.session_id, r.codex_account_id, r.transcript_path, p.path AS project_path \
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ? AND r.deleted_at IS NULL AND p.deleted_at IS NULL",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await;
    let row = match row {
        Ok(row) => row?,
        Err(e) => {
            tracing::warn!(event = "codex_reading_failed", run_id, error = %e);
            return None;
        }
    };
    let engine: String = row.get("engine");
    let status: String = row.get("status");
    // A live or parked run writes its own measurements.
    if engine != "codex" || status == "running" || crate::commands::transcript_baseline::is_held(run_id) {
        return None;
    }
    let thread: String = row.get::<Option<String>, _>("session_id").filter(|s| !s.trim().is_empty())?;
    let rollout: String = row.get::<Option<String>, _>("transcript_path").filter(|s| !s.trim().is_empty())?;
    let project_path: String = row.get("project_path");
    Some(Target {
        log: crate::data_root::get().run_log(&project_path, run_id),
        rollout: PathBuf::from(rollout),
        thread,
        account: row.get("codex_account_id"),
    })
}

/// The log already holds a Codex measurement: a `sample` line (a lone `scope` measures nothing).
fn has_codex_usage(log: &[u8]) -> bool {
    log.split(|b| *b == b'\n').any(|bytes| {
        let Ok(line) = std::str::from_utf8(bytes) else { return false };
        line.contains("context_usage")
            && serde_json::from_str::<Value>(line.trim())
                .is_ok_and(|v| v["type"] == "context_usage" && v["engine"] == "codex" && v["phase"] == "sample")
    })
}

fn append_blocking(t: &Target) -> io::Result<bool> {
    // Never create a log: a missing one is not this run's yet.
    if !t.rollout.is_file() || !t.log.is_file() {
        return Ok(false);
    }
    let log = fs::read(&t.log)?;
    if has_codex_usage(&log) {
        return Ok(false);
    }
    let rollout = fs::File::open(&t.rollout)?;
    let len = rollout.metadata()?.len();
    let Some(reading) = last_reading(BufReader::new(rollout))? else { return Ok(false) };
    let stream = format!("rollout:{len}");
    let Some(lines) = reading_lines(&reading, &t.thread, t.account.as_deref(), &stream) else {
        return Ok(false);
    };
    let mut out = String::with_capacity(lines.len() + 1);
    if !log.is_empty() && !log.ends_with(b"\n") {
        out.push('\n');
    }
    out.push_str(&lines);
    // One append-mode write: the earlier bytes stay an exact prefix.
    let mut file = OpenOptions::new().append(true).open(&t.log)?;
    let base = file.metadata()?.len();
    if let Err(e) = file.write_all(out.as_bytes()) {
        drop(file);
        // A torn pair would end the log with a half line. Cut back as `LogFlusher` does,
        // through a write handle: an append-only one may not truncate on Windows.
        let cut = OpenOptions::new().write(true).open(&t.log).and_then(|f| f.set_len(base));
        if let Err(cut) = cut {
            tracing::warn!(event = "codex_reading_cut_failed", error = %cut);
        }
        return Err(e);
    }
    Ok(true)
}

/// Append the rollout's reading to run `run_id`'s log unless it already holds one. Never
/// fails the caller: errors are logged. True when the pair was appended.
pub(crate) async fn ensure(db: &Db, run_id: &str) -> bool {
    ensure_unless_live(db, None, run_id).await
}

/// [`ensure`], skipping a run in `registry` (a live process writes its own measurements).
async fn ensure_unless_live(db: &Db, registry: Option<&RunRegistry>, run_id: &str) -> bool {
    // The row is read under the lock: a run resumed while this waited is seen as running,
    // and no pair lands behind the base of its live log.
    let _guard = APPEND.lock().await;
    if let Some(registry) = registry {
        if registry.lock().await.contains_key(run_id) {
            return false;
        }
    }
    let Some(target) = target(db, run_id).await else { return false };
    match tokio::task::spawn_blocking(move || append_blocking(&target)).await {
        Ok(Ok(appended)) => {
            if appended {
                tracing::info!(event = "codex_reading_appended", run_id);
            }
            appended
        }
        Ok(Err(e)) => {
            tracing::warn!(event = "codex_reading_failed", run_id, error = %e);
            false
        }
        Err(e) => {
            tracing::warn!(event = "codex_reading_failed", run_id, error = %e);
            false
        }
    }
}

/// The sync's outcome, after a sync that imported, rebuilt or renamed the run: its log
/// gets the reading if it has none.
pub(crate) async fn after_sync(db: &Db, outcome: Result<SyncOutcome, String>) -> Result<SyncOutcome, String> {
    if let Ok(SyncOutcome::Imported(id) | SyncOutcome::Updated(id)) = &outcome {
        ensure(db, id).await;
    }
    outcome
}

/// Give every mirrored Codex run synced before readings existed its reading. A run whose
/// rollout grew is left to the next sync, which rebuilds its log and appends a fresh one.
/// Returns `(project_id, run_id)` of each run appended to, for the caller to announce.
pub(crate) async fn backfill(db: &Db, registry: &RunRegistry) -> Vec<(String, String)> {
    let rows = sqlx::query(
        "SELECT r.id, r.project_id, r.transcript_path, r.transcript_synced_size FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.engine = 'codex' AND r.mirrored = 1 AND r.status != 'running' AND r.deleted_at IS NULL \
           AND p.deleted_at IS NULL AND r.session_id IS NOT NULL AND r.transcript_path IS NOT NULL",
    )
    .fetch_all(db)
    .await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(event = "codex_reading_backfill_failed", error = %e);
            return Vec::new();
        }
    };
    let mut appended = Vec::new();
    for row in rows {
        let id: String = row.get("id");
        let path: String = row.get("transcript_path");
        let synced: Option<i64> = row.get("transcript_synced_size");
        let size = match tokio::fs::metadata(&path).await {
            Ok(m) => i64::try_from(m.len()).ok(),
            // A deleted rollout has nothing to read: quiet.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                tracing::warn!(event = "codex_reading_backfill_failed", run_id = %id, error = %e);
                continue;
            }
        };
        if size.is_none() || size != synced {
            continue;
        }
        if ensure_unless_live(db, Some(registry), &id).await {
            appended.push((row.get("project_id"), id));
        }
    }
    if !appended.is_empty() {
        tracing::info!(event = "codex_reading_backfilled", runs = appended.len());
    }
    appended
}

#[cfg(test)]
#[path = "codex_rollout_reading_tests.rs"]
mod tests;
