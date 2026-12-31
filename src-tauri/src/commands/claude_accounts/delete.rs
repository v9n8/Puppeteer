//! Deleting a Claude account. A live run on it refuses the delete; its parked
//! processes close and its login is signed out (`claude auth logout`), since on
//! macOS the CLI may keep that login outside the folder. The row goes in one
//! transaction, then the folder, unless a run's transcript still lives there.
//! Signing out and removing the folder never fail the delete: what is left is
//! swept later by storage cleanup ("deleted accounts").

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::{claude_command, login_session, STATUS_NEEDS_LOGIN};
use crate::commands::account_default::{take_over, trace_default_changed};
use crate::commands::account_delete::{ensure_not_running, retry_io, FS_GAP, FS_TRIES};
use crate::commands::account_delete_impact::{check_unchanged, plan_in_tx, Deleted};
use crate::commands::cli_login::TreeGuard;
use crate::db::Db;
use crate::runs::account_switch::Engine;
use crate::runs::sidecar::apply_claude_config_dir;
use crate::runs::{warm_idle, RunRegistry};
use crate::storage_cleanup::{accounts, fs_safe};

const ACCOUNT_IN_USE: &str =
    "claude_account_in_use: A running session uses this Claude account. Stop it, then delete the account.";

/// `claude auth logout` only removes the stored login; past this the delete goes on.
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(30);

/// The body of `delete_claude_account`. The run check and the preview's
/// `expected` fingerprint come first, so a refused delete changes nothing: no
/// parked process closed, no login cancelled. Returns the applied plan and the
/// default's hand-over.
pub(super) async fn delete_inner(
    db: &Db,
    registry: &RunRegistry,
    root: &Path,
    id: &str,
    expected: Option<&str>,
) -> Result<Deleted, String> {
    ensure_not_running(registry, Engine::Claude, id, ACCOUNT_IN_USE).await?;
    check_unchanged(db, Engine::Claude, id, expected).await?;
    // Parked processes are out of the registry, so they are no live run. They
    // close before the logout so none holds the folder or outlives its login.
    warm_idle::close_account(id).await;
    if let Some(session) = login_session(id) {
        session.cancel.notify_one();
    }
    remove_account(db, registry, root, id, LOGOUT_TIMEOUT, expected).await
}

/// Only a folder of `root` is signed out or removed, so a tampered row can't
/// point the delete anywhere else.
fn is_managed(root: &Path, dir: &Path) -> bool {
    dir.parent() == Some(root)
}

/// Sign out, delete the row, then remove the folder.
async fn remove_account(
    db: &Db,
    registry: &RunRegistry,
    root: &Path,
    id: &str,
    logout_timeout: Duration,
    expected: Option<&str>,
) -> Result<Deleted, String> {
    let dir: Option<String> = sqlx::query_scalar("SELECT config_dir FROM claude_accounts WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let dir = dir
        .filter(|d| !d.trim().is_empty())
        .map(PathBuf::from)
        .filter(|d| is_managed(root, d));
    // Not followed: a link in the folder's place is no account of ours to sign out.
    let signing_out = dir.as_deref().filter(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir()));
    if let Some(dir) = signing_out {
        logout_best_effort(db, dir, id, logout_timeout).await;
    }
    // A session may have started on the account while it was signing out:
    // the account then stays, and its folder with it, shown as needing a login.
    if let Err(e) = ensure_not_running(registry, Engine::Claude, id, ACCOUNT_IN_USE).await {
        tracing::warn!(event = "claude_account_delete_refused_late", account = %id);
        if signing_out.is_some() {
            mark_signed_out(db, id).await;
        }
        return Err(e);
    }
    // A row that can't go (the plan changed since the preview…) keeps the account, signed out.
    let deleted = match delete_account_row(db, id, expected).await {
        Ok(deleted) => deleted,
        Err(e) => {
            if signing_out.is_some() {
                mark_signed_out(db, id).await;
            }
            return Err(e);
        }
    };
    if let Some(dir) = dir {
        remove_dir_best_effort(db, root, &dir, id).await;
    }
    Ok(deleted)
}

