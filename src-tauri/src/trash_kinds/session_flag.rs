//! Session flag in the Trash (`session_flags.deleted_at`). Sessions keep a
//! trashed flag (`runs.flag_id`) and projects keep their hidden mark for it,
//! so a restore brings both back; meanwhile every list, menu, filter, backup
//! and the agent's `session_flag_set` leave it out. A purge deletes the row,
//! and the trigger of migration 0023 then clears it from its sessions and
//! drops the hidden marks.

use std::path::Path;

use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::db::Db;

const TABLE: &str = "session_flags";

/// The trashed flag's name when a live flag of its scope has that name, or a
/// live flag is the same default (`builtin_key` is unique among live flags).
const TWIN_SQL: &str = "SELECT f.name FROM session_flags f JOIN session_flags o \
     ON o.id <> f.id AND o.deleted_at IS NULL \
     AND ((IFNULL(o.project_id, '') = IFNULL(f.project_id, '') AND o.name = f.name COLLATE NOCASE) \
          OR o.builtin_key = f.builtin_key) \
     WHERE f.id = ? LIMIT 1";

/// Session flags in the Trash, the last trashed first; a project's own
/// carries that project.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT f.id, f.name, f.project_id, p.name AS project_name, f.deleted_at, f.created_at \
         FROM session_flags f LEFT JOIN projects p ON p.id = f.project_id \
         WHERE f.deleted_at IS NOT NULL ORDER BY f.deleted_at DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| TrashItem {
            kind: TrashKind::SessionFlag,
            id: row.get("id"),
            name: row.get("name"),
            project_id: row.get("project_id"),
            project_name: row.get("project_name"),
            deleted_at: row.get("deleted_at"),
            created_at: row.get("created_at"),
            detail: None,
        })
        .collect())
}

/// Moves a live one to the Trash; `false` when there is none to move. Its
/// sessions and hidden marks stay.
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    shared::stamp(db, TABLE, id).await
}

/// Refused while a live flag of the same scope has its name, or is the same default.
pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    shared::restore_checked(db, TABLE, id, Some(TWIN_SQL)).await
}

/// Deletes one in the Trash for good; the trigger clears it from its sessions
/// and drops its hidden marks. It has no files.
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    let r = sqlx::query("DELETE FROM session_flags WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    if r.rows_affected() == 0 {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    Ok(PurgeOutcome::default())
}

/// Every window reloads every flag scope it holds (a project's own flag too).
pub(crate) fn changed(app: &AppHandle) {
    crate::commands::session_flags::emit_changed(app, None);
}

#[cfg(test)]
#[path = "session_flag_tests.rs"]
mod tests;
