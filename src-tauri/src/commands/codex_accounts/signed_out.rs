//! A Codex run found its account signed out: the sidecar's `account/read`
//! check, or a turn that failed `unauthorized`, sends a `_puppeteer_error` with
//! `code: "codex_not_logged_in"`. The account is marked as needing a new login,
//! so the list shows it and auto-balance stops picking it, without waiting for
//! the user to check it by hand.

use serde_json::Value;
use tauri::AppHandle;

use super::super::accounts_sync::{emit_changed, AccountKind};
use super::super::account_balance::{self, BalanceEngine};
use super::STATUS_NEEDS_LOGIN;
use crate::db::Db;

pub(crate) const NOT_LOGGED_IN: &str = "codex_not_logged_in";

/// The account to mark for line `line` of a run of `engine` spawned on
/// `account`: only a Codex run, only that code, and only a Puppeteer account
/// (no account is the global `~/.codex` login, which has no row).
pub(crate) fn signed_out_account<'a>(engine: &str, line: &Value, account: Option<&'a str>) -> Option<&'a str> {
    let coded = line.get("type").and_then(Value::as_str) == Some("_puppeteer_error")
        && line.get("code").and_then(Value::as_str) == Some(NOT_LOGGED_IN);
    (engine == "codex" && coded).then_some(account).flatten().filter(|id| !id.trim().is_empty())
}

/// `Ok(true)` when the row changed. An account already marked is left as is,
/// so a run that fails twice (error, then turn end) or many runs notify once.
pub(super) async fn mark_needs_login(db: &Db, id: &str) -> Result<bool, String> {
    let done = sqlx::query("UPDATE codex_accounts SET status = ?, last_checked_at = ? WHERE id = ? AND status <> ?")
        .bind(STATUS_NEEDS_LOGIN)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(id)
        .bind(STATUS_NEEDS_LOGIN)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() > 0)
}

/// Mark account `id` signed out and tell the app, as `validate_codex_account`
/// does for a failed check. Never fails the run's drain: errors are logged.
pub(crate) async fn on_signed_out(app: &AppHandle, db: &Db, id: &str) {
    match mark_needs_login(db, id).await {
        Ok(true) => {
            if let Err(e) = super::super::models::invalidate(db, "codex", id).await {
                tracing::warn!(event = "codex_account_models_invalidate_failed", account = %id, error = %e);
            }
            emit_changed(app, AccountKind::Codex);
            account_balance::request_eval(app, BalanceEngine::Codex);
            tracing::info!(event = "codex_account_signed_out", account = %id);
        }
        Ok(false) => {}
        Err(e) => tracing::warn!(event = "codex_account_mark_failed", account = %id, error = %e),
    }
}

#[cfg(test)]
#[path = "signed_out_tests.rs"]
mod tests;
