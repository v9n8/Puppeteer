//! Notes in a settings backup: the entry, its export query and its import. Kept out of
//! `settings_backup.rs` (over the file-size cap); declared there as a child module so the
//! private `Upsert`, `id_by` and `resolve_project` stay reachable.
//!
//! An entry carries the note's work fields (deadline, priority, status) at its top level;
//! a backup from before them reads as "no fields". The reminder mark `reminded_for` is local
//! and never exported. An import does not clear it either: a mark only counts while it equals
//! the note's current deadline, so a deadline changed by the import is reminded again.

use super::{id_by, resolve_project, ProjectRef, Upsert};
use crate::db::Db;
use crate::note_work::NoteWork;
use serde::{Deserialize, Serialize};
use sqlx::Row;

#[cfg(test)]
#[path = "settings_backup_notes_tests.rs"]
mod tests;

#[derive(Serialize, Deserialize)]
pub(super) struct NoteEntry {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) content: String,
    pub(super) position: i64,
    pub(super) created_at: String,
    pub(super) updated_at: String,
    #[serde(default)]
    pub(super) project: Option<ProjectRef>,
    #[serde(flatten)]
    pub(super) work: NoteWork,
}

/// Every note, in list order, with the project it belongs to (by name and path).
pub(super) async fn collect(db: &Db) -> Result<Vec<NoteEntry>, String> {
    let project_of = |row: &sqlx::sqlite::SqliteRow| -> Option<ProjectRef> {
        let name: Option<String> = row.get("project_name");
        let path: Option<String> = row.get("project_path");
        Some(ProjectRef {
            name: name?,
            path: path?,
        })
    };
    let rows = sqlx::query(
        "SELECT n.id, n.title, n.content, n.position, n.created_at, n.updated_at, \
                n.due_date, n.due_time, n.priority, n.status, \
                p.name AS project_name, p.path AS project_path \
         FROM notes n LEFT JOIN projects p ON p.id = n.project_id ORDER BY n.position",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| NoteEntry {
            id: row.get("id"),
            title: row.get("title"),
            content: row.get("content"),
            position: row.get("position"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
            project: project_of(row),
            work: NoteWork::from_row(row),
        })
        .collect())
}

pub(super) async fn import_note(db: &Db, entry: &NoteEntry) -> Result<Upsert, String> {
    // The same rules as every other writer: a hand-edited file cannot store a bad deadline.
    entry.work.check()?;
    let w = &entry.work;
    let project_id = resolve_project(db, &entry.project).await;
    let exists = id_by(db, "notes", "id", &entry.id).await?.is_some();
    if exists {
        // An unresolvable project keeps the note's current local project.
        let changed = sqlx::query(
            "UPDATE notes SET title = ?, content = ?, position = ?, updated_at = ?, \
             project_id = COALESCE(?, project_id), \
             due_date = ?, due_time = ?, priority = ?, status = ? \
             WHERE id = ? AND (title IS NOT ? OR content IS NOT ? OR position IS NOT ? \
             OR (? IS NOT NULL AND project_id IS NOT ?) \
             OR due_date IS NOT ? OR due_time IS NOT ? OR priority IS NOT ? OR status IS NOT ?)",
        )
        .bind(&entry.title)
        .bind(&entry.content)
        .bind(entry.position)
        .bind(&entry.updated_at)
        .bind(&project_id)
        .bind(&w.due_date)
        .bind(&w.due_time)
        .bind(w.priority)
        .bind(&w.status)
        .bind(&entry.id)
        .bind(&entry.title)
        .bind(&entry.content)
        .bind(entry.position)
        .bind(&project_id)
        .bind(&project_id)
        .bind(&w.due_date)
        .bind(&w.due_time)
        .bind(w.priority)
        .bind(&w.status)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected()
            > 0;
        return Ok(if changed {
            Upsert::Updated
        } else {
            Upsert::Unchanged
        });
    }
    sqlx::query(
        "INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at, \
         due_date, due_time, priority, status) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&entry.id)
    .bind(&entry.title)
    .bind(&entry.content)
    .bind(&project_id)
    .bind(entry.position)
    .bind(&entry.created_at)
    .bind(&entry.updated_at)
    .bind(&w.due_date)
    .bind(&w.due_time)
    .bind(w.priority)
    .bind(&w.status)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(Upsert::Created)
}
