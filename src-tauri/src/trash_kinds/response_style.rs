//! Response style in the Trash (`response_styles.deleted_at`). A style in the
//! Trash is not listed, not resolved for a run and not exported, so a run or
//! project that named it falls back to its defaults as for an unknown style.
//! Trashing one that was a default sets that default back to "No style"; a
//! restore does not bring the default back. A purge deletes the row.

use std::path::Path;

use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::commands::lists_sync::{emit_changed, ListKind};
use crate::commands::response_styles::{DEFAULT_STYLE_KEY, DEFAULT_STYLE_SETTING};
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

/// Moves a live one to the Trash and, in the same transaction, sets a default
/// that pointed at it back to "No style": the `default_style` setting is
/// emptied and a project's default becomes `default`. `false` when there is
/// none to move. "No style" is not a row and cannot be trashed.
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    if id == DEFAULT_STYLE_KEY {
        return Err("\"No style\" cannot be deleted".into());
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let moved = sqlx::query(
        "UPDATE response_styles SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(shared::now())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected()
        > 0;
    if !moved {
        return Ok(false);
    }
    sqlx::query("UPDATE settings SET value = '' WHERE key = ? AND value = ?")
        .bind(DEFAULT_STYLE_SETTING)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("UPDATE projects SET default_style = ? WHERE default_style = ?")
        .bind(DEFAULT_STYLE_KEY)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(true)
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
