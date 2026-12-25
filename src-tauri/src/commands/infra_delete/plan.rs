//! Read-only planners: which projects and live runs a delete touches.

use std::collections::BTreeMap;

use sqlx::{Row, SqliteConnection};

use super::{Planned, Target};
use crate::impact::{ImpactAction, ImpactItem, ImpactKind, ImpactPlan};

/// What deleting `id` of `t` changes. An unknown id (or a VPS server already
/// in the Trash) gives an empty plan labelled with the id.
pub(crate) async fn plan_delete(
    conn: &mut SqliteConnection,
    t: Target,
    id: &str,
    live: &[String],
) -> Result<Planned, String> {
    let (table, link, _, default_col) = t.tables();
    let live_only = if t == Target::Vps { " AND deleted_at IS NULL" } else { "" };
    let label: Option<String> = sqlx::query_scalar(&format!("SELECT label FROM {table} WHERE id = ?{live_only}"))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    let Some(label) = label else {
        return Ok(Planned {
            plan: ImpactPlan::new(t.op(), id).finish(),
            new_defaults: Vec::new(),
            projects: Vec::new(),
            default_projects: Vec::new(),
            found: false,
        });
    };
    let mut planned = Planned {
        plan: ImpactPlan::new(t.op(), label.clone()),
        new_defaults: Vec::new(),
        projects: Vec::new(),
        default_projects: Vec::new(),
        found: true,
    };
    match default_col {
        Some(col) => account_items(conn, t, id, &label, (table, link, col), &mut planned).await?,
        None => server_items(conn, id, &mut planned).await?,
    }
    if t == Target::Github {
        reviewer_items(conn, id, &mut planned).await?;
    }
    run_items(conn, t, id, live, &mut planned).await?;
    planned.plan = planned.plan.finish();
    Ok(planned)
}

fn project_item(t: Target, id: &str, name: &str, action: ImpactAction, detail: &str) -> ImpactItem {
    ImpactItem::new(ImpactKind::Project, id, name, action)
        .project(id)
        .detail(format!("infraImpact.detail.{detail}"))
        .param("provider", t.provider())
}

/// Projects that enable the account or use it as their default.
async fn account_items(
    conn: &mut SqliteConnection,
    t: Target,
    id: &str,
    label: &str,
    (table, link, col): (&str, &str, &str),
    planned: &mut Planned,
) -> Result<(), String> {
    let rows = sqlx::query(&format!(
        "SELECT p.id, p.name, p.{col} = ?1 AS is_default, p.{col} IS NULL AS no_default FROM projects p \
         WHERE p.{col} = ?1 OR p.id IN (SELECT project_id FROM {link} WHERE account_id = ?1) \
         ORDER BY p.name COLLATE NOCASE, p.id"
    ))
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    for row in rows {
        let project: String = row.get("id");
        let name: String = row.get("name");
        let is_default = row.get::<Option<i64>, _>("is_default") == Some(1);
        let no_default = row.get::<i64, _>("no_default") == 1;
        planned.projects.push(project.clone());
        // The enabled accounts the project keeps: with no default, a run uses
        // the only one left (`git_pick`), so the row must name it.
        let left: Vec<(String, String)> = sqlx::query_as(&format!(
            "SELECT a.id, a.label FROM {link} l JOIN {table} a ON a.id = l.account_id \
             WHERE l.project_id = ? AND l.account_id <> ? ORDER BY a.label COLLATE NOCASE, a.id"
        ))
        .bind(&project)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
        let only_left = match left.as_slice() {
            [(_, only)] => Some(only.clone()),
            _ => None,
        };
        if !is_default {
            let item = match only_left.filter(|_| no_default) {
                Some(to) => project_item(t, &project, &name, ImpactAction::Unbind, "unbindOneLeft").param("to", to),
                None => {
                    let detail = if t.is_git() { "gitUnbind" } else { "cloudUnbind" };
                    project_item(t, &project, &name, ImpactAction::Unbind, detail)
                }
            };
            planned.plan.push(item);
            continue;
        }
        planned.default_projects.push(project.clone());
        if !t.is_git() {
            let item = match only_left {
                Some(to) => project_item(t, &project, &name, ImpactAction::Unbind, "cloudDefaultUnbindOneLeft")
                    .param("to", to),
                None => project_item(t, &project, &name, ImpactAction::Unbind, "cloudDefaultUnbind"),
            };
            planned.plan.push(item);
            continue;
        }
        // Git: a new default only when exactly one other account stays enabled.
        let item = match left.as_slice() {
            [(other_id, other_label)] => {
                planned.new_defaults.push((project.clone(), other_id.clone()));
                let action = ImpactAction::Move { from: label.to_string(), to: other_label.clone() };
                project_item(t, &project, &name, action, "gitDefaultMove")
            }
            [] => project_item(t, &project, &name, ImpactAction::Clear, "gitDefaultClearNone"),
            _ => project_item(t, &project, &name, ImpactAction::Clear, "gitDefaultClear"),
        };
        planned.plan.push(item);
    }
    Ok(())
}

