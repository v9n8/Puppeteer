//! Response style in the Trash (`response_styles.deleted_at`). A style in the
//! Trash is not listed, not resolved for a run and not exported, so a run or
//! project that named it falls back to its defaults as for an unknown style.
//! Trashing one clears what pointed at it (`commands::response_style_impact`);
//! a restore does not bring that back. A purge deletes the row.

use std::path::Path;

use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::commands::lists_sync::{emit_changed, ListKind};
use crate::db::Db;

const TABLE: &str = "response_styles";

/// The trashed style's name when a live style of its scope has that name.
const TWIN_SQL: &str = "SELECT s.name FROM response_styles s JOIN response_styles o \
     ON o.id <> s.id AND o.deleted_at IS NULL \
     AND IFNULL(o.project_id, '') = IFNULL(s.project_id, '') AND o.name = s.name COLLATE NOCASE \
     WHERE s.id = ? LIMIT 1";

/// Response styles in the Trash, the last trashed first; a project's own
/// carries that project.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT s.id, s.name, s.project_id, p.name AS project_name, s.deleted_at, s.created_at \
         FROM response_styles s LEFT JOIN projects p ON p.id = s.project_id \
         WHERE s.deleted_at IS NOT NULL ORDER BY s.deleted_at DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| TrashItem {
            kind: TrashKind::ResponseStyle,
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

/// Moves a live one to the Trash with no preview (`apply_delete`); `false`
/// when there is none to move. "No style" is not a row and cannot be trashed.
/// Tests only: the delete command applies its previewed plan itself.
#[cfg(test)]
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    use crate::commands::response_style_impact::{apply_delete, NOT_FOUND};
    match apply_delete(db, id, None).await {
        Ok(_) => Ok(true),
        Err(e) if e == NOT_FOUND => Ok(false),
        Err(e) => Err(e),
    }
}

/// Refused while a live style of the same scope has its name.
pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    shared::restore_checked(db, TABLE, id, Some(TWIN_SQL)).await
}

/// Deletes one in the Trash for good; it has no files.
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    let r = sqlx::query("DELETE FROM response_styles WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    if r.rows_affected() == 0 {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    Ok(PurgeOutcome::default())
}

/// The style lists of every window reload on this event.
pub(crate) fn changed(app: &AppHandle) {
    emit_changed(app, ListKind::ResponseStyles);
}

#[cfg(test)]
#[path = "response_style_tests.rs"]
mod tests;
