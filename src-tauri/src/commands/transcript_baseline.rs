//! Transcript bytes written by Puppeteer's own Claude process count as mirrored.
//!
//! A warm process (`runs::warm_idle`) outlives its turn by up to `IDLE`; when it is
//! closed, the CLI appends bookkeeping lines (`last-prompt`, `ai-title`, `cost-state`, …)
//! to the transcript. The session sync took that tail for work done outside Puppeteer
//! and rebuilt the run's log from the transcript, dropping what only the app's log has
//! (`turn`, result and stderr lines; `quote_set` and answer durations are carried over
//! by `app_carry` since RT-53).
//!
//! So the run's transcript size (the baseline) is recorded whenever Puppeteer knows its
//! process is the writer: at a park, and at every drain end (the process has exited, its
//! tail is on disk). Between the park and the drain end the run is held and the sync
//! skips it. The drain end records the baseline and lifts the hold under [`gate`], which
//! the sync also takes around reading the run, so no sync sees the run unheld with a
//! baseline that misses the tail.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, Utc};
use sqlx::Row;

/// Runs whose warm process is parked or closing, by (run id, process generation), with
/// the time of the park.
static HELD: LazyLock<Mutex<HashMap<(String, u64), DateTime<Utc>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static GATE: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

/// How long after the park the CLI may still flush its turn's last lines (a Stop hook's
/// `attachment` and `stop_hook_summary` carry a uuid): the same margin as the sync's
/// "external work" test.
const PARK_FLUSH: chrono::Duration = chrono::Duration::seconds(5);

fn held() -> std::sync::MutexGuard<'static, HashMap<(String, u64), DateTime<Utc>>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sync leaves `run_id` alone until [`release`] for this `generation`.
pub(crate) fn hold(run_id: &str, generation: u64) {
    hold_at(run_id, generation, Utc::now());
}

fn hold_at(run_id: &str, generation: u64, parked_at: DateTime<Utc>) {
    held().insert((run_id.to_string(), generation), parked_at);
}

/// A process of `run_id` is parked or closing.
pub(crate) fn is_held(run_id: &str) -> bool {
    held().keys().any(|(id, _)| id == run_id)
}

/// Taken by the sync around reading a run and checking [`is_held`], and by [`release`]
/// around recording and unholding. Never held while waiting for it with a DB connection.
pub(crate) async fn gate() -> tokio::sync::MutexGuard<'static, ()> {
    GATE.lock().await
}

/// The drain of `generation` ended: record the baseline (the exit tail included), then
/// let the sync see the run again. A parked process' close is the exception when a
/// terminal resumed the session meanwhile and added turns: the park's baseline stays and
/// the log is rebuilt now, since no later file event may come. Not after an adopt or a
/// wake turn ([`crate::runs::warm_idle::idle_since_park`]). Returns the
/// `sessions:changed` payload when it was.
pub(crate) async fn release(db: &sqlx::SqlitePool, run_id: &str, generation: u64) -> Option<serde_json::Value> {
    let terminal = {
        let _gate = gate().await;
        // Parked and left alone since: read from the warm state, not the row. An adopted
        // turn killed before its close reads `cancelled`, and a wake turn while parked
        // is the app's own too; their entries are the app's.
        let parked_at = held()
            .get(&(run_id.to_string(), generation))
            .copied()
            .filter(|_| crate::runs::warm_idle::idle_since_park(generation));
        let run = claude_run(db, run_id).await;
        let terminal = run.as_ref().filter(|run| parked_at.is_some_and(|at| entries_since_baseline(run_id, run, at)));
        match &run {
            Some(run) if terminal.is_none() => {
                let dirs = super::sessions::claude_sessions_dirs(db, &run.cwd).await;
                save(db, run_id, run, &dirs).await;
            }
            _ => {}
        }
        held().remove(&(run_id.to_string(), generation));
        terminal.cloned()
    }?;
    tracing::info!(event = "transcript_baseline_kept", run_id, reason = "entries added while held");
    rebuild(db, &terminal).await
}

/// Store as mirrored the transcript the run's Claude CLI writes to: its path and size.
pub(crate) async fn record(db: &sqlx::SqlitePool, run_id: &str) {
    let Some(run) = claude_run(db, run_id).await else { return };
    let dirs = super::sessions::claude_sessions_dirs(db, &run.cwd).await;
    save(db, run_id, &run, &dirs).await;
}

/// [`record`] over the given transcript `dirs`.
#[cfg(test)]
pub(crate) async fn record_in(db: &sqlx::SqlitePool, run_id: &str, dirs: &[PathBuf]) {
    if let Some(run) = claude_run(db, run_id).await {
        save(db, run_id, &run, dirs).await;
    }
}

/// What a baseline needs of a Claude run with a session.
#[derive(Clone)]
struct ClaudeRun {
    session_id: String,
    tracked: Option<PathBuf>,
    synced_size: Option<i64>,
    cwd: String,
    project_id: String,
    project_name: String,
    project_path: String,
}

