//! A Claude run found its account signed out: the CLI ends a turn whose API
//! call was refused for the login with an `assistant` message carrying
//! `error: "authentication_failed"` (the SDK's `SDKAssistantMessageError`),
//! and the sidecar forwards it as is. The account is marked as needing a new
//! login, so the list and the composer show it and auto-balance stops picking
//! it, without waiting for the next check. Codex does the same in
//! `codex_accounts/signed_out.rs`.

use serde_json::Value;
use tauri::AppHandle;

use super::super::accounts_sync::{emit_changed, AccountKind};
use super::super::account_balance::{self, BalanceEngine};
use super::STATUS_NEEDS_LOGIN;
use crate::db::Db;

pub(crate) const AUTH_FAILED: &str = "authentication_failed";

/// The account to mark for line `line` of a run of `engine` spawned on
/// `account`: only a Claude run, only a final turn error for the login (a
/// `system/api_retry` is not final; quota, billing and server errors are not
/// about the login), and only a Puppeteer account (no account is the global
/// login, which has no row).
pub(crate) fn signed_out_account<'a>(engine: &str, line: &Value, account: Option<&'a str>) -> Option<&'a str> {
    let auth_failed = line.get("type").and_then(Value::as_str) == Some("assistant")
        && line.get("error").and_then(Value::as_str) == Some(AUTH_FAILED);
    (engine == "claude" && auth_failed).then_some(account).flatten().filter(|id| !id.trim().is_empty())
}

/// `Ok(true)` when the row changed. An account already marked is left as is,
/// so a run that fails on every retry or many runs notify once.
pub(super) async fn mark_needs_login(db: &Db, id: &str) -> Result<bool, String> {
    let done = sqlx::query("UPDATE claude_accounts SET status = ?, last_checked_at = ? WHERE id = ? AND status <> ?")
        .bind(STATUS_NEEDS_LOGIN)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(id)
        .bind(STATUS_NEEDS_LOGIN)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() > 0)
}

/// Mark account `id` signed out and tell the app, as `validate_claude_account`
/// does for a failed check. `reason` is the SDK error code, never the turn's
/// text (it may quote what the API sent back). Never fails the run's drain:
/// errors are logged.
pub(crate) async fn mark(app: &AppHandle, db: &Db, id: &str, reason: &str) {
    match mark_needs_login(db, id).await {
        Ok(true) => {
            if let Err(e) = super::super::models::invalidate(db, "claude", id).await {
                tracing::warn!(event = "claude_account_models_invalidate_failed", account = %id, error = %e);
            }
            emit_changed(app, AccountKind::Claude);
            account_balance::request_eval(app, BalanceEngine::Claude);
            tracing::info!(event = "claude_signed_out", account = %id, reason = %reason);
        }
        Ok(false) => {}
        Err(e) => tracing::warn!(event = "claude_account_mark_failed", account = %id, error = %e),
    }
}

#[cfg(test)]
#[path = "signed_out_tests.rs"]
mod tests;
