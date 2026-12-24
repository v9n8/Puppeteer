//! Cross-session search: a full-text index over what a reader sees of every
//! run log (migration 0003), and `search_sessions` over it.
//!
//! A log is indexed the way `search_run_log` reads one: the user / assistant
//! text of each record ([`record_texts`]), never tool output or thinking, one
//! row per record with its byte offset, so a hit opens its run at that record.
//! Mirrored Claude / Codex sessions have a run log like any run and are indexed
//! the same way. The secret vault is never in a run log or in SQLite, so it
//! cannot reach the index.
//!
//! A run is re-indexed whenever its log may have changed ([`refresh_run`]):
//! when a turn's drain ends, when a mirrored session is imported or updated,
//! and after startup for every run ([`catch_up`], which is also the backfill of
//! runs from before the index). The log's path, size and mtime are recorded, so
//! an unchanged log is not read again. A log that grew while its last indexed
//! record stayed in place is read from that record on and only gains rows; any
//! other change (a rewind, a mirror log rebuilt from another copy) re-indexes
//! the run whole. While `sessions.cross_session_search` is off nothing is
//! indexed; turning it back on catches up.

use crate::commands::runs::{
    fetch_run_log_row, find_match, match_snippet, record_texts, resolve_log_source, stat_file,
};
use crate::db::Db;
use crate::features::{self, apply::Change};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, Manager, State};

#[path = "session_search_ids.rs"]
mod ids;
pub use ids::SessionIdMatch;

/// Prop gating the index and `search_sessions`.
pub const FEATURE: &str = "sessions.cross_session_search";

const MAX_HITS: usize = 200;
/// The trigram index only answers queries of at least this many characters.
const TRIGRAM_CHARS: usize = 3;

/// One matching log record.
#[derive(Debug, Serialize, PartialEq)]
pub struct SessionSearchHit {
    pub run_id: String,
    pub project_id: String,
    pub project_name: String,
    pub title: Option<String>,
    pub engine: String,
    pub run_type: String,
    /// The run's History sort key: last worked on, else created.
    pub activity_at: String,
    /// Byte offset the record starts at — a `get_run_log_forward` cursor.
    pub offset: u64,
    /// The record's first match with some context, as `search_run_log` gives it.
    pub snippet: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct SessionSearch {
    pub hits: Vec<SessionSearchHit>,
    /// More records matched than were returned.
    pub truncated: bool,
    /// Runs found by an id-shaped query: their own id, session id or an earlier session id,
    /// or one of their side chats' (Search screen only).
    pub id_matches: Vec<SessionIdMatch>,
}

/// Which runs a search looks in. The index keeps runs in the Trash, so the
/// scope only changes the row filter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Scope {
    /// Runs that are not in the Trash (History, Search).
    #[default]
    Live,
    /// Runs in the Trash: their own stamp or their project's (Trash screen).
    Trash,
}

impl Scope {
    fn parse(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("live") => Ok(Self::Live),
            Some("trash") => Ok(Self::Trash),
            Some(other) => Err(format!("unknown search scope: {other}")),
        }
    }

    fn condition(self) -> &'static str {
        match self {
            // A side chat (TU-09) is found once kept as a session.
            Self::Live => "r.deleted_at IS NULL AND p.deleted_at IS NULL AND r.side_of_run_id IS NULL",
            Self::Trash => "(r.deleted_at IS NOT NULL OR p.deleted_at IS NOT NULL)",
        }
    }
}

/// Find `query` (a literal substring, case-insensitive) in every indexed run,
/// most recently active runs first. `scope` is `live` (default) or `trash`.
/// In `live`, an id-shaped query also finds runs by id ([`ids::find`]).
/// Read-only, like `list_runs`.
#[tauri::command]
pub async fn search_sessions(
    db: State<'_, Db>,
    query: String,
    project_id: Option<String>,
    scope: Option<String>,
) -> Result<SessionSearch, String> {
    features::require(db.inner(), FEATURE).await?;
    let scope = Scope::parse(scope.as_deref())?;
    search(db.inner(), &query, project_id.as_deref(), scope, MAX_HITS)
        .await
        .map_err(|e| e.to_string())
}

