//! Transcript bytes written by Puppeteer's own Claude process count as mirrored.
//!
//! A warm process (`runs::warm_idle`) outlives its turn by up to `IDLE`; when it is
//! closed, the CLI appends bookkeeping lines (`last-prompt`, `ai-title`, `cost-state`, …)
//! to the transcript. The session sync took that tail for work done outside Puppeteer
//! and rebuilt the run's log from the transcript, dropping what only the app's log has
//! (`quote_set`, `turn`, result and stderr lines).
//!
//! So the run's transcript size (the baseline) is recorded whenever Puppeteer knows its
//! process is the writer: at a park, and at every drain end (the process has exited, its
//! tail is on disk). Between the park and the drain end the run is held and the sync
//! skips it. The drain end records the baseline and lifts the hold under [`gate`], which
//! the sync also takes around reading the run, so no sync sees the run unheld with a
//! baseline that misses the tail.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use sqlx::Row;

/// Runs whose warm process is parked or closing, by (run id, process generation).
static HELD: LazyLock<Mutex<HashSet<(String, u64)>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static GATE: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

fn held() -> std::sync::MutexGuard<'static, HashSet<(String, u64)>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sync leaves `run_id` alone until [`release`] for this `generation`.
pub(crate) fn hold(run_id: &str, generation: u64) {
    held().insert((run_id.to_string(), generation));
}

/// A process of `run_id` is parked or closing.
pub(crate) fn is_held(run_id: &str) -> bool {
    held().iter().any(|(id, _)| id == run_id)
}

/// Taken by the sync around reading a run and checking [`is_held`], and by [`release`]
/// around recording and unholding. Never held while waiting for it with a DB connection.
pub(crate) async fn gate() -> tokio::sync::MutexGuard<'static, ()> {
    GATE.lock().await
}

/// The drain of `generation` ended: record the baseline (the exit tail included), then
/// let the sync see the run again.
pub(crate) async fn release(db: &sqlx::SqlitePool, run_id: &str, generation: u64) {
    let _gate = gate().await;
    record(db, run_id).await;
    held().remove(&(run_id.to_string(), generation));
}

/// Store as mirrored the transcript the run's Claude CLI writes to: its path and size.
pub(crate) async fn record(db: &sqlx::SqlitePool, run_id: &str) {
    let cwd = sqlx::query_scalar::<_, String>(
        "SELECT COALESCE(r.session_cwd, p.path) FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await;
    let cwd = match cwd {
        Ok(Some(cwd)) => cwd,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(event = "transcript_baseline_failed", run_id, error = %e);
            return;
        }
    };
    let dirs = super::sessions::claude_sessions_dirs(db, &cwd).await;
    record_in(db, run_id, &dirs).await;
}

/// [`record`] over the given transcript `dirs`.
pub(crate) async fn record_in(db: &sqlx::SqlitePool, run_id: &str, dirs: &[PathBuf]) {
    let row = sqlx::query("SELECT session_id, engine, transcript_path FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await;
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(event = "transcript_baseline_failed", run_id, error = %e);
            return;
        }
    };
    let engine: String = row.get("engine");
    let Some(session_id) = row.get::<Option<String>, _>("session_id") else { return };
    if engine != "claude" {
        return;
    }
    let tracked = row.get::<Option<String>, _>("transcript_path").map(PathBuf::from);
    let Some(file) = written_copy(dirs, &session_id, tracked) else { return };
    let Ok(size) = std::fs::metadata(&file).map(|m| m.len() as i64) else { return };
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
