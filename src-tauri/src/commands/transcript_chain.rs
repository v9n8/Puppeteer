//! The transcript chain of a run (migration 0073): the Claude CLI can continue a
//! conversation in a new session file, ending the old one with a `continued-in`
//! record. A run keeps its newest file on `runs.session_id` / `transcript_path` and
//! its earlier files here, oldest first, so its log is built from all of them.
//!
//! Every sync path (watcher, reconcile, opening a log, Re-sync) parses a run's
//! transcript through [`parse_run`]: a run without earlier files reads its one file
//! as before; a chained run reads its files as one transcript ([`merge_texts`]).
//! "Did it grow" stays a question about the newest file only.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use sqlx::{SqliteConnection, SqlitePool};

use super::sessions::{claude_sessions_dirs, parse_transcript_text, pick_claude_transcript, ParsedTranscript};
use crate::runs::transcript_continuation::{continued_in, CONTINUED_IN};

/// One earlier session of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChainLink {
    pub session_id: String,
    /// The copy seen when the link was written; `None` = look it up in the stores.
    pub transcript_path: Option<String>,
}

/// Earlier sessions of `run_id`, oldest first; empty for a run read from one file.
pub(crate) async fn links(db: &SqlitePool, run_id: &str) -> Result<Vec<ChainLink>, String> {
    let rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT session_id, transcript_path FROM run_transcript_chain WHERE run_id = ? ORDER BY seq")
            .bind(run_id)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|(session_id, transcript_path)| ChainLink { session_id, transcript_path }).collect())
}

/// Append `session_id` as the run's newest earlier session. Takes a connection so the
/// caller can do it in the transaction that moves the run to the next file; a session
/// already in the run's chain is refused (UNIQUE), so a racing second append fails.
// Written by the `continued-in` detection, which lands after this module.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn append(
    conn: &mut SqliteConnection,
    run_id: &str,
    session_id: &str,
    transcript_path: Option<&str>,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO run_transcript_chain (run_id, seq, session_id, transcript_path, added_at) \
         SELECT ?, COALESCE(MAX(seq) + 1, 0), ?, ?, ? FROM run_transcript_chain WHERE run_id = ?",
    )
    .bind(run_id)
    .bind(session_id)
    .bind(transcript_path)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(run_id)
    .execute(conn)
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The part of an earlier file that belongs to the conversation: everything before its
/// last `continued-in` record naming `next`. That record and the lines after it are the
/// CLI's bookkeeping of the move (`last-prompt`, `cost-state`, …). None when no such
/// record is found.
///
/// Records are found by the compact text `"type":"continued-in"`, the way the CLI writes
/// JSON lines; a record written otherwise is not cut, and the whole file is kept (its
/// bookkeeping lines are skipped by the parser anyway).
pub(super) fn kept_part<'a>(text: &'a str, next: &str) -> Option<&'a str> {
    let marker = format!("\"type\":\"{CONTINUED_IN}\"");
    text.rmatch_indices(&marker).find_map(|(at, _)| {
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        (continued_in(text[start..end].as_bytes()).as_deref() == Some(next)).then_some(&text[..start])
    })
}

/// A run's files read as one transcript. `earlier` = the part of each earlier file that is
/// kept ([`kept_part`], the whole file when its record is not found), oldest first; `head`
/// = the newest file. The new file starts with
/// copies of the old one's last records (same `uuid`): a line whose `uuid` an earlier
/// file had is dropped, so a turn, its usage and its end mark count once. Lines without
/// a `uuid` (metadata) are kept for the parser to use or skip as it does for one file.
pub(super) fn merge_texts(earlier: &[String], head: &str) -> String {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = String::new();
    let parts = earlier.iter().map(String::as_str).chain([head]);
    for part in parts {
        let mut ids = Vec::new();
        for line in part.lines().filter(|l| !l.trim().is_empty()) {
            if let Some(id) = super::transcript_copies::head(line.as_bytes()).and_then(|h| h.uuid) {
                if seen.contains(&id) {
                    continue;
                }
                ids.push(id);
            }
            out.push_str(line);
            out.push('\n');
        }
        seen.extend(ids);
    }
    out
}