async fn search(
    db: &Db,
    query: &str,
    project_id: Option<&str>,
    scope: Scope,
    max_hits: usize,
) -> Result<SessionSearch, sqlx::Error> {
    use sqlx::Row;

    if query.is_empty() {
        return Ok(SessionSearch { hits: Vec::new(), truncated: false, id_matches: Vec::new() });
    }
    // A quoted trigram phrase is a substring match. Shorter queries have no
    // trigram, so they scan the records (LIKE folds ASCII case only).
    let (cond, pattern) = if query.chars().count() >= TRIGRAM_CHARS {
        (
            "s.id IN (SELECT rowid FROM session_search_fts WHERE session_search_fts MATCH ?1)",
            format!("\"{}\"", query.replace('"', "\"\"")),
        )
    } else {
        let escaped = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        ("s.body LIKE ?1 ESCAPE '\\'", format!("%{escaped}%"))
    };
    let id_matches = if scope == Scope::Live { ids::find(db, query, project_id).await? } else { Vec::new() };
    let scope_cond = scope.condition();
    let sql = format!(
        "SELECT s.run_id, s.log_offset, s.body, r.project_id, p.name AS project_name, r.title,
                r.engine, r.type AS run_type, COALESCE(r.last_activity_at, r.created_at) AS activity_at
         FROM session_search_records s
         JOIN runs r ON r.id = s.run_id
         JOIN projects p ON p.id = r.project_id
         WHERE {cond} AND (?2 IS NULL OR r.project_id = ?2)
           AND {scope_cond}
         ORDER BY activity_at DESC, s.run_id, s.log_offset
         LIMIT ?3"
    );
    let rows = sqlx::query(&sql)
        .bind(pattern)
        .bind(project_id)
        .bind(max_hits as i64 + 1)
        .fetch_all(db)
        .await?;
    let truncated = rows.len() > max_hits;
    let hits = rows
        .iter()
        .take(max_hits)
        .map(|r| {
            let body: String = r.get("body");
            let snippet = match find_match(&body, query, false) {
                Some((s, e)) => match_snippet(&body, s, e),
                // The index folds case a little differently from `find_match`.
                None => match_snippet(&body, 0, 0),
            };
            SessionSearchHit {
                run_id: r.get("run_id"),
                project_id: r.get("project_id"),
                project_name: r.get("project_name"),
                title: r.get("title"),
                engine: r.get("engine"),
                run_type: r.get("run_type"),
                activity_at: r.get("activity_at"),
                offset: r.get::<i64, _>("log_offset") as u64,
                snippet,
            }
        })
        .collect();
    Ok(SessionSearch { hits, truncated, id_matches })
}

/// A log read line by line from a line start, counting byte offsets the way
/// `search_run_log` counts them.
struct LogLines {
    reader: std::io::BufReader<std::fs::File>,
    offset: i64,
    raw: Vec<u8>,
}

impl LogLines {
    fn open(path: &Path, from: u64) -> std::io::Result<Self> {
        use std::io::{Seek, SeekFrom};
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(from))?;
        Ok(LogLines {
            reader: std::io::BufReader::with_capacity(256 * 1024, file),
            offset: from as i64,
            raw: Vec::new(),
        })
    }

    /// The next line as (byte offset, its user / assistant text if it has
    /// any, text blocks joined by a newline); `None` at the end.
    fn next_line(&mut self) -> std::io::Result<Option<(i64, Option<String>)>> {
        use std::io::BufRead;
        self.raw.clear();
        let n = self.reader.read_until(b'\n', &mut self.raw)?;
        if n == 0 {
            return Ok(None);
        }
        let start = self.offset;
        self.offset += n as i64;
        let line = String::from_utf8_lossy(&self.raw);
        let line = line.trim_end_matches('\n').trim_end_matches('\r');
        // Cheap reject before paying for a JSON parse.
        if !line.contains("\"user\"") && !line.contains("\"assistant\"") {
            return Ok(Some((start, None)));
        }
        let body = serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .map(|v| record_texts(&v).join("\n"))
            .filter(|b| !b.trim().is_empty());
        Ok(Some((start, body)))
    }

    /// The records left from here, and the bytes read since `from`.
    fn rest(mut self, from: u64) -> std::io::Result<(Vec<(i64, String)>, u64)> {
        let mut out = Vec::new();
        while let Some((start, body)) = self.next_line()? {
            out.extend(body.map(|b| (start, b)));
        }
        Ok((out, self.offset as u64 - from))
    }
}

