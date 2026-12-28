//! What deleting a response style (a move to the Trash) does to the records
//! that use it (CG-06), on the shared impact contract (`crate::impact`): the
//! `default_style` setting and project defaults are cleared, and sessions that
//! ran with it get a "deleted" marker in `runs.style`. A restore from the Trash
//! puts none of them back; a purge has nothing left to clear.
//!
//! Why a marker and not NULL: NULL means "no style was in effect", so the next
//! resume would see no change and add no seed, while Claude replays the first
//! turn's appended prompt (still holding the deleted style) and Codex keeps
//! its developer instructions until the next compact. The marker makes the
//! resume fall back to the defaults and tell the model why
//! (`response_styles::style_change_seed`); that resume overwrites it.

use sqlx::{Row, SqliteConnection};
use tauri::State;

use super::response_styles::{DEFAULT_STYLE_KEY, DEFAULT_STYLE_SETTING};
use crate::db::Db;
use crate::impact::{self, ImpactAction, ImpactItem, ImpactKind, ImpactPlan};
use crate::trash_kinds::shared;

pub const OP: &str = "delete_response_style";

/// No live style with that id (missing, or already in the Trash).
pub(crate) const NOT_FOUND: &str = "Response style not found";

/// `runs.style` of a session whose style was deleted: the prefix, then the
/// style's name. Never a style id (uuids or sample keys).
pub const DELETED_STYLE_PREFIX: &str = "deleted:";

/// The deleted style's name when `key` is a [`DELETED_STYLE_PREFIX`] marker.
pub(crate) fn deleted_style_name(key: &str) -> Option<&str> {
    key.strip_prefix(DELETED_STYLE_PREFIX)
}

/// Reads only: what [`apply_delete`] will change.
pub async fn plan_delete(conn: &mut SqliteConnection, id: &str) -> Result<ImpactPlan, String> {
    let name: String = sqlx::query_scalar("SELECT name FROM response_styles WHERE id = ? AND deleted_at IS NULL")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| NOT_FOUND.to_string())?;
    let mut plan = ImpactPlan::new(OP, name).restore_note(true);
    let global: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE key = ? AND value = ?")
        .bind(DEFAULT_STYLE_SETTING)
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    if global > 0 {
        plan.push(
            ImpactItem::new(ImpactKind::Setting, DEFAULT_STYLE_SETTING, DEFAULT_STYLE_SETTING, ImpactAction::Clear)
                .detail("impact.detail.style_default_setting_cleared"),
        );
    }
    let projects = sqlx::query("SELECT id, name FROM projects WHERE default_style = ? ORDER BY name COLLATE NOCASE, id")
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    for row in projects {
        let pid: String = row.get("id");
        plan.push(
            ImpactItem::new(ImpactKind::Project, &pid, row.get::<String, _>("name"), ImpactAction::Clear)
                .project(&pid)
                .detail("impact.detail.style_project_default_cleared"),
        );
    }
    // Trashed sessions count too: the UPDATE touches them, and they resume after a restore.
    let runs = sqlx::query(
        "SELECT r.project_id AS pid, p.name AS name, COUNT(*) AS n FROM runs r \
         LEFT JOIN projects p ON p.id = r.project_id WHERE r.style = ? \
         GROUP BY r.project_id ORDER BY p.name COLLATE NOCASE, r.project_id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    for row in runs {
        let pid: String = row.get("pid");
        let label = row.get::<Option<String>, _>("name").unwrap_or_else(|| pid.clone());
        plan.push(
            ImpactItem::new(ImpactKind::Run, format!("runs:{pid}"), label, ImpactAction::Clear)
                .project(&pid)
                .detail("impact.detail.style_runs_cleared")
                .param("count", row.get::<i64, _>("n").to_string()),
        );
    }
    Ok(plan.finish())
}

/// Move style `id` to the Trash and clear what pointed at it, in one
/// transaction (IMMEDIATE: it reads first). A plan that changed since the
/// preview (`expected`) writes nothing.
pub async fn apply_delete(db: &Db, id: &str, expected: Option<&str>) -> Result<ImpactPlan, String> {
    if id == DEFAULT_STYLE_KEY {
        return Err("\"No style\" cannot be deleted".into());
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let plan = plan_delete(&mut tx, id).await?;
    impact::ensure_applicable(&plan, expected)?;
    sqlx::query("UPDATE runs SET style = ? WHERE style = ?")
        .bind(format!("{DELETED_STYLE_PREFIX}{}", plan.target_label))
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("UPDATE settings SET value = '' WHERE key = ? AND value = ?")
        .bind(DEFAULT_STYLE_SETTING)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    // NULL, not "No style": the project follows the global default again.
    sqlx::query("UPDATE projects SET default_style = NULL WHERE default_style = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("UPDATE response_styles SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL")
        .bind(shared::now())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(plan)
}

#[tauri::command]
pub async fn preview_delete_response_style(db: State<'_, Db>, id: String) -> Result<ImpactPlan, String> {
    let mut conn = db.acquire().await.map_err(|e| e.to_string())?;
    plan_delete(&mut conn, &id).await
}

#[cfg(test)]
#[path = "response_style_impact_tests.rs"]
mod tests;