/// Run a transcript parser on the blocking pool. A transcript can be tens of
/// MB; parsing it on an async worker thread stalled every other task on that
/// thread, DB queries included (RT-29). A parser that panics counts as
/// unparsable.
pub(crate) async fn parse_off_runtime(
    parse: fn(&Path, &str) -> Option<ParsedTranscript>,
    file: &Path,
    project_path: &str,
) -> Option<ParsedTranscript> {
    let (file, project_path) = (file.to_path_buf(), project_path.to_string());
    tokio::task::spawn_blocking(move || parse(&file, &project_path))
        .await
        .ok()
        .flatten()
}

/// The transcript of run `run_id` whose newest file is `file`: `parse(file)` when the run
/// has no earlier files, else the whole chain merged (off the async runtime, like
/// [`parse_off_runtime`]). `Ok(None)`, so the caller keeps the log as it is, when a file
/// of the chain is found in no store or cannot be read: a log rebuilt from what is left
/// would drop history it already shows. A DB error is passed up, as the sync's own
/// queries do.
///
/// Chains are Claude only (only the Claude CLI writes `continued-in`): `parse` is used
/// for a run without earlier files; a chained run of another engine is left as it is.
pub(crate) async fn parse_run(
    db: &SqlitePool,
    run_id: &str,
    parse: fn(&Path, &str) -> Option<ParsedTranscript>,
    file: &Path,
    cwd: &str,
) -> Result<Option<ParsedTranscript>, String> {
    let chain = links(db, run_id).await?;
    if chain.is_empty() {
        return Ok(parse_off_runtime(parse, file, cwd).await);
    }
    let row: Option<(Option<String>, String)> = sqlx::query_as("SELECT session_id, engine FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let head = match row {
        Some((Some(head), engine)) if engine == "claude" => head,
        row => {
            let engine = row.map(|(_, engine)| engine);
            tracing::warn!(event = "transcript_chain_read_failed", run_id, ?engine, error = "not a Claude run with a session id");
            return Ok(None);
        }
    };
    let dirs = claude_sessions_dirs(db, cwd).await;
    let (run_id, file, cwd) = (run_id.to_string(), file.to_path_buf(), cwd.to_string());
    let parsed = tokio::task::spawn_blocking(move || {
        let earlier = read_earlier(&run_id, &chain, &head, &dirs)?;
        let head_text = read_link(&run_id, &head, &file)?;
        parse_transcript_text(&merge_texts(&earlier, &head_text), &cwd)
    })
    .await;
    Ok(parsed.ok().flatten())
}

/// The kept part ([`kept_part`]) of each earlier file. A link is looked up like the run's
/// own file (RT-01: its stored path is the tracked copy, a later copy in another store
/// wins). None when one is missing or unreadable.
fn read_earlier(run_id: &str, chain: &[ChainLink], head: &str, dirs: &[PathBuf]) -> Option<Vec<String>> {
    let mut earlier = Vec::with_capacity(chain.len());
    for (i, link) in chain.iter().enumerate() {
        let session_id = link.session_id.as_str();
        let next = chain.get(i + 1).map_or(head, |l| l.session_id.as_str());
        // The id becomes a file name: only a plain one may.
        let tracked = link.transcript_path.as_deref().map(Path::new);
        let found = crate::commands::runs::is_plain_session_id(session_id)
            .then(|| pick_claude_transcript(dirs, session_id, tracked, None))
            .flatten();
        let Some(path) = found else {
            tracing::warn!(event = "transcript_chain_missing", run_id, session_id);
            return None;
        };
        let mut text = read_link(run_id, session_id, &path)?;
        match kept_part(&text, next).map(str::len) {
            Some(kept) => text.truncate(kept),
            None => tracing::warn!(event = "transcript_chain_no_cut", run_id, session_id, next),
        }
        earlier.push(text);
    }
    Some(earlier)
}

/// The text of one file of the chain; None, with a warning, when it cannot be read.
fn read_link(run_id: &str, session_id: &str, path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .map_err(|error| {
            tracing::warn!(event = "transcript_chain_unreadable", run_id, session_id, path = %path.display(), %error);
        })
        .ok()
}

#[cfg(test)]
#[path = "transcript_chain_tests.rs"]
mod tests;