/// The records of a log from byte `from` (a line start) on that have user /
/// assistant text, as (byte offset, text), and the number of bytes read.
fn log_records(path: &Path, from: u64) -> std::io::Result<(Vec<(i64, String)>, u64)> {
    LogLines::open(path, from)?.rest(from)
}

/// The records after `anchor`, the last record indexed, when the log still has
/// that record at its offset as a whole line; `None` when it does not, so the
/// log changed under the index. Everything after the anchor is read again, not
/// only what follows the size last indexed: a rewind may have replaced the
/// lines in between, and the old size may now fall inside a line.
fn records_after(path: &Path, anchor: (i64, &str)) -> std::io::Result<Option<(Vec<(i64, String)>, u64)>> {
    let (offset, body) = anchor;
    // From the byte before the anchor, which ends the line before it.
    let from = (offset as u64).saturating_sub(1);
    let mut lines = LogLines::open(path, from)?;
    if offset > 0 {
        match lines.next_line()? {
            Some((_, None)) if lines.raw == b"\n" => {}
            _ => return Ok(None),
        }
    }
    match lines.next_line()? {
        Some((at, Some(text))) if at == offset && text == body => lines.rest(from).map(Some),
        _ => Ok(None),
    }
}

/// Re-index `run_id` if its log changed since it was last indexed. Does nothing
/// while the feature is off. The index is only a cache: a failure is logged and
/// the next change or startup tries again.
pub async fn refresh_run(db: &Db, run_id: &str) {
    if !features::is_on(db, FEATURE).await {
        return;
    }
    if let Err(e) = index_run(db, run_id).await {
        tracing::warn!(event = "session_search_index_failed", run_id = %run_id, error = %e);
    }
}

/// [`refresh_run`] off the caller's task, for paths that answer the UI.
pub fn refresh_run_later(db: &Db, run_id: &str) {
    let (db, run_id) = (db.clone(), run_id.to_string());
    tauri::async_runtime::spawn(async move { refresh_run(&db, &run_id).await });
}

/// Runs indexed between two reads of the switch in [`catch_up`].
const SWITCH_CHECK_EVERY: usize = 25;

/// Index every run whose log changed since it was last indexed, most recently
/// active first; stops within [`SWITCH_CHECK_EVERY`] runs of the feature being
/// turned off.
pub async fn catch_up(db: &Db) {
    let ids: Vec<String> = match sqlx::query_scalar(
        "SELECT id FROM runs ORDER BY COALESCE(last_activity_at, created_at) DESC",
    )
    .fetch_all(db)
    .await
    {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!(event = "session_search_catch_up_failed", error = %e);
            return;
        }
    };
    index_while_on(db, ids, || features::is_on(db, FEATURE)).await;
}

/// Each switch read is a `SELECT` on the pool that the windows opening at
/// startup also wait on, so it is read once per batch, not once per run (a few
/// hundred runs meant a few hundred reads on every start).
async fn index_while_on<F, Fut>(db: &Db, ids: Vec<String>, mut is_on: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for (i, id) in ids.iter().enumerate() {
        if i % SWITCH_CHECK_EVERY == 0 && !is_on().await {
            return;
        }
        if let Err(e) = index_run(db, id).await {
            tracing::warn!(event = "session_search_index_failed", run_id = %id, error = %e);
        }
    }
}

/// `features::apply` hook: catch up as soon as the switch is turned back on.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    if features::effective(change.before, FEATURE) || !features::effective(change.after, FEATURE) {
        return;
    }
    let db = app.state::<Db>().inner().clone();
    tauri::async_runtime::spawn(async move { catch_up(&db).await });
}

/// How an [`index_run`] pass changed the run's rows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    /// Only the records after the last indexed one were added.
    Append,
    /// Every row of the run was dropped, then the whole log indexed again.
    Rebuild,
}

