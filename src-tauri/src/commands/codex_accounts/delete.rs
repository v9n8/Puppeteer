//! Deleting a Codex account. A live run on it refuses the delete; a signed-in
//! account is signed out first (`codex logout`), so its login does not outlive
//! it. The home is moved aside before the row goes and removed after, so a
//! crash leaves either the whole account or an id-named `.trash-<id>` folder,
//! never a row without its home or an anonymous home without a row.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::{codex_command, delete_account_row, login_session, signed_out};
use crate::commands::account_delete::{ensure_not_running, retry_io, FS_GAP, FS_TRIES};
use crate::commands::account_delete_impact::{check_unchanged, Deleted};
use crate::commands::cli_login::TreeGuard;
use crate::db::Db;
use crate::runs::account_switch::Engine;
use crate::runs::RunRegistry;

const ACCOUNT_IN_USE: &str =
    "codex_account_in_use: A running session uses this Codex account. Stop it, then delete the account.";

/// `codex logout` only removes the stored login; past this the delete goes on.
pub(super) const LOGOUT_TIMEOUT: Duration = Duration::from_secs(30);

/// Held while a home moves to its trash and the row goes (or the home comes
/// back), and by the startup reconcile around its restore: otherwise the
/// reconcile could see "trash + row" mid-delete and move the home back.
pub(super) static HOME_MOVES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The body of `delete_codex_account`. The run check and the preview's
/// `expected` fingerprint come first, so a refused delete changes nothing, not
/// even a login in flight. Returns the applied plan and the default's hand-over.
pub(super) async fn delete_inner(
    db: &Db,
    registry: &RunRegistry,
    root: &Path,
    id: &str,
    expected: Option<&str>,
) -> Result<Deleted, String> {
    ensure_not_running(registry, Engine::Codex, id, ACCOUNT_IN_USE).await?;
    check_unchanged(db, Engine::Codex, id, expected).await?;
    if let Some(session) = login_session(id) {
        session.notify_one();
    }
    remove_account(db, registry, root, id, LOGOUT_TIMEOUT, expected).await
}

/// What deleting the account does to its home.
#[derive(Debug, PartialEq)]
struct Plan {
    /// Run `codex logout` under the home first.
    logout: bool,
    /// Move the home here before the row goes.
    trash: Option<PathBuf>,
}

/// Only a home that is a folder of `root` is touched, so a tampered row can't
/// point the delete (or a logout) anywhere else.
fn plan(root: &Path, home: &Path, id: &str, has_auth: bool) -> Plan {
    let managed = home.parent() == Some(root);
    Plan {
        logout: managed && has_auth,
        trash: managed.then(|| root.join(format!(".trash-{id}"))),
    }
}

/// Sign out, move the home aside, delete the row, then remove the home. When
/// the row can't go, the home is moved back and the account stays whole.
async fn remove_account(
    db: &Db,
    registry: &RunRegistry,
    root: &Path,
    id: &str,
    logout_timeout: Duration,
    expected: Option<&str>,
) -> Result<Deleted, String> {
    let home: Option<String> = sqlx::query_scalar("SELECT home_dir FROM codex_accounts WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let Some(home) = home.map(PathBuf::from) else {
        return delete_account_row(db, id, expected).await;
    };
    let plan = plan(root, &home, id, home.join("auth.json").is_file());
    if plan.logout {
        logout_best_effort(db, &home, id, logout_timeout).await;
    }
    // A session may have started on the account while it was signing out:
    // the account then stays, home and all, shown as needing a login.
    if let Err(e) = ensure_not_running(registry, Engine::Codex, id, ACCOUNT_IN_USE).await {
        tracing::warn!(event = "codex_account_delete_refused_late", account = %id);
        if plan.logout {
            mark_signed_out(db, id).await;
        }
        return Err(e);
    }
    let moves = HOME_MOVES.lock().await;
    let trash = match plan.trash {
        Some(trash) if home.is_dir() => {
            // Not followed: the shared entries are links, so `~/.codex` is untouched.
            retry_io(FS_TRIES, FS_GAP, || std::fs::rename(&home, &trash))
                .await
                .map_err(|e| format!("{}: {e}", home.display()))?;
            Some(trash)
        }
        _ => None,
    };
    let deleted = match delete_account_row(db, id, expected).await {
        Ok(deleted) => deleted,
        Err(e) => {
            if let Some(trash) = &trash {
                if let Err(restore) = retry_io(FS_TRIES, FS_GAP, || std::fs::rename(trash, &home)).await {
                    tracing::warn!(event = "codex_account_restore_failed", account = %id, error = %restore);
                }
            }
            // Kept after its logout (the plan changed since the preview…): it needs a new login.
            if plan.logout {
                mark_signed_out(db, id).await;
            }
            return Err(e);
        }
    };
    drop(moves);
    if let Some(trash) = trash {
        // The account is gone already; what is left keeps its id in the name.
        if let Err(e) = retry_io(FS_TRIES, FS_GAP, || std::fs::remove_dir_all(&trash)).await {
            tracing::warn!(event = "codex_account_trash_failed", account = %id, error = %e);
        }
    }
    Ok(deleted)
}

/// The row of an account kept after its logout says so, so Settings asks for a
/// login instead of showing it ready.
async fn mark_signed_out(db: &Db, id: &str) {
    if let Err(mark) = signed_out::mark_needs_login(db, id).await {
        tracing::warn!(event = "codex_account_status_failed", account = %id, error = %mark);
    }
}

/// `codex logout` under the account's home. Never fails the delete: a missing
/// CLI, an error or a hang is only logged, without the CLI's output (it could
/// quote the login).
pub(super) async fn logout_best_effort(db: &Db, home: &Path, id: &str, timeout: Duration) {
    let mut cmd = match codex_command(db, Some(&home.to_string_lossy())).await {
        Ok(cmd) => cmd,
        Err(e) => {
            tracing::warn!(event = "codex_account_logout_failed", account = %id, error = %e);
            return;
        }
    };
    cmd.arg("logout")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            tracing::warn!(event = "codex_account_logout_failed", account = %id, error = %e);
            return;
        }
    };
    // On Windows a timed-out `codex.cmd` leaves node holding files in the home:
    // the guard ends that tree so the move of the home can go through.
    let mut tree = TreeGuard::adopt(child.id());
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            tree.exited();
            if !status.success() {
                tracing::warn!(event = "codex_account_logout_failed", account = %id, status = %status);
            }
        }
        Ok(Err(e)) => tracing::warn!(event = "codex_account_logout_failed", account = %id, error = %e),
        Err(_) => tracing::warn!(event = "codex_account_logout_failed", account = %id, error = "timed out"),
    }
}

#[cfg(test)]
#[path = "delete_tests.rs"]
mod tests;
