//! Deleting a GitHub / GitLab / AWS / Azure account, or moving a VPS server to
//! the Trash: the impact plan of what it changes in the projects, and the one
//! transaction that applies exactly that plan (`crate::impact`).
//!
//! - Git: a project whose default was the account gets the one enabled account
//!   left as its default, else none (the run then asks, see `git_pick`).
//! - AWS / Azure: the project default is cleared, never moved to another
//!   account, which may be another AWS account or Azure subscription.
//! - A live run in a linked project (or pinned to the account / server) blocks
//!   the delete.
//!
//! Secrets, folders and events are the delete commands' job, after the commit.

use tauri::State;

use crate::db::Db;
use crate::impact::{self, ImpactPlan};
use crate::runs::RunRegistry;

mod plan;
#[cfg(test)]
mod tests;

pub(crate) use plan::plan_delete;

/// Refusals while a run uses the target (`code: message`, matched by the UI).
const GIT_ACCOUNT_IN_USE: &str =
    "git_account_in_use: A running session uses this account. Stop it, then delete the account.";
const CLOUD_ACCOUNT_IN_USE: &str =
    "cloud_account_in_use: A running session uses this account. Stop it, then delete the account.";
const SERVER_IN_USE: &str =
    "server_in_use: A running session uses this server. Stop it, then delete the server.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Github,
    Gitlab,
    Aws,
    Azure,
    Vps,
}

impl Target {
    fn op(self) -> &'static str {
        match self {
            Target::Github => "delete_github_account",
            Target::Gitlab => "delete_gitlab_account",
            Target::Aws => "delete_aws_account",
            Target::Azure => "delete_azure_account",
            Target::Vps => "delete_vps_server",
        }
    }

    fn provider(self) -> &'static str {
        match self {
            Target::Github => "GitHub",
            Target::Gitlab => "GitLab",
            Target::Aws => "AWS",
            Target::Azure => "Azure",
            Target::Vps => "VPS",
        }
    }

    /// (target table, project link table, link column, project default column).
    fn tables(self) -> (&'static str, &'static str, &'static str, Option<&'static str>) {
        match self {
            Target::Github => ("github_accounts", "project_github_accounts", "account_id", Some("github_account_id")),
            Target::Gitlab => ("gitlab_accounts", "project_gitlab_accounts", "account_id", Some("gitlab_account_id")),
            Target::Aws => ("aws_accounts", "project_aws_accounts", "account_id", Some("aws_account_id")),
            Target::Azure => ("azure_accounts", "project_azure_accounts", "account_id", Some("azure_account_id")),
            Target::Vps => ("servers", "project_servers", "server_id", None),
        }
    }

    fn is_git(self) -> bool {
        matches!(self, Target::Github | Target::Gitlab)
    }

    fn refusal(self) -> &'static str {
        match self {
            Target::Github | Target::Gitlab => GIT_ACCOUNT_IN_USE,
            Target::Aws | Target::Azure => CLOUD_ACCOUNT_IN_USE,
            Target::Vps => SERVER_IN_USE,
        }
    }
}

/// A plan plus what applying it needs beyond the items.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Planned {
    pub plan: ImpactPlan,
    /// Git: (project, account) defaults set after the delete (one account left).
    pub(crate) new_defaults: Vec<(String, String)>,
    /// Ids of every project that loses its link or default.
    pub projects: Vec<String>,
    /// Projects whose default was the target.
    pub(crate) default_projects: Vec<String>,
    /// The target exists (a VPS server: and is not in the Trash already).
    pub found: bool,
}

/// Ids of the runs with a live process or a launch under way. A launching run
/// holds its claim long before its registry insert (worktree, Setup, spawn) and
/// is about to use the account / server, so it blocks the delete like a live one.
pub(crate) async fn live_run_ids(registry: &RunRegistry) -> Vec<String> {
    let reg = registry.lock().await;
    let mut ids: Vec<String> = reg.keys().cloned().collect();
    // A start still holds its claim while it inserts: skip ids already listed.
    ids.extend(crate::runs::claim::claimed_in(&reg).into_iter().filter(|id| !reg.contains_key(id)));
    ids
}

async fn exec(conn: &mut sqlx::SqliteConnection, sql: &str, binds: &[&str]) -> Result<(), String> {
    let mut query = sqlx::query(sql);
    for b in binds {
        query = query.bind(*b);
    }
    query.execute(conn).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Plans the delete again inside one transaction (IMMEDIATE: it reads first),
/// refuses a changed or blocked plan, then applies it: every write succeeds or
/// none does. A VPS server is only guarded here and moved to the Trash in the
/// same transaction (its links stay for a restore).
pub(crate) async fn apply_delete(
    db: &Db,
    t: Target,
    id: &str,
    live: &[String],
    expected: Option<&str>,
) -> Result<Planned, String> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let planned = plan_delete(&mut tx, t, id, live).await?;
    impact::check_fingerprint(&planned.plan, expected)?;
    if planned.plan.blocked {
        return Err(t.refusal().to_string());
    }
    let (table, link, link_col, default_col) = t.tables();
    if let Some(col) = default_col {
        exec(&mut tx, &format!("UPDATE projects SET {col} = NULL WHERE {col} = ?"), &[id]).await?;
        if t == Target::Github {
            exec(
                &mut tx,
                "UPDATE projects SET github_reviewer_account_id = NULL WHERE github_reviewer_account_id = ?",
                &[id],
            )
            .await?;
        }
        exec(&mut tx, &format!("DELETE FROM {link} WHERE {link_col} = ?"), &[id]).await?;
        exec(&mut tx, &format!("DELETE FROM {table} WHERE id = ?"), &[id]).await?;
        // Only the projects the plan showed, and only if still unset.
        for (project, account) in &planned.new_defaults {
            let sql = format!("UPDATE projects SET {col} = ? WHERE id = ? AND {col} IS NULL");
            exec(&mut tx, &sql, &[account, project]).await?;
        }
        if !t.is_git() {
            for project in &planned.default_projects {
                tracing::info!(event = "cloud_default_cleared", provider = t.provider(), account_id = %id, project_id = %project);
            }
        }
    }
    // Before the commit: a run cannot start on the server between the check and the stamp.
    let found = if t == Target::Vps && planned.found {
        crate::trash_kinds::vps_server::trash(&mut *tx, id).await?
    } else {
        planned.found
    };
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Planned { found, ..planned })
}

async fn preview(db: &Db, registry: &RunRegistry, t: Target, id: &str) -> Result<ImpactPlan, String> {
    let live = live_run_ids(registry).await;
    let mut conn = db.acquire().await.map_err(|e| e.to_string())?;
    Ok(plan_delete(&mut conn, t, id, &live).await?.plan)
}

#[tauri::command]
pub async fn preview_delete_github_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview(db.inner(), registry.inner(), Target::Github, &id).await
}

#[tauri::command]
pub async fn preview_delete_gitlab_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview(db.inner(), registry.inner(), Target::Gitlab, &id).await
}

#[tauri::command]
pub async fn preview_delete_aws_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview(db.inner(), registry.inner(), Target::Aws, &id).await
}

#[tauri::command]
pub async fn preview_delete_azure_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview(db.inner(), registry.inner(), Target::Azure, &id).await
}

#[tauri::command]
pub async fn preview_delete_vps_server(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
) -> Result<ImpactPlan, String> {
    preview(db.inner(), registry.inner(), Target::Vps, &id).await
}