/// One [`index_run`] pass that wrote, for the log and the tests.
#[derive(Debug, PartialEq)]
struct Pass {
    mode: Mode,
    bytes_read: u64,
    /// Records inserted.
    records: usize,
}

/// The end of one try of [`index_run`].
enum Try {
    /// Written, or nothing to write (`None`).
    Done(Option<Pass>),
    /// Another pass on the same run committed after this one looked.
    Raced,
}

/// Index `run_id`'s log if it changed since it was last indexed. `None`: the
/// log is as indexed (or there is none and never was), nothing was written.
async fn index_run(db: &Db, run_id: &str) -> Result<Option<Pass>, String> {
    // A pass that lost a race starts over, so no record is added twice.
    for _ in 0..3 {
        if let Try::Done(pass) = index_pass(db, run_id).await? {
            return Ok(pass);
        }
    }
    Err("the index kept changing under the pass".into())
}

async fn index_pass(db: &Db, run_id: &str) -> Result<Try, String> {
    let row = fetch_run_log_row(db, run_id).await?;
    let log = resolve_log_source(&row, run_id)
        .and_then(|(_, path)| stat_file(&path).map(|(size, mtime)| (path, size as i64, mtime)));
    let seen: Option<(String, i64, i64)> = sqlx::query_as(
        "SELECT log_path, log_size, log_mtime_ns FROM session_search_runs WHERE run_id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;

    let Some((path, size, mtime)) = &log else {
        if seen.is_none() {
            return Ok(Try::Done(None));
        }
        // The log is gone: nothing of the run can be found any more.
        return write_pass(db, run_id, None, None, (Vec::new(), 0)).await;
    };
    let path_text = path.to_string_lossy().into_owned();
    if seen.as_ref() == Some(&(path_text.clone(), *size, *mtime)) {
        return Ok(Try::Done(None));
    }
    // A log that only grew (same file, not shorter) is read from its last
    // indexed record on, if that record is still where it was.
    let anchor: Option<(i64, String)> = match &seen {
        Some((p, s, _)) if *p == path_text && *size >= *s => sqlx::query_as(
            "SELECT log_offset, body FROM session_search_records WHERE run_id = ?
             ORDER BY log_offset DESC LIMIT 1",
        )
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?,
        _ => None,
    };
    let read_path = path.clone();
    let (mode, records) = tokio::task::spawn_blocking(move || read_log(&read_path, anchor))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("read log: {e}"))?;
    let read_against = seen.as_ref().filter(|_| mode == Mode::Append);
    write_pass(db, run_id, Some((&path_text, *size, *mtime)), read_against, records).await
}

/// The records after `anchor` when it still holds, else the whole log.
fn read_log(path: &Path, anchor: Option<(i64, String)>) -> std::io::Result<(Mode, (Vec<(i64, String)>, u64))> {
    if let Some((offset, body)) = &anchor {
        if let Some(after) = records_after(path, (*offset, body))? {
            return Ok((Mode::Append, after));
        }
    }
    Ok((Mode::Rebuild, log_records(path, 0)?))
}

