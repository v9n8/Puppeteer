//! A project's link to an engine account, checked against the account table.
//! A link to an account that no longer exists (a row left by an older build, an
//! import or a hand edit) counts as no link: the project follows the default
//! account, the same as an unlinked project, instead of the global login.

use crate::db::Db;

/// What a project's account link points at.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProjectPin {
    Unset,
    Live(String),
    Missing(String),
}

/// Reads the project's link for `engine` ("codex", else Claude) with its account
/// row. A blank id is `Unset`. Reads only: no log, no side effect.
pub(crate) async fn project_pin(db: &Db, engine: &str, project_id: &str) -> Result<ProjectPin, String> {
    // A fixed pair, never built from input.
    let (table, column) = if engine == "codex" { ("codex_accounts", "codex_account_id") } else { ("claude_accounts", "claude_account_id") };
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT p.{column}, a.id FROM projects p LEFT JOIN {table} a ON a.id = p.{column} WHERE p.id = ?"
    ))
    .bind(project_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(match row {
        Some((Some(id), live)) if !id.trim().is_empty() => match live {
            Some(_) => ProjectPin::Live(id),
            None => ProjectPin::Missing(id),
        },
        _ => ProjectPin::Unset,
    })
}

/// The link a runtime resolver follows: a live account's id, else `None` so the
/// caller falls through to the default account. A missing account leaves a
/// trace (ids only) because the run silently uses another login than the one
/// the project names.
pub(crate) async fn live_project_pin(db: &Db, engine: &str, project_id: &str) -> Result<Option<String>, String> {
    Ok(match project_pin(db, engine, project_id).await? {
        ProjectPin::Live(id) => Some(id),
        ProjectPin::Missing(id) => {
            tracing::warn!(event = "account_project_pin_missing", engine, project_id, account_id = %id);
            None
        }
        ProjectPin::Unset => None,
    })
}

#[cfg(test)]
#[path = "account_pin_tests.rs"]
mod tests;
