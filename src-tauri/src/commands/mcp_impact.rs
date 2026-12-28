//! What deleting or switching off an MCP server does to the projects and
//! sessions that use it, planned before it runs (`crate::impact`).
//!
//! - Delete moves the server to the Trash and, in the same transaction, drops
//!   its project links (`Unbind`) and the sessions' own switches for it (`Clear`,
//!   one row per project). A restore from the Trash does not bring them back, so
//!   the plan says so (`restore_note`). A purge from the Trash later finds
//!   nothing left to unbind (`trash_kinds::mcp_server::purge`).
//! - Switching it off app-wide rewrites nothing below it (`mcp_effective`: a
//!   level never rewrites the one below, so switching it back on brings each
//!   project's choice back): the same rows come as `Notice`s.
//!
//! Only a server that is not in the Trash is planned. A claude.ai connector is
//! switched by `set_mcp_connector_enabled`, not here.

use sqlx::SqliteConnection;
use tauri::{AppHandle, State};

use super::lists_sync::mcp_changed;
use super::run_mcp::SERVER_KEY;
use crate::db::Db;
use crate::impact::{ensure_applicable, notify_applied, ImpactAction, ImpactItem, ImpactKind, ImpactPlan, Origin};
use crate::mcp_discovery::state::CLAUDEAI_KIND;

pub const OP_DELETE: &str = "mcp_delete";
pub const OP_DISABLE: &str = "mcp_disable";

/// Name and transport of server `id` when it is not in the Trash.
async fn live_target(conn: &mut SqliteConnection, id: &str) -> Result<(String, String), String> {
    sqlx::query_as("SELECT name, transport FROM mcp_servers WHERE id = ? AND deleted_at IS NULL")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("MCP server not found: {id}"))
}

/// The projects that switched server `id` on: (id, name).
async fn linked_projects(conn: &mut SqliteConnection, id: &str) -> Result<Vec<(String, String)>, String> {
    sqlx::query_as(
        "SELECT p.id, p.name FROM project_mcp_servers pms JOIN projects p ON p.id = pms.project_id \
         WHERE pms.server_id = ? ORDER BY p.name, p.id",
    )
    .bind(id)
    .fetch_all(conn)
    .await
    .map_err(|e| e.to_string())
}

/// Sessions with their own switch for server `id`, counted per project: (project id, name, count).
async fn overrides_by_project(conn: &mut SqliteConnection, id: &str) -> Result<Vec<(String, Option<String>, i64)>, String> {
    sqlx::query_as(
        "SELECT r.project_id, p.name, COUNT(*) FROM run_mcp_overrides o JOIN runs r ON r.id = o.run_id \
         LEFT JOIN projects p ON p.id = r.project_id WHERE o.server_key = ? GROUP BY r.project_id ORDER BY p.name, r.project_id",
    )
    .bind(format!("{SERVER_KEY}{id}"))
    .fetch_all(conn)
    .await
    .map_err(|e| e.to_string())
}

/// The plan of `op` for server `id`: one row per linked project, one per project
/// whose sessions switched it themselves. `delete` unbinds and clears them; else
/// they are notices.
async fn plan_for(conn: &mut SqliteConnection, id: &str, op: &str) -> Result<ImpactPlan, String> {
    let delete = op == OP_DELETE;
    let (name, transport) = live_target(&mut *conn, id).await?;
    if !delete && transport == CLAUDEAI_KIND {
        return Err("a claude.ai connector is switched off with its own switch".to_string());
    }
    let mut plan = ImpactPlan::new(op, name).restore_note(delete);
    for (project_id, project) in linked_projects(&mut *conn, id).await? {
        let item = if delete {
            ImpactItem::new(ImpactKind::Project, &project_id, project, ImpactAction::Unbind).detail("mcp.impact.unbind")
        } else {
            let reason_key = "mcp.impact.offInProject".to_string();
            ImpactItem::new(ImpactKind::Project, &project_id, project, ImpactAction::Notice { reason_key })
        };
        plan.push(item.project(project_id));
    }
    for (project_id, project, count) in overrides_by_project(&mut *conn, id).await? {
        let label = project.unwrap_or_else(|| project_id.clone());
        let row = format!("{project_id}:overrides");
        let item = if delete {
            ImpactItem::new(ImpactKind::Run, row, label, ImpactAction::Clear).detail("mcp.impact.clearOverrides")
        } else {
            let reason_key = "mcp.impact.overridesIdle".to_string();
            ImpactItem::new(ImpactKind::Run, row, label, ImpactAction::Notice { reason_key })
        };
        plan.push(item.project(project_id).param("count", count.to_string()));
    }
    Ok(plan.finish())
}

