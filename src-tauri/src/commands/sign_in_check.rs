//! Is the login a run will use still signed in? The run composer asks once per
//! engine and login source before the first run and keeps the answer until the
//! app closes, so a new machine whose CLI never signed in says so before the
//! user writes and sends a long prompt. Only the CLIs' own status commands run
//! (`claude auth status`, `codex login status`): no model call, no quota.
//! Reads only: validating an account is what writes its row.

use crate::commands::{claude_accounts, codex_accounts};
use crate::db::Db;
use tauri::State;

/// `Ok(false)` only when the CLI answered "signed out"; a check that could not
/// run or answer is an `Err`. `dir` is the account's Claude config dir or Codex
/// home, `None` for the CLI's global login.
pub(crate) async fn cli_signed_in(db: &Db, engine: &str, dir: Option<&str>) -> Result<bool, String> {
    if engine == "codex" {
        let (success, text) = codex_accounts::login_status_output(db, dir).await?;
        return codex_answer(success, &text);
    }
    match claude_accounts::auth_status(db, dir).await? {
        (false, _, _) => Ok(false),
        (true, true, _) => Ok(true),
        (true, false, _) => Err("Claude auth status failed".into()),
    }
}

/// Codex's answer: "Logged in using …" on exit 0 is signed in, "Not logged in"
/// is signed out. Any other output (a config error, a crash) says neither.
fn codex_answer(success: bool, text: &str) -> Result<bool, String> {
    if codex_accounts::parse_login_status(success, text).0 {
        return Ok(true);
    }
    if text.lines().any(|line| line.trim().starts_with("Not logged in")) {
        return Ok(false);
    }
    Err("Codex login status gave no answer".into())
}

/// `Some(false)` signed out, `Some(true)` signed in, `None` could not check
/// (no CLI, a timeout, no answer, an account with no row or login dir): the
/// UI then shows nothing, and a failed send still explains itself. A saved
/// account the app already knows as signed out answers without a CLI.
pub(crate) async fn check(db: &Db, engine: &str, account_id: Option<&str>) -> Result<Option<bool>, String> {
    // A fixed query per engine, never built from input.
    let (query, needs_login) = match engine {
        "claude" => ("SELECT status, config_dir FROM claude_accounts WHERE id = ?", claude_accounts::STATUS_NEEDS_LOGIN),
        "codex" => ("SELECT status, home_dir FROM codex_accounts WHERE id = ?", codex_accounts::STATUS_NEEDS_LOGIN),
        _ => return Err("Unknown engine".into()),
    };
    let dir = match account_id.map(str::trim).filter(|id| !id.is_empty()) {
        None => None,
        Some(id) => {
            let row: Option<(String, String)> =
                sqlx::query_as(query).bind(id).fetch_optional(db).await.map_err(|e| e.to_string())?;
            let Some((status, dir)) = row else {
                tracing::debug!(event = "sign_in_check_skipped", engine, reason = "no_account");
                return Ok(None);
            };
            if status == needs_login {
                return Ok(Some(false));
            }
            if dir.trim().is_empty() {
                tracing::debug!(event = "sign_in_check_skipped", engine, reason = "no_login_dir");
                return Ok(None);
            }
            Some(dir)
        }
    };
    match cli_signed_in(db, engine, dir.as_deref()).await {
        Ok(signed_in) => Ok(Some(signed_in)),
        Err(error) => {
            tracing::debug!(event = "sign_in_check_failed", engine, %error);
            Ok(None)
        }
    }
}

/// Whether the login a run of `engine` ("claude" or "codex") would use is signed
/// in. `account_id` is the run's effective account, `None` for the global login.
/// Desktop only: not on the Remote allow list.
#[tauri::command]
pub async fn check_engine_sign_in(
    db: State<'_, Db>,
    engine: String,
    account_id: Option<String>,
) -> Result<Option<bool>, String> {
    check(db.inner(), &engine, account_id.as_deref()).await
}

#[cfg(test)]
#[path = "sign_in_check_tests.rs"]
mod tests;
