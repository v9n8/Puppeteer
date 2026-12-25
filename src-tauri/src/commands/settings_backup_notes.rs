//! Notes in a settings backup: the entry, its export query and its import. Kept out of
//! `settings_backup.rs` (over the file-size cap); declared there as a child module so the
//! private `Upsert` and `resolve_project` stay reachable.
//!
//! An entry carries the note's work fields (deadline, priority, status) at its top level.
//! An existing note is overwritten only by a newer entry (by `updated_at`); a work field absent
//! from it (a backup from before them) keeps the local value, `null` clears it. The reminder
//! mark `reminded_for` is local and never exported. An import does not clear it either: a mark
//! only counts while it equals the note's current deadline, so a deadline changed by the import
//! is reminded again.

use super::{resolve_project, ImportReport, ProjectRef, Upsert};
use crate::db::Db;
use crate::note_work::{NoteWork, NoteWorkPatch};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tauri::AppHandle;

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
    pub(super) work: NoteWorkPatch,
}

/// Every note not in the Trash, in list order, with the project it belongs to (by name and path).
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
         FROM notes n LEFT JOIN projects p ON p.id = n.project_id \
         WHERE n.deleted_at IS NULL ORDER BY n.position",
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
            work: all_fields(NoteWork::from_row(row)),
        })
        .collect())
}

/// Every field as a present key, so an export always carries all four (`null` when unset).
fn all_fields(w: NoteWork) -> NoteWorkPatch {
    NoteWorkPatch {
        due_date: Some(w.due_date),
        due_time: Some(w.due_time),
        priority: Some(w.priority),
        status: Some(w.status),
    }
}

/// Whether the backup's stamp is strictly later than the local one, compared as instants.
/// A backup stamp that does not parse, or lies more than a day ahead of now, cannot prove it
/// is newer, so the local note stays (a far-future stamp would block every later backup);
/// an unreadable local stamp loses.
pub(super) fn is_newer(backup: &str, local: &str) -> bool {
    use chrono::{DateTime, Duration, Utc};
    match (DateTime::parse_from_rfc3339(backup), DateTime::parse_from_rfc3339(local)) {
        (Err(_), _) => false,
        (Ok(b), _) if b > Utc::now() + Duration::hours(24) => false,
        (Ok(_), Err(_)) => true,
        (Ok(b), Ok(l)) => b > l,
    }
}

/// Notes in the Trash. An import that matches one brings it back ([`import_note`]).
pub(super) async fn trashed_note_count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM notes WHERE deleted_at IS NOT NULL")
        .fetch_one(db)
        .await
        .unwrap_or(0)
}

/// Imports the bundle's notes; `true` when one of them came back out of the Trash.
pub(super) async fn import_notes(db: &Db, entries: &[NoteEntry], report: &mut ImportReport) -> bool {
    let trashed_before = trashed_note_count(db).await;
    for entry in entries {
        let result = import_note(db, entry).await;
        report.record("notes", &entry.title, result);
    }
    trashed_note_count(db).await != trashed_before
}

/// [`import_notes`]. A note that came back refetches what a Restore does: the Notes list and
/// reminder plan, and the Trash screen (an open one would still list it, then fail to act).
pub(super) async fn import_all(app: &AppHandle, db: &Db, entries: &[NoteEntry], report: &mut ImportReport) {
    if import_notes(db, entries, report).await {
        crate::trash_kinds::note::changed(app);
        crate::commands::runs::notify_trash_changed(app);
    }
}

pub(super) async fn import_note(db: &Db, entry: &NoteEntry) -> Result<Upsert, String> {
    let local = sqlx::query(
        "SELECT updated_at, due_date, due_time, priority, status, deleted_at FROM notes WHERE id = ?",
    )
    .bind(&entry.id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    // The same rules as every other writer, checked on the merged result: a hand-edited file
    // cannot store a bad deadline.
    let base = local.as_ref().map(NoteWork::from_row).unwrap_or_default();
    let w = &base.apply(&entry.work)?;
    // A note in the Trash is left out of exports, so a backup that has it is the
    // version to bring back: it comes out of the Trash with the backup's fields.
    let trashed = local.as_ref().is_some_and(|row| row.get::<Option<String>, _>("deleted_at").is_some());
    if let (Some(row), false) = (&local, trashed) {
        if !is_newer(&entry.updated_at, row.get("updated_at")) {
            return Ok(Upsert::Unchanged);
        }
    }
    let project_id = resolve_project(db, &entry.project).await;
    if local.is_some() {
        // An unresolvable project keeps the note's current local project.
        let changed = sqlx::query(
            "UPDATE notes SET title = ?, content = ?, position = ?, updated_at = ?, \
             project_id = COALESCE(?, project_id), \
             due_date = ?, due_time = ?, priority = ?, status = ?, deleted_at = NULL \
             WHERE id = ? AND (deleted_at IS NOT NULL OR title IS NOT ? OR content IS NOT ? OR position IS NOT ? \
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
