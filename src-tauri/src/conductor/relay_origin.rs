//! AU-43: a Conductor's relayed sends and worker launches obey the remote
//! permission ceiling when the Conductor's turn came from a paired device.
//!
//! A Conductor's tool calls reach the app as separate MCP HTTP requests
//! (`mcp_http.rs`), outside the future that delivered its turn, so the
//! task-local origin of `runs::codex_mode_origin` is not in scope there. The
//! only key a tool has is the Conductor's run id, so who last handed that
//! Conductor a turn is kept per run, in memory and in
//! `conductor_sessions.turn_origin` (an app restart or an auto-wake keeps it):
//! * set remote by every paired-device send (`codex_mode_origin::from_remote`),
//!   a bridge `start_conductor` and a bridge `steer_run`;
//! * set local by a desktop send or start;
//! * never changed by the app's own turns (auto-wake, worker reports, FAIL
//!   retry): they carry on the last turn-giver's instruction.
//!
//! Reading it: a stored NULL is a Conductor from before AU-43 and counts as
//! local (its behaviour until now). Anything that cannot be read (no session
//! row, a database error) counts as remote: fail closed.
//!
//! While a Conductor's turn is remote, a relayed send to a worker is built as
//! a remote send ([`relayed`]) and a worker start / resume / FAIL retry is
//! checked by the ceiling ([`launch_mode`]): Bypass permissions / Don't ask is
//! refused with a coded, audited error, never clamped.

use std::collections::HashMap;
use std::future::Future;
#[cfg(not(test))]
use std::sync::OnceLock;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use crate::db::Db;
use crate::remote::permission_ceiling::{gate, Scope};

/// Run id → its last turn came from a paired device.
static TURN: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The app's database, for the marks set where no handle is passed
/// ([`mark`]). Set once at startup.
#[cfg(not(test))]
static DB: OnceLock<Db> = OnceLock::new();

// Tests: per test thread (`#[tokio::test]` runs on it), so a pool from another
// test (`db::init_db`) is never used; unset → memory only.
#[cfg(test)]
thread_local! {
    static DB: std::cell::RefCell<Option<Db>> = const { std::cell::RefCell::new(None) };
}

/// The waits before rewriting a `'remote'` mark whose write failed; the last
/// one repeats until the write succeeds.
const RETRY_DELAYS: [Duration; 5] =
    [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(60)];

fn turns() -> MutexGuard<'static, HashMap<String, bool>> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn origin(remote: bool) -> &'static str {
    if remote {
        "remote"
    } else {
        "local"
    }
}

/// Startup: marks are stored from now on.
pub fn attach(db: &Db) {
    #[cfg(not(test))]
    let _ = DB.set(db.clone());
    #[cfg(test)]
    DB.with(|d| *d.borrow_mut() = Some(db.clone()));
}

fn attached() -> Option<Db> {
    #[cfg(not(test))]
    return DB.get().cloned();
    #[cfg(test)]
    return DB.with(|d| d.borrow().clone());
}

/// `run_id` was just handed a turn (remote: by a paired device).
pub async fn mark(run_id: &str, remote: bool) {
    match attached() {
        Some(db) => save(&db, run_id, remote).await,
        None => {
            turns().insert(run_id.to_string(), remote);
        }
    }
}

/// [`mark`] with the database in hand. Only a Conductor has a session row, so
/// any other run is kept in memory only.
///
/// A failed `'remote'` write would leave the previous value stored (`'local'`
/// or a legacy NULL, both read as local after a restart), so it is rewritten
/// in the background until it lands or the run's mark is no longer remote. A
/// failed `'local'` write leaves a stricter value stored and is not retried.
pub async fn save(db: &Db, run_id: &str, remote: bool) {
    if let Err(e) = store(db, run_id, remote).await {
        tracing::warn!(event = "conductor_turn_origin_save_failed", run_id = %run_id, error = %e);
        if remote {
            tokio::spawn(rewrite_remote(db.clone(), run_id.to_string()));
        }
    }
}

/// The wait before the next rewrite of a failed `'remote'` mark, or None to
/// stop: the run's mark (`cached`) is no longer remote (a later turn-giver, a
/// deleted run).
fn retry_wait(cached: Option<bool>, attempt: usize) -> Option<Duration> {
    (cached == Some(true)).then(|| RETRY_DELAYS[attempt.min(RETRY_DELAYS.len() - 1)])
}