/// Write one pass in a transaction: `log` is the (path, size, mtime) to
/// record, `None` when the log is gone. With `read_against` (the stat recorded
/// when the anchor was read) it is an append: it only inserts, and only while
/// that stat is still the recorded one. Otherwise the run's rows go first.
async fn write_pass(
    db: &Db,
    run_id: &str,
    log: Option<(&str, i64, i64)>,
    read_against: Option<&(String, i64, i64)>,
    (records, bytes_read): (Vec<(i64, String)>, u64),
) -> Result<Try, String> {
    let mode = if read_against.is_some() { Mode::Append } else { Mode::Rebuild };
    let mut conn = crate::db_slow::acquire_logged(db, "session_search_write").await.map_err(|e| e.to_string())?;
    let mut tx = sqlx::Acquire::begin(&mut conn).await.map_err(|e| e.to_string())?;
    let tx_started = std::time::Instant::now();
    // Write first: from here this is a write transaction, so a run deleted
    // meanwhile is either seen gone below or deletes these rows after us.
    match (log, read_against) {
        (Some((_, size, mtime)), Some(seen)) => {
            let moved = sqlx::query(
                "UPDATE session_search_runs SET log_size = ?, log_mtime_ns = ?
                 WHERE run_id = ? AND log_path = ? AND log_size = ? AND log_mtime_ns = ?",
            )
            .bind(size)
            .bind(mtime)
            .bind(run_id)
            .bind(&seen.0)
            .bind(seen.1)
            .bind(seen.2)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected()
                == 0;
            if moved {
                return Ok(Try::Raced);
            }
        }
        _ => {
            for sql in [
                "DELETE FROM session_search_records WHERE run_id = ?",
                "DELETE FROM session_search_runs WHERE run_id = ?",
            ] {
                sqlx::query(sql).bind(run_id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
            }
        }
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    let mut inserted = 0;
    if let (Some((path, size, mtime)), Some(_)) = (log, exists) {
        for (offset, body) in &records {
            sqlx::query("INSERT INTO session_search_records (run_id, log_offset, body) VALUES (?, ?, ?)")
                .bind(run_id)
                .bind(offset)
                .bind(body)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
        }
        inserted = records.len();
        if mode == Mode::Rebuild {
            sqlx::query(
                "INSERT INTO session_search_runs (run_id, log_path, log_size, log_mtime_ns) VALUES (?, ?, ?, ?)",
            )
            .bind(run_id)
            .bind(path)
            .bind(size)
            .bind(mtime)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        }
    }
    let committed = tx.commit().await.map_err(|e| e.to_string());
    let mode_name = match mode {
        Mode::Append => "append",
        Mode::Rebuild => "rebuild",
    };
    if let Some(elapsed_ms) = crate::runs::slow_ops::over(tx_started, crate::runs::slow_ops::SLOW_WRITE_TX) {
        tracing::warn!(event = "session_search_tx_slow", run_id, mode = mode_name, bytes_read, records = inserted, elapsed_ms);
    }
    committed?;
    tracing::debug!(event = "session_search_indexed", run_id, mode = mode_name, bytes_read, records = inserted);
    Ok(Try::Done(Some(Pass { mode, bytes_read, records: inserted })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    pub(super) async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    pub(super) fn user(text: &str) -> String {
        serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string() + "\n"
    }

    pub(super) fn assistant(blocks: serde_json::Value) -> String {
        serde_json::json!({ "type": "assistant", "message": { "role": "assistant", "content": blocks } })
            .to_string()
            + "\n"
    }

    pub(super) fn tool_result(text: &str) -> String {
        serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "tool_result", "content": text }] }
        })
        .to_string()
            + "\n"
    }

    /// A project in its own temp dir, with one run per `(id, activity_at)`.
    pub(super) async fn project(db: &Db, id: &str, runs: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-search-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join(".puppeteer/runs")).unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
            .bind(id)
            .bind(format!("{id}-name"))
            .bind(dir.to_string_lossy().as_ref())
            .execute(db)
            .await
            .unwrap();
        for (run, at) in runs {
            sqlx::query(
                "INSERT INTO runs (id, project_id, type, status, engine, created_at, last_activity_at, title)
                 VALUES (?, ?, 'session', 'done', 'claude', 'c', ?, ?)",
            )
            .bind(run)
            .bind(id)
            .bind(at)
            .bind(format!("{run} title"))
            .execute(db)
            .await
            .unwrap();
        }
        dir
    }

    pub(super) fn write_log(dir: &Path, run: &str, content: &str) {
        fs::write(dir.join(".puppeteer/runs").join(format!("{run}.log")), content).unwrap();
    }

    pub(super) async fn find(db: &Db, query: &str) -> Vec<(String, u64, String)> {
        search(db, query, None, Scope::Live, MAX_HITS)
            .await
            .unwrap()
            .hits
            .into_iter()
            .map(|h| (h.run_id, h.offset, h.snippet))
            .collect()
    }

    pub(super) async fn count(db: &Db, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
    }

    #[test]
    fn only_user_and_assistant_text_is_indexed() {
        let first = user("Fix the login bug");
        let log = [
            first.clone(),
            tool_result("secret file body"),
            assistant(serde_json::json!([
                { "type": "thinking", "thinking": "hidden thoughts" },
                { "type": "text", "text": "Done." },
                { "type": "tool_use", "name": "Bash", "input": { "command": "ls" } },
                { "type": "text", "text": "All tests pass." }
            ])),
            "{\"type\":\"result\",\"result\":\"user assistant\"}\n".to_string(),
        ]
        .concat();
        let path = std::env::temp_dir().join(format!("puppeteer-search-{}.log", uuid::Uuid::new_v4()));
        fs::write(&path, &log).unwrap();
        let got = log_records(&path, 0).unwrap().0;
        let _ = fs::remove_file(&path);
        let second_at = (first.len() + tool_result("secret file body").len()) as i64;
        assert_eq!(
            got,
            vec![(0, "Fix the login bug".to_string()), (second_at, "Done.\nAll tests pass.".to_string())]
        );
    }

    #[test]
    fn records_the_transcript_hides_are_not_indexed() {
        let skill = format!(
            "{}\n",
            serde_json::json!({ "type": "user", "isMeta": true,
                "message": { "content": "Base directory for this skill: /s/review" } })
        );
        let caveat = format!(
            "{}\n",
            serde_json::json!({ "type": "user", "isMeta": true,
                "message": { "content": "<local-command-caveat>Caveat: DO NOT respond.</local-command-caveat>" } })
        );
        let command = user("<command-name>/review</command-name>\n<command-message>review</command-message>");
        let log = [skill.clone(), caveat.clone(), command].concat();
        let path = std::env::temp_dir().join(format!("puppeteer-search-{}.log", uuid::Uuid::new_v4()));
        fs::write(&path, &log).unwrap();
        let got = log_records(&path, 0).unwrap().0;
        let _ = fs::remove_file(&path);
        assert_eq!(got, vec![((skill.len() + caveat.len()) as i64, "/review".to_string())]);
    }

    #[tokio::test]
    async fn search_finds_runs_with_a_snippet_and_offset() {
        let db = db().await;
        let dir = project(&db, "p1", &[("old", "2026-01-01"), ("new", "2026-02-01")]).await;
        let intro = user("hello");
        write_log(&dir, "old", &[intro.clone(), user("Please review the 承認フロー before release")].concat());
        write_log(&dir, "new", &assistant(serde_json::json!([{ "type": "text", "text": "承認 is approval" }])));
        catch_up(&db).await;

        // Most recently active run first; offsets point at the matching record.
        assert_eq!(
            find(&db, "承認").await,
            vec![
                ("new".into(), 0, "承認 is approval".into()),
                ("old".into(), intro.len() as u64, "Please review the 承認フロー before release".into()),
            ]
        );
        // 3+ characters go through the trigram index, case-insensitively.
        assert_eq!(find(&db, "REVIEW THE").await.len(), 1);
        assert_eq!(find(&db, "承認フロー").await.len(), 1);
        assert!(find(&db, "absent text").await.is_empty());
        assert!(find(&db, "").await.is_empty());
        // FTS syntax is taken literally.
        assert!(find(&db, "\"review\" OR x*").await.is_empty());
        assert_eq!(find(&db, "_").await, vec![], "LIKE wildcards are escaped");

        let hit = &search(&db, "approval", None, Scope::Live, MAX_HITS).await.unwrap().hits[0];
        assert_eq!(
            (hit.project_id.as_str(), hit.project_name.as_str(), hit.title.as_deref(), hit.engine.as_str()),
            ("p1", "p1-name", Some("new title"), "claude")
        );
        assert_eq!((hit.run_type.as_str(), hit.activity_at.as_str()), ("session", "2026-02-01"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_filters_by_project_and_caps_the_hits() {
        let db = db().await;
        let a = project(&db, "pa", &[("ra", "2026-01-01")]).await;
        let b = project(&db, "pb", &[("rb", "2026-01-02")]).await;
        write_log(&a, "ra", &[user("needle one"), user("needle two")].concat());
        write_log(&b, "rb", &user("needle three"));
        catch_up(&db).await;

        let only_a = search(&db, "needle", Some("pa"), Scope::Live, MAX_HITS).await.unwrap();
        assert_eq!(only_a.hits.iter().map(|h| h.run_id.as_str()).collect::<Vec<_>>(), ["ra", "ra"]);
        let capped = search(&db, "needle", None, Scope::Live, 2).await.unwrap();
        assert_eq!((capped.hits.len(), capped.truncated), (2, true));
        assert!(!search(&db, "needle", None, Scope::Live, 3).await.unwrap().truncated);
        let _ = fs::remove_dir_all(&a);
        let _ = fs::remove_dir_all(&b);
    }

    #[tokio::test]
    async fn a_side_chat_is_found_once_kept() {
        let db = db().await;
        let dir = project(&db, "p1", &[("main", "2026-01-01"), ("side", "2026-01-02")]).await;
        write_log(&dir, "main", &user("needle in main"));
        write_log(&dir, "side", &user("needle in side"));
        sqlx::query("UPDATE runs SET side_of_run_id = 'main' WHERE id = 'side'").execute(&db).await.unwrap();
        catch_up(&db).await;
        let ids = |s: SessionSearch| s.hits.into_iter().map(|h| h.run_id).collect::<Vec<_>>();
        assert_eq!(ids(search(&db, "needle", None, Scope::Live, MAX_HITS).await.unwrap()), ["main"]);
        sqlx::query("UPDATE runs SET side_of_run_id = NULL WHERE id = 'side'").execute(&db).await.unwrap();
        assert_eq!(ids(search(&db, "needle", None, Scope::Live, MAX_HITS).await.unwrap()), ["side", "main"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_changed_log_is_reindexed_and_an_unchanged_one_is_not_read() {
        let db = db().await;
        let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
        write_log(&dir, "r1", &user("first turn"));
        refresh_run(&db, "r1").await;
        assert_eq!(find(&db, "first").await.len(), 1);

        // Unchanged log: the recorded size and mtime match, so it is skipped
        // (rows dropped by hand stay dropped).
        sqlx::query("DELETE FROM session_search_records").execute(&db).await.unwrap();
        refresh_run(&db, "r1").await;
        assert!(find(&db, "first").await.is_empty());

        // A turn appended (as the drain or a mirror rewrite does) is picked up.
        write_log(&dir, "r1", &[user("first turn"), user("second turn")].concat());
        refresh_run(&db, "r1").await;
        assert_eq!(find(&db, "turn").await.len(), 2);

        // A rewritten log replaces the old rows rather than adding to them.
        write_log(&dir, "r1", &user("rewritten"));
        refresh_run(&db, "r1").await;
        assert!(find(&db, "turn").await.is_empty());
        assert_eq!(find(&db, "rewritten").await.len(), 1);

        // The log is gone: the run's rows go too.
        fs::remove_file(dir.join(".puppeteer/runs/r1.log")).unwrap();
        refresh_run(&db, "r1").await;
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_records").await, 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_runs").await, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn runs_in_the_trash_are_not_found_but_stay_indexed() {
        let db = db().await;
        let one = project(&db, "p1", &[("r1", "2026-01-01"), ("r2", "2026-01-02")]).await;
        let two = project(&db, "p2", &[("r3", "2026-01-03")]).await;
        for (dir, run) in [(&one, "r1"), (&one, "r2"), (&two, "r3")] {
            write_log(dir, run, &user(&format!("needle in {run}")));
        }
        catch_up(&db).await;
        sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'").execute(&db).await.unwrap();
        sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p2'").execute(&db).await.unwrap();
        // Both paths: the trigram index and the short-query scan.
        for query in ["needle", "ne"] {
            assert_eq!(find(&db, query).await.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(), ["r2"], "{query}");
        }
        // The index is kept, so a restore finds them again without a rebuild.
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_runs").await, 3);
        sqlx::query("UPDATE runs SET deleted_at = NULL").execute(&db).await.unwrap();
        sqlx::query("UPDATE projects SET deleted_at = NULL").execute(&db).await.unwrap();
        assert_eq!(find(&db, "needle").await.len(), 3);
        let _ = fs::remove_dir_all(&one);
        let _ = fs::remove_dir_all(&two);
    }

    #[tokio::test]
    async fn trash_scope_finds_only_trashed_runs() {
        let db = db().await;
        let one = project(&db, "p1", &[("r1", "2026-01-01"), ("r2", "2026-01-02")]).await;
        let two = project(&db, "p2", &[("r3", "2026-01-03")]).await;
        for (dir, run) in [(&one, "r1"), (&one, "r2"), (&two, "r3")] {
            write_log(dir, run, &user(&format!("needle in {run}")));
        }
        catch_up(&db).await;
        sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'").execute(&db).await.unwrap();
        sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p2'").execute(&db).await.unwrap();
        // Both paths: the trigram index and the short-query scan.
        for query in ["needle", "ne"] {
            let hits = search(&db, query, None, Scope::Trash, MAX_HITS).await.unwrap().hits;
            let mut runs: Vec<_> = hits.iter().map(|h| h.run_id.as_str()).collect();
            runs.sort();
            assert_eq!(runs, ["r1", "r3"], "{query}");
            assert_eq!(find(&db, query).await.len(), 1, "{query}: live scope is unchanged");
        }
        assert_eq!(Scope::parse(None), Ok(Scope::Live));
        assert_eq!(Scope::parse(Some("live")), Ok(Scope::Live));
        assert_eq!(Scope::parse(Some("trash")), Ok(Scope::Trash));
        assert!(Scope::parse(Some("all")).is_err());
        let _ = fs::remove_dir_all(&one);
        let _ = fs::remove_dir_all(&two);
    }

    #[tokio::test]
    async fn deleting_a_run_or_its_project_drops_its_index() {
        let db = db().await;
        let dir = project(&db, "p1", &[("r1", "2026-01-01"), ("r2", "2026-01-02")]).await;
        write_log(&dir, "r1", &user("needle in r1"));
        write_log(&dir, "r2", &user("needle in r2"));
        catch_up(&db).await;
        assert_eq!(find(&db, "needle").await.len(), 2);

        sqlx::query("DELETE FROM runs WHERE id = 'r1'").execute(&db).await.unwrap();
        assert_eq!(find(&db, "needle").await.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(), ["r2"]);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_runs WHERE run_id = 'r1'").await, 0);

        // A project's cascade deletes its runs, and the trigger fires for them.
        sqlx::query("DELETE FROM projects WHERE id = 'p1'").execute(&db).await.unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_records").await, 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_runs").await, 0);
        // The FTS index followed the content table.
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM session_search_fts WHERE session_search_fts MATCH '\"needle\"'").await,
            0
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The switch is one `SELECT … FROM settings`: read once per batch of runs,
    /// not once per run, so a startup catch-up over ~590 runs makes ~24 reads.
    #[tokio::test]
    async fn the_catch_up_reads_the_switch_once_per_batch_and_stops_when_off() {
        let db = db().await;
        let ids = |n: usize| (0..n).map(|i| format!("missing-{i}")).collect::<Vec<_>>();
        let mut reads = 0;
        index_while_on(&db, ids(590), || {
            reads += 1;
            async { true }
        })
        .await;
        assert_eq!(reads, 24);
        // Off at the second read: no run after the first batch is reached.
        let mut reads = 0;
        index_while_on(&db, ids(590), || {
            reads += 1;
            let on = reads == 1;
            async move { on }
        })
        .await;
        assert_eq!(reads, 2);
    }

    #[tokio::test]
    async fn nothing_is_indexed_while_the_feature_is_off() {
        let db = db().await;
        let dir = project(&db, "p1", &[("r1", "2026-01-01")]).await;
        write_log(&dir, "r1", &user("needle"));
        crate::commands::settings::set_setting(&db, "feature.sessions.cross_session_search", "false")
            .await
            .unwrap();
        refresh_run(&db, "r1").await;
        catch_up(&db).await;
        assert_eq!(count(&db, "SELECT COUNT(*) FROM session_search_records").await, 0);

        // Back on: the catch-up indexes what was missed.
        crate::commands::settings::set_setting(&db, "feature.sessions.cross_session_search", "true")
            .await
            .unwrap();
        catch_up(&db).await;
        assert_eq!(find(&db, "needle").await.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
#[path = "session_search_append_tests.rs"]
mod append_tests;