/// `run_id` when it is a Claude run with a session; Codex runs are left as they were.
async fn claude_run(db: &sqlx::SqlitePool, run_id: &str) -> Option<ClaudeRun> {
    let row = sqlx::query(
        "SELECT r.session_id, r.engine, r.transcript_path, r.transcript_synced_size, r.project_id, \
                p.name AS project_name, p.path AS project_path, COALESCE(r.session_cwd, p.path) AS cwd \
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await;
    let row = match row {
        Ok(row) => row?,
        Err(e) => {
            tracing::warn!(event = "transcript_baseline_failed", run_id, error = %e);
            return None;
        }
    };
    if row.get::<String, _>("engine") != "claude" {
        return None;
    }
    Some(ClaudeRun {
        session_id: row.get::<Option<String>, _>("session_id")?,
        tracked: row.get::<Option<String>, _>("transcript_path").map(PathBuf::from),
        synced_size: row.get("transcript_synced_size"),
        cwd: row.get("cwd"),
        project_id: row.get("project_id"),
        project_name: row.get("project_name"),
        project_path: row.get("project_path"),
    })
}

async fn save(db: &sqlx::SqlitePool, run_id: &str, run: &ClaudeRun, dirs: &[PathBuf]) {
    let Some(file) = written_copy(dirs, &run.session_id, run.tracked.clone()) else {
        tracing::info!(event = "transcript_baseline_skipped", run_id, reason = "no transcript copy");
        return;
    };
    let size = match std::fs::metadata(&file) {
        Ok(m) => m.len() as i64,
        Err(e) => {
            tracing::warn!(event = "transcript_baseline_failed", run_id, path = %file.display(), error = %e);
            return;
        }
    };
    let saved = sqlx::query("UPDATE runs SET transcript_path = ?, transcript_synced_size = ? WHERE id = ?")
        .bind(file.to_string_lossy().as_ref())
        .bind(size)
        .bind(run_id)
        .execute(db)
        .await;
    match saved {
        Ok(_) => tracing::info!(event = "transcript_baseline", run_id, size, path = %file.display()),
        Err(e) => tracing::warn!(event = "transcript_baseline_failed", run_id, error = %e),
    }
}

/// Whether the tracked copy gained entries (lines with a `uuid`) past the recorded size,
/// stamped later than [`PARK_FLUSH`] after the park. The CLI's exit tail (`last-prompt`,
/// `ai-title`, …) carries none; its turn's last lines are stamped before the park. An
/// entry without a readable time is not counted. Reads only those bytes.
fn entries_since_baseline(run_id: &str, run: &ClaudeRun, parked_at: DateTime<Utc>) -> bool {
    let (Some(file), Some(size)) = (&run.tracked, run.synced_size) else { return false };
    #[derive(serde::Deserialize)]
    struct Entry {
        uuid: Option<String>,
        timestamp: Option<String>,
    }
    let newer = |e: Entry| {
        let at = e.timestamp.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok());
        e.uuid.is_some() && at.is_some_and(|at| at > parked_at + PARK_FLUSH)
    };
    let read = || -> std::io::Result<bool> {
        use std::io::{BufRead, Seek};
        let mut f = std::fs::File::open(file)?;
        f.seek(std::io::SeekFrom::Start(size.max(0) as u64))?;
        for line in std::io::BufReader::new(f).split(b'\n') {
            if serde_json::from_slice::<Entry>(&line?).is_ok_and(newer) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    read().unwrap_or_else(|e| {
        tracing::warn!(event = "transcript_baseline_failed", run_id, path = %file.display(), error = %e);
        false
    })
}

/// Mirror the turns a terminal added while the run was held, as the watcher would have.
async fn rebuild(db: &sqlx::SqlitePool, run: &ClaudeRun) -> Option<serde_json::Value> {
    if !crate::features::is_on(db, super::sessions::CLAUDE_MIRROR).await {
        return None;
    }
    let (p, sid) = (&run.project_id, &run.session_id);
    let synced =
        super::sessions::upsert_claude_session(db, p, &run.project_name, &run.project_path, Some(&run.cwd), sid, None, false)
            .await;
    match synced {
        Ok(super::sessions::SyncOutcome::Updated(id)) => {
            Some(serde_json::json!({ "project_id": p, "session_id": sid, "run_id": id }))
        }
        Ok(_) => None,
        Err(e) => {
            tracing::warn!(event = "transcript_baseline_failed", session_id = %sid, error = %e);
            None
        }
    }
}

/// The copy the CLI appends to. A resume points `transcript_path` at it; a fork's path
/// may still name the source session's file, hence the name check. Nothing tracked: the
/// copy just written is the one with the latest entry.
fn written_copy(dirs: &[PathBuf], session_id: &str, tracked: Option<PathBuf>) -> Option<PathBuf> {
    let own = |p: &Path| p.is_file() && p.file_stem().is_some_and(|s| s == session_id);
    match tracked {
        Some(t) if own(&t) => Some(t),
        _ => super::sessions::pick_claude_transcript(dirs, session_id, None, None),
    }
}

#[cfg(test)]
#[path = "transcript_baseline_tests.rs"]
mod tests;