async fn rewrite_remote(db: Db, run_id: String) {
    let mut attempt = 0;
    loop {
        let cached = || turns().get(&run_id).copied();
        let Some(wait) = retry_wait(cached(), attempt) else { return };
        tokio::time::sleep(wait).await;
        if cached() != Some(true) {
            return;
        }
        let write = sqlx::query("UPDATE conductor_sessions SET turn_origin = 'remote' WHERE id = ?").bind(&run_id).execute(&db).await;
        match write {
            Ok(_) => return,
            Err(e) => tracing::warn!(event = "conductor_turn_origin_save_failed", run_id = %run_id, attempt, error = %e),
        }
        attempt += 1;
    }
}

async fn store(db: &Db, run_id: &str, remote: bool) -> Result<(), String> {
    turns().insert(run_id.to_string(), remote);
    sqlx::query("UPDATE conductor_sessions SET turn_origin = ? WHERE id = ?")
        .bind(origin(remote))
        .bind(run_id)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `start_conductor`, after the session row exists: the goal is the first turn.
/// An error stops the start, so no Conductor runs with nothing stored (a
/// stored NULL would read as local).
pub async fn started(db: &Db, run_id: &str, remote: bool) -> Result<(), String> {
    store(db, run_id, remote).await
}

/// `steer_run`: a bridge steer makes the turn remote; a desktop steer
/// extends the current turn and changes nothing.
pub async fn steered<R: tauri::Runtime>(webview: &tauri::Webview<R>, db: &Db, run_id: &str) {
    if crate::remote::guard::from_remote_bridge(webview) {
        save(db, run_id, true).await;
    }
}

/// The run was deleted (its session row goes with it).
pub fn forget(run_id: &str) {
    turns().remove(run_id);
}

/// Whether the Conductor's current turn counts as a paired device's.
pub async fn remote_turn(db: &Db, conductor_run_id: &str) -> bool {
    if let Some(remote) = turns().get(conductor_run_id).copied() {
        return remote;
    }
    let row = sqlx::query_scalar::<_, Option<String>>("SELECT turn_origin FROM conductor_sessions WHERE id = ?")
        .bind(conductor_run_id)
        .fetch_optional(db)
        .await;
    match row {
        // NULL: from before AU-43, local; anything but "local" fails closed.
        Ok(Some(stored)) => {
            let remote = stored.is_some_and(|o| o != "local");
            turns().entry(conductor_run_id.to_string()).or_insert(remote);
            remote
        }
        Ok(None) => true,
        Err(e) => {
            tracing::warn!(event = "conductor_turn_origin_read_failed", run_id = %conductor_run_id, error = %e);
            true
        }
    }
}

/// `send` (the Conductor's message to `worker_id`) built with the origin of
/// the Conductor's turn: a remote turn's relay is a remote send.
pub async fn relayed<F: Future>(db: &Db, conductor_run_id: &str, worker_id: &str, send: F) -> F::Output {
    if remote_turn(db, conductor_run_id).await {
        crate::runs::codex_mode_origin::from_remote(worker_id, send).await
    } else {
        send.await
    }
}

/// The mode to start / resume `worker_id` in: `mode` itself, or a coded,
/// audited `permission_mode_not_allowed` error when the Conductor's turn is
/// remote and the ceiling refuses `mode`.
pub async fn launch_mode(db: &Db, conductor_run_id: &str, worker_id: &str, mode: String, action: &str) -> Result<String, String> {
    let remote = remote_turn(db, conductor_run_id).await;
    check(db, remote, worker_id, mode, action).await
}

/// [`launch_mode`] for `session_spawn`: a refused worker is released (its
/// slot and its reserved row), as when its worktree cannot be made.
pub async fn spawn_mode(db: &Db, cst: &super::ConductorState, conductor_run_id: &str, worker_id: &str, mode: String) -> Result<String, String> {
    let checked = launch_mode(db, conductor_run_id, worker_id, mode, "conductor:session_spawn").await;
    if checked.is_err() {
        cst.unregister_session(worker_id);
        let _ = sqlx::query("DELETE FROM runs WHERE id = ?").bind(worker_id).execute(db).await;
    }
    checked
}

async fn check(db: &Db, remote: bool, worker_id: &str, mode: String, action: &str) -> Result<String, String> {
    if !remote {
        return Ok(mode);
    }
    let checked = gate(db, None, true, Scope::Run(worker_id), Some(mode.clone()), action).await?;
    Ok(checked.unwrap_or(mode))
}

#[cfg(test)]
#[path = "relay_origin_tests.rs"]
mod tests;
