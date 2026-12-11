//! The run's managed account as the phone Controller sees and switches it
//! (Claude or Codex). Only non-secret fields leave the Host: a Codex account's
//! `home_dir` / `auth_method` never do.

use sqlx::Row;

use super::protocol::ClaudeAccountChoice;
use crate::db::Db;
use crate::runs::account_switch::{Engine, SwitchOutcome};
use crate::runs::RunRegistry;

/// Codex accounts offered in the run-settings menu, in the desktop list's order
/// (default first, then by label).
pub async fn codex_choices(db: &Db) -> Vec<ClaudeAccountChoice> {
    let rows = sqlx::query(
        "SELECT id, label, is_default, email FROM codex_accounts
         ORDER BY is_default DESC, label COLLATE NOCASE ASC",
    )
    .fetch_all(db)
    .await
    .unwrap_or_default();
    rows.iter()
        .map(|r| ClaudeAccountChoice {
            id: r.get("id"),
            label: r.get("label"),
            is_default: r.get::<i64, _>("is_default") != 0,
            email: r.get("email"),
        })
        .collect()
}

/// The run's account for `run_meta`. A new run follows project/app defaults
/// until a login is picked. An empty string identifies the CLI login.
pub async fn codex_id(db: &Db, run_id: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT CASE WHEN r.codex_use_cli_login THEN ''
                     WHEN r.codex_account_id IS NOT NULL THEN r.codex_account_id
                     WHEN r.status = 'fetched' THEN COALESCE(p.codex_account_id,
                         (SELECT id FROM codex_accounts WHERE is_default = 1 ORDER BY created_at LIMIT 1), '')
                     ELSE '' END
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}

/// Why a `set_run_meta` account change was refused: the audit reason and the
/// text of the notice shown on the phone.
#[derive(Debug, PartialEq, Eq)]
pub struct AccountReject {
    pub reason: &'static str,
    pub message: String,
}

/// Apply the `claude_account_id` / `codex_account_id` of a `set_run_meta`, each
/// through the desktop's own switch (mirror, stop an idle sidecar, or after the
/// turn). `None` = the command carried no account.
pub async fn apply(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    claude: Option<&str>,
    codex: Option<&str>,
) -> Result<Option<SwitchOutcome>, AccountReject> {
    // A run has one engine, so one side would fail after the other was written.
    if claude.is_some() && codex.is_some() {
        return Err(AccountReject { reason: "account_rejected", message: "One account per command".to_string() });
    }
    let mut outcome = None;
    for (engine, id) in [(Engine::Claude, claude), (Engine::Codex, codex)] {
        let Some(id) = id.map(str::trim) else { continue };
        outcome = Some(apply_one(db, registry, run_id, engine, id).await?);
    }
    Ok(outcome)
}

async fn apply_one(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    engine: Engine,
    id: &str,
) -> Result<SwitchOutcome, AccountReject> {
    let (reason, check, wrong) = match engine {
        Engine::Claude => (
            "claude_account_rejected",
            "SELECT 1 FROM claude_accounts WHERE id = ?",
            "Not a Claude account",
        ),
        Engine::Codex => (
            "codex_account_rejected",
            "SELECT 1 FROM codex_accounts WHERE id = ?",
            "Not a Codex account",
        ),
    };
    let reject = |message: String| AccountReject { reason, message };
    // An id of the other engine would otherwise fail later as "no longer
    // exists", which reads like a deleted account. `""` = global / shared login.
    if !id.is_empty() {
        let found = sqlx::query(check)
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| reject(e.to_string()))?;
        if found.is_none() {
            return Err(reject(wrong.to_string()));
        }
    }
    let next = (!id.is_empty()).then(|| id.to_string());
    let run_id = run_id.to_string();
    match engine {
        Engine::Claude => crate::commands::runs::set_run_claude_account_inner(db, registry, run_id, next).await,
        Engine::Codex => {
            crate::commands::run_codex_account::set_run_codex_account_inner(db, registry, run_id, next).await
        }
    }
    .map_err(reject)
}

#[cfg(test)]
#[path = "run_account_tests.rs"]
mod tests;
