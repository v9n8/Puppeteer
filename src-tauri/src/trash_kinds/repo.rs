//! Repository of a project in the Trash (`repos.deleted_at`). A repo is only a
//! link to a folder, so nothing on disk is touched; its runs keep `repo_id`
//! while it is in the Trash, and a purge clears that link through the
//! `runs.repo_id` foreign key (`ON DELETE SET NULL`). Every reader of `repos`
//! skips one in the Trash: the project screen, PR inbox, auto-Done, mentions,
//! asset scope and backups cannot use it meanwhile.

use std::path::Path;

use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::commands::projects::{row_to_repo, Repo, REPO_COLUMNS};
use crate::db::Db;

const TABLE: &str = "repos";

/// A restore of a repo whose project is in the Trash. The detail after the
/// quoted name holds no `'`: the UI takes the name from the first to the last one.
pub(crate) fn project_in_trash(project: &str) -> String {
    format!(
        "trash_project_in_trash: '{project}' is in the Trash. \
         Restore the project first, then this item."
    )
}

/// Repositories in the Trash, the last trashed first, with their folder.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT r.id, r.name, r.path, r.project_id, p.name AS project_name, r.deleted_at, \
         r.created_at FROM repos r JOIN projects p ON p.id = r.project_id \
         WHERE r.deleted_at IS NOT NULL ORDER BY r.deleted_at DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| TrashItem {
            kind: TrashKind::Repo,
            id: row.get("id"),
            name: row.get("name"),
            project_id: Some(row.get("project_id")),
            project_name: Some(row.get("project_name")),
            deleted_at: row.get("deleted_at"),
            created_at: row.get("created_at"),
            detail: Some(row.get("path")),
        })
        .collect())
}

/// Moves a live one to the Trash; `false` when there is none to move.
pub(crate) async fn trash(db: &Db, id: &str) -> Result<bool, String> {
    shared::stamp(db, TABLE, id).await
}

/// Repos have no unique name or path, so only a project in the Trash blocks a
/// restore: the repo would come back under a project no screen shows.
pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    let trashed_project: Option<String> = sqlx::query_scalar(
        "SELECT p.name FROM repos r JOIN projects p ON p.id = r.project_id \
         WHERE r.id = ? AND r.deleted_at IS NOT NULL AND p.deleted_at IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    if let Some(project) = trashed_project {
        return Err(project_in_trash(&project));
    }
    shared::restore_checked(db, TABLE, id, None).await
}

/// Deletes one in the Trash for good; it has no files. The Trash check is part
/// of the delete, so an Undo racing the purge keeps the live repo.
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    let r = sqlx::query("DELETE FROM repos WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    if r.rows_affected() == 0 {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    Ok(PurgeOutcome::default())
}

/// The project screen has no repo list event: it reloads on `trash:changed`,
/// which every caller emits next.
pub(crate) fn changed(_app: &AppHandle) {}

/// A project's live repos, by name (its screen's list).
pub(crate) async fn live_for_project(db: &Db, project_id: &str) -> Result<Vec<Repo>, String> {
    let rows = sqlx::query(&format!(
        "SELECT {REPO_COLUMNS} FROM repos WHERE project_id = ? AND deleted_at IS NULL ORDER BY name"
    ))
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(row_to_repo).collect())
}

/// Takes the repo of `project_id` at `path` out of the Trash, so adding that
/// folder again brings back the old row (its runs keep their link) instead of
/// a twin. Its id, or `None` when no repo there is in the Trash.
pub(crate) async fn revive_at_path(
    db: &Db,
    project_id: &str,
    path: &str,
) -> Result<Option<String>, String> {
    let trashed: Option<String> = sqlx::query_scalar(
        "SELECT id FROM repos WHERE project_id = ? AND path = ? AND deleted_at IS NOT NULL \
         ORDER BY deleted_at DESC LIMIT 1",
    )
    .bind(project_id)
    .bind(path)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let Some(id) = trashed else { return Ok(None) };
    shared::restore_checked(db, TABLE, &id, None).await?;
    Ok(Some(id))
}

/// The local repo an imported one lands on (same project, same path or name):
/// `Some(revived)`, a live one first, else one in the Trash, which comes back;
/// `None` when there is none, so the import adds it. Among equals a path match
/// wins over a name match, then the latest removed.
pub(crate) async fn match_for_import(
    db: &Db,
    project_id: &str,
    path: &str,
    name: &str,
) -> Result<Option<bool>, String> {
    let found: Option<(String, bool)> = sqlx::query_as(
        "SELECT id, deleted_at IS NOT NULL FROM repos WHERE project_id = ? AND (path = ? OR name = ?) \
         ORDER BY deleted_at IS NOT NULL, path = ? DESC, deleted_at DESC LIMIT 1",
    )
    .bind(project_id)
    .bind(path)
    .bind(name)
    .bind(path)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    match found {
        None => Ok(None),
        Some((_, false)) => Ok(Some(false)),
        Some((id, true)) => {
            shared::restore_checked(db, TABLE, &id, None).await?;
            Ok(Some(true))
        }
    }
}

#[cfg(test)]
#[path = "repo_tests.rs"]
mod tests;
