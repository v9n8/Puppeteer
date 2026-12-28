//! Note in the Trash (`notes.deleted_at`). Its session links (`note_runs`)
//! stay while it is in the Trash, so a restore brings them back; a purge
//! deletes them with the note.

use std::path::Path;

use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::db::Db;
use crate::item_links::{self, ItemKind};

const TABLE: &str = "notes";

/// Notes in the Trash, the last trashed first, named like the Notes list does
/// (the title, else the first line of the content).
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT n.id, n.title, n.content, n.project_id, p.name AS project_name, n.deleted_at, n.created_at \
         FROM notes n LEFT JOIN projects p ON p.id = n.project_id \
         WHERE n.deleted_at IS NOT NULL ORDER BY n.deleted_at DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| TrashItem {
            kind: TrashKind::Note,
            id: row.get("id"),
            name: crate::commands::note_reminders::display_title(
                &row.get::<String, _>("title"),
                &row.get::<String, _>("content"),
            )
            .unwrap_or_default(),
            project_id: row.get("project_id"),
            project_name: row.get("project_name"),
            deleted_at: row.get("deleted_at"),
            created_at: row.get("created_at"),
            detail: None,
        })
        .collect())
}

/// Moves a live one to the Trash; `false` when there is none to move.
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    shared::stamp(db, TABLE, id).await
}

/// Moves every live note of `ids` to the Trash in one transaction, so a
/// folder delete is all or nothing like the hard delete it replaces. Returns
/// how many were moved (gone or trashed ones are skipped).
pub(crate) async fn trash_many(db: &Db, ids: &[String]) -> Result<u64, String> {
    let now = shared::now();
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let mut moved = 0;
    for id in ids {
        let r = sqlx::query("UPDATE notes SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL")
            .bind(&now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        moved += r.rows_affected();
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(moved)
}

/// Notes have no unique name, so nothing blocks a restore.
pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    shared::restore_checked(db, TABLE, id, None).await
}

/// Deletes one in the Trash for good, with its session links. A note has no
/// files.
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    if !shared::in_trash(db, TABLE, id).await? {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    crate::commands::notes::purge_trashed_note(db, id).await?;
    Ok(PurgeOutcome::default())
}

/// Emits the event its screen refetches on: the Notes list, the merged "All"
/// list and the reminder scheduler all reload on `item:changed`.
pub(crate) fn changed(app: &AppHandle) {
    item_links::emit_changed(app, Some(ItemKind::Note));
}

#[cfg(test)]
#[path = "note_tests.rs"]
mod tests;