/// The row of an account kept after its logout says so, so Settings asks for a
/// login instead of showing it ready.
async fn mark_signed_out(db: &Db, id: &str) {
    let marked = sqlx::query("UPDATE claude_accounts SET status = ? WHERE id = ?")
        .bind(STATUS_NEEDS_LOGIN)
        .bind(id)
        .execute(db)
        .await;
    if let Err(e) = marked {
        tracing::warn!(event = "claude_account_status_failed", account = %id, error = %e);
    }
}

/// Projects, runs and schedules on the account fall back to the default (unset); when it
/// was the default, another account takes over (`account_default::take_over`).
/// With no default at all, projects run on the global login, so none is made
/// up. All or nothing, and nothing when the plan differs from `expected`.
async fn delete_account_row(db: &Db, id: &str, expected: Option<&str>) -> Result<Deleted, String> {
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let plan = plan_in_tx(&mut tx, Engine::Claude, id, expected).await?;
    let row: Option<(String, bool)> = sqlx::query_as("SELECT label, is_default FROM claude_accounts WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    for sql in [
        "UPDATE projects SET claude_account_id = NULL WHERE claude_account_id = ?",
        "UPDATE runs SET claude_account_id = NULL WHERE claude_account_id = ?",
        "UPDATE schedules SET account_id = NULL WHERE account_id = ? AND engine = 'claude'",
        "DELETE FROM claude_accounts WHERE id = ?",
    ] {
        sqlx::query(sql)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    let change = match row {
        Some((label, true)) => Some(take_over(&mut tx, Engine::Claude, id, label).await?),
        _ => None,
    };
    tx.commit().await.map_err(|e| e.to_string())?;
    if let Some(change) = &change {
        trace_default_changed(change);
    }
    Ok(Deleted { plan, change })
}

/// `claude auth logout` under the account's folder, built like `auth_status`.
/// Never fails the delete: a missing CLI, an error or a hang is only logged,
/// without the CLI's output (it could quote the login).
async fn logout_best_effort(db: &Db, dir: &Path, id: &str, timeout: Duration) {
    let mut cmd = match claude_command(db).await {
        Ok(cmd) => cmd,
        Err(e) => {
            tracing::warn!(event = "claude_account_logout_failed", account = %id, error = %e);
            return;
        }
    };
    cmd.arg("auth")
        .arg("logout")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    crate::runs::host_session_env::scrub(&mut cmd);
    apply_claude_config_dir(&mut cmd, Some(&dir.to_string_lossy()));
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            tracing::warn!(event = "claude_account_logout_failed", account = %id, error = %e);
            return;
        }
    };
    // On Windows a timed-out `claude.cmd` leaves node holding files in the
    // folder: the guard ends that tree so the removal can go through.
    let mut tree = TreeGuard::adopt(child.id());
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            tree.exited();
            if !status.success() {
                tracing::warn!(event = "claude_account_logout_failed", account = %id, status = %status);
            }
        }
        Ok(Err(e)) => tracing::warn!(event = "claude_account_logout_failed", account = %id, error = %e),
        Err(_) => tracing::warn!(event = "claude_account_logout_failed", account = %id, error = "timed out"),
    }
}

/// Remove the account's folder unless a run's transcript lives in it (the same
/// rule as the storage cleanup sweep), so that run can still resume.
async fn remove_dir_best_effort(db: &Db, root: &Path, dir: &Path, id: &str) {
    if std::fs::symlink_metadata(dir).is_err() {
        return;
    }
    let transcripts = match accounts::transcript_paths(db).await {
        Ok(transcripts) => transcripts,
        Err(e) => {
            tracing::warn!(event = "claude_account_dir_remove_failed", account = %id, error = %e);
            return;
        }
    };
    if accounts::holds_transcript(dir, &accounts::canonical(dir), &transcripts) {
        tracing::info!(event = "claude_account_dir_kept", account = %id);
        return;
    }
    // Links inside (`skills`, `settings.json`…) go as links: the global config stays.
    let removed = retry_io(FS_TRIES, FS_GAP, || fs_safe::remove_account_dir(root, dir).map_err(std::io::Error::other)).await;
    if let Err(e) = removed {
        tracing::warn!(event = "claude_account_dir_remove_failed", account = %id, error = %e);
    }
}

#[cfg(test)]
#[path = "delete_tests.rs"]
mod tests;