/// Read only: what moving server `id` to the Trash changes.
pub async fn plan_delete(conn: &mut SqliteConnection, id: &str) -> Result<ImpactPlan, String> {
    plan_for(conn, id, OP_DELETE).await
}

/// Read only: who keeps a link to server `id` while it is off app-wide.
pub async fn plan_disable(conn: &mut SqliteConnection, id: &str) -> Result<ImpactPlan, String> {
    plan_for(conn, id, OP_DISABLE).await
}

/// In one transaction (IMMEDIATE: it reads first): the plan, the fingerprint
/// check, the unbinds, then the move to the Trash. Returns the applied plan and
/// whether the row moved.
async fn apply_delete(db: &Db, id: &str, expected: Option<&str>) -> Result<(ImpactPlan, bool), String> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let plan = plan_delete(&mut tx, id).await?;
    ensure_applicable(&plan, expected)?;
    // The FK cascade and the delete trigger never fire on a soft delete: unbind by hand.
    sqlx::query("DELETE FROM run_mcp_overrides WHERE server_key = ?")
        .bind(format!("{SERVER_KEY}{id}"))
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM project_mcp_servers WHERE server_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    let moved = crate::trash_kinds::mcp_server::trash(&mut *tx, id).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok((plan, moved))
}

/// In one transaction (IMMEDIATE: it reads first): the plan, the fingerprint
/// check, then `enabled = 0`.
/// Project links and session switches stay (see the module doc).
async fn apply_disable(db: &Db, id: &str, expected: Option<&str>) -> Result<ImpactPlan, String> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let plan = plan_disable(&mut tx, id).await?;
    ensure_applicable(&plan, expected)?;
    sqlx::query("UPDATE mcp_servers SET enabled = 0 WHERE id = ? AND deleted_at IS NULL AND transport <> ?")
        .bind(id)
        .bind(CLAUDEAI_KIND)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(plan)
}

/// `delete_mcp_server`'s work: to the Trash with its plan applied. The caller
/// emits the list / Trash events when the row moved.
pub(crate) async fn delete_server(app: &AppHandle, db: &Db, id: &str, expected: Option<&str>) -> Result<(ImpactPlan, bool), String> {
    let (plan, moved) = apply_delete(db, id, expected).await?;
    notify_applied(app, Origin::Desktop, &plan);
    Ok((plan, moved))
}

#[tauri::command]
pub async fn preview_delete_mcp_server(db: State<'_, Db>, id: String) -> Result<ImpactPlan, String> {
    let mut conn = db.inner().acquire().await.map_err(|e| e.to_string())?;
    plan_delete(&mut conn, &id).await
}

#[tauri::command]
pub async fn preview_disable_mcp_server(db: State<'_, Db>, id: String) -> Result<ImpactPlan, String> {
    let mut conn = db.inner().acquire().await.map_err(|e| e.to_string())?;
    plan_disable(&mut conn, &id).await
}

/// Switch server `id` off app-wide. Switching on keeps `update_mcp_server`,
/// which also marks a proposal reviewed.
#[tauri::command]
pub async fn disable_mcp_server(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    expected_fingerprint: Option<String>,
) -> Result<ImpactPlan, String> {
    let plan = apply_disable(db.inner(), &id, expected_fingerprint.as_deref()).await?;
    mcp_changed(&app);
    notify_applied(&app, Origin::Desktop, &plan);
    Ok(plan)
}

#[cfg(test)]
#[path = "mcp_impact_tests.rs"]
mod tests;