/// GitHub only: projects whose PR reviewer is the account.
async fn reviewer_items(conn: &mut SqliteConnection, id: &str, planned: &mut Planned) -> Result<(), String> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, name FROM projects WHERE github_reviewer_account_id = ? ORDER BY name COLLATE NOCASE, id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    for (project, name) in rows {
        if !planned.projects.contains(&project) {
            planned.projects.push(project.clone());
        }
        let item = project_item(Target::Github, &project, &name, ImpactAction::Clear, "gitReviewerClear")
            .param("field", "reviewer");
        planned.plan.push(item);
    }
    Ok(())
}

/// Projects linked to the server, one item each with its roles.
async fn server_items(conn: &mut SqliteConnection, id: &str, planned: &mut Planned) -> Result<(), String> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT p.id, p.name, ps.role FROM project_servers ps JOIN projects p ON p.id = ps.project_id \
         WHERE ps.server_id = ? ORDER BY p.name COLLATE NOCASE, p.id, ps.role",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    let mut by_project: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (project, name, role) in rows {
        by_project.entry((name, project)).or_default().push(role);
    }
    for ((name, project), mut roles) in by_project {
        roles.sort();
        planned.projects.push(project.clone());
        // The links stay while the server is in the Trash (a restore brings
        // them back), but no run can use the server meanwhile.
        let item = project_item(Target::Vps, &project, &name, ImpactAction::Unbind, "serverTrash")
            .param("roles", roles.join(", "));
        planned.plan.push(item);
    }
    Ok(())
}

/// Live runs in an affected project, or pinned to the target: each blocks.
async fn run_items(
    conn: &mut SqliteConnection,
    t: Target,
    id: &str,
    live: &[String],
    planned: &mut Planned,
) -> Result<(), String> {
    if live.is_empty() {
        return Ok(());
    }
    let pinned = match t {
        Target::Github => {
            "r.github_account_id = ?3 OR r.conductor_run_id IN (SELECT c.id FROM runs c WHERE c.github_account_id = ?3)"
        }
        Target::Vps => "r.server_id = ?3",
        _ => "",
    };
    let pinned = if pinned.is_empty() { String::new() } else { format!(" OR {pinned}") };
    let live_json = serde_json::to_string(live).map_err(|e| e.to_string())?;
    let projects_json = serde_json::to_string(&planned.projects).map_err(|e| e.to_string())?;
    let sql = format!(
        "SELECT r.id, r.title, r.project_id FROM runs r \
         WHERE r.id IN (SELECT value FROM json_each(?1)) \
           AND (r.project_id IN (SELECT value FROM json_each(?2)){pinned}) \
         ORDER BY r.id"
    );
    let mut query = sqlx::query_as(&sql).bind(live_json).bind(projects_json);
    if !pinned.is_empty() {
        query = query.bind(id);
    }
    let rows: Vec<(String, Option<String>, String)> =
        query.fetch_all(&mut *conn).await.map_err(|e| e.to_string())?;
    let reason = if t == Target::Vps { "runUsesServer" } else { "runUsesAccount" };
    for (run, title, project) in rows {
        let label = title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| run.clone());
        let action = ImpactAction::Refuse { reason_key: format!("infraImpact.reason.{reason}") };
        planned.plan.push(ImpactItem::new(ImpactKind::Run, run, label, action).project(project));
    }
    Ok(())
}
