//! Revoke all: one desktop action that takes every phone's access away. It ends the session (the
//! phone is signed out, its notifications stop, the relay room is freed) and clears the master
//! password, so no phone can sign in again without a new pairing code.
//!
//! Desktop only (not in the phone's command allow-list), and not behind the Remote control switch:
//! cleaning up has to work after the owner turned the feature off.

use crate::db::Db;
use crate::remote::{audit, commands, keychain, session_store, RemoteState};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
pub struct RevokeAllOutcome {
    /// A master password was set and is now cleared.
    pub cleared_master_password: bool,
}

/// Revoke every phone's access. A step that fails does not stop the later ones; the error then
/// names the failed steps (`remote_revoke_incomplete: <step>: <detail>`).
#[tauri::command]
pub async fn remote_revoke_all(db: State<'_, Db>, state: State<'_, RemoteState>) -> Result<RevokeAllOutcome, String> {
    revoke_all(db.inner(), state.inner()).await
}

pub(crate) async fn revoke_all(db: &Db, state: &RemoteState) -> Result<RevokeAllOutcome, String> {
    let mut failed: Vec<(&str, String)> = Vec::new();
    // The password goes first: while it is set, the agent keeps the password login open, and a
    // login there would bind a fresh session once the old one is gone. Always written, so a store
    // that cannot be read is reported instead of passing for "no password".
    let had_master_password = keychain::has_master_password().await;
    let cleared_master_password = match keychain::set_master_password(String::new()).await {
        Ok(()) => had_master_password,
        Err(e) => {
            failed.push(("clear_master_password", e));
            false
        }
    };
    state.announce_signal.notify_one();
    // Ends the session in its pinned order: the stored credential goes before its push devices.
    let mut forgotten = commands::end_session(db, state).await;
    // A password login that finished before the agent saw the clear bound a fresh session: end it too.
    let rebound = state.bound.lock().await.is_some();
    if rebound {
        forgotten &= commands::end_session(db, state).await;
    }
    if !forgotten {
        failed.push(("end_session", "the stored session could not be deleted".into()));
    }
    let (result, reason) = match failed_steps(&failed) {
        None => (audit::RESULT_ACCEPTED, None),
        Some(steps) => (audit::RESULT_REJECTED, Some(steps)),
    };
    audit::audit(db, None, None, None, "revoke_all", result, reason.as_deref()).await;
    match incomplete_error(&failed) {
        None => Ok(RevokeAllOutcome { cleared_master_password }),
        Some(e) => Err(e),
    }
}

/// The failed steps' names for the audit row (never their detail), `None` when all succeeded.
fn failed_steps(failed: &[(&str, String)]) -> Option<String> {
    (!failed.is_empty()).then(|| failed.iter().map(|(step, _)| *step).collect::<Vec<_>>().join(", "))
}

/// The coded error for the UI, `None` when every step succeeded.
fn incomplete_error(failed: &[(&str, String)]) -> Option<String> {
    (!failed.is_empty()).then(|| {
        let steps: Vec<String> = failed.iter().map(|(step, detail)| format!("{step}: {detail}")).collect();
        format!("remote_revoke_incomplete: {}", steps.join("; "))
    })
}

#[cfg(test)]
#[path = "revoke_tests.rs"]
mod tests;
