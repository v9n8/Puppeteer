//! Purging a card that stands for several Claude sessions (RT-59).
//!
//! Once the CLI continued a session in new files (`session_continuation`), a run holds
//! its newest session and keeps the earlier ones in its chain (`transcript_chain`). A
//! purge (`runs::trash_ops`) covers all of them: every earlier session is tombstoned and
//! its files go like the newest one's. The sessions the newest one was continued in
//! after the card's last sync are tombstoned too, so they never come back as a card of
//! their own, but their files stay: the card never showed them, and the CLI may still
//! be writing them.

use std::path::PathBuf;

use sqlx::SqlitePool;

use super::runs::is_plain_session_id;
use super::sessions::{claude_sessions_dirs, pick_claude_transcript};
use super::transcript_chain::{self, ChainLink};
use crate::runs::transcript_continuation::continued_in_file;

/// More moves than any real chain has: a guard against a loop the checks missed.
const MAX_SUCCESSORS: usize = 16;

/// What a purge must also cover when the card spans several CLI sessions.
#[derive(Debug, Default)]
pub(crate) struct ChainPurge {
    links: Vec<ChainLink>,
    successors: Vec<String>,
}

/// Read what purging run `run_id` must cover besides its own session: call it before the
/// run's row is deleted (that drops its chain). Empty for a run of another engine or
/// without a session. A database error is returned, so the purge stops before deleting
/// anything; an unreadable file only ends the successor walk.
pub(crate) async fn collect(
    db: &SqlitePool,
    run_id: &str,
    project_id: &str,
    engine: &str,
    session_id: Option<&str>,
    transcript_path: Option<&str>,
    cwd: &str,
) -> Result<ChainPurge, String> {
    let Some(head) = session_id.filter(|_| engine == "claude") else {
        return Ok(ChainPurge::default());
    };
    let mut links = transcript_chain::links(db, run_id).await?;
    // Their ids become file names below: never anything but a plain id.
    links.retain(|l| {
        let plain = is_plain_session_id(&l.session_id);
        if !plain {
            tracing::warn!(event = "chain_purge_link_skipped", run_id, session_id = %l.session_id);
        }
        plain
    });
    let dirs = claude_sessions_dirs(db, cwd).await;
    let mut seen: Vec<String> = links.iter().map(|l| l.session_id.clone()).collect();
    seen.push(head.to_string());
    let (head, tracked) = (head.to_string(), transcript_path.map(PathBuf::from));
    let found = tokio::task::spawn_blocking(move || {
        let file = pick_claude_transcript(&dirs, &head, tracked.as_deref(), None);
        continued_sessions(&dirs, file, seen)
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut successors = Vec::new();
    for next in found {
        // Another card holds it: a tombstone would stop that card's sync.
        if held_elsewhere(db, run_id, project_id, &next).await? {
            tracing::info!(event = "chain_purge_successor_held", run_id, session_id = %next);
            break;
        }
        successors.push(next);
    }
    if !successors.is_empty() {
        tracing::info!(event = "chain_purge_successors", run_id, successors = ?successors);
    }
    Ok(ChainPurge { links, successors })
}

impl ChainPurge {
    /// The earlier sessions (id, stored transcript path): their files go like the head's.
    pub(crate) fn links(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.links.iter().map(|l| (l.session_id.as_str(), l.transcript_path.as_deref()))
    }

    /// Tombstone every earlier session and every successor. The run's row is already gone
    /// here, so a failure is logged rather than stopping the purge halfway.
    pub(crate) async fn tombstone(&self, db: &SqlitePool, project_id: &str) {
        let ids = self.links.iter().map(|l| l.session_id.as_str()).chain(self.successors.iter().map(String::as_str));
        for sid in ids {
            if let Err(error) = tombstone(db, project_id, sid).await {
                tracing::warn!(event = "chain_purge_tombstone_failed", project_id, session_id = sid, %error);
            }
        }
    }
}

/// Record Claude session `session_id` as deleted in the project: no sync imports it again.
pub(crate) async fn tombstone(db: &SqlitePool, project_id: &str, session_id: &str) -> Result<(), String> {
    sqlx::query(
        "INSERT OR IGNORE INTO deleted_sessions (project_id, session_id, engine, deleted_at) VALUES (?, ?, 'claude', ?)",
    )
    .bind(project_id)
    .bind(session_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(db)
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Whether `session_id` was deleted in the project.
pub(crate) async fn is_tombstoned(db: &SqlitePool, project_id: &str, session_id: &str) -> Result<bool, String> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deleted_sessions WHERE project_id = ? AND session_id = ?)")
        .bind(project_id)
        .bind(session_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
}

/// Whether a run of the project other than `run_id` holds `session_id`, as its session or
/// in its chain.
async fn held_elsewhere(db: &SqlitePool, run_id: &str, project_id: &str, session_id: &str) -> Result<bool, String> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runs WHERE project_id = ?1 AND id <> ?2 AND session_id = ?3) \
             OR EXISTS(SELECT 1 FROM run_transcript_chain c JOIN runs r ON r.id = c.run_id \
                       WHERE r.project_id = ?1 AND c.run_id <> ?2 AND c.session_id = ?3)",
    )
    .bind(project_id)
    .bind(run_id)
    .bind(session_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())
}

/// The sessions the transcript at `file` was continued in, in order, each read from the
/// previous one's file: stops at a missing or unreadable file, a session in `seen` (a
/// loop) or after [`MAX_SUCCESSORS`].
fn continued_sessions(dirs: &[PathBuf], mut file: Option<PathBuf>, mut seen: Vec<String>) -> Vec<String> {
    let mut found = Vec::new();
    while let Some(path) = file.take() {
        if found.len() == MAX_SUCCESSORS {
            break;
        }
        let next = match continued_in_file(&path) {
            Ok(Some(id)) if is_plain_session_id(&id) => id,
            Ok(_) => break,
            Err(error) => {
                tracing::warn!(event = "chain_purge_unreadable", path = %path.display(), %error);
                break;
            }
        };
        if seen.contains(&next) {
            break;
        }
        file = pick_claude_transcript(dirs, &next, None, None);
        seen.push(next.clone());
        found.push(next);
    }
    found
}

#[cfg(test)]
#[path = "chain_purge_tests.rs"]
mod tests;
