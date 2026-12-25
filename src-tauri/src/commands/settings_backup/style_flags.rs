//! The response style reads of a backup that know about the Trash: an export leaves out a style
//! in the Trash, an import brings back the one with its id. Also the count that tells whether
//! the style and flag imports brought anything back from the Trash. A module of its own because
//! `settings_backup.rs` is over the file-size cap.

use crate::db::Db;

#[cfg(test)]
#[path = "style_flags_tests.rs"]
mod tests;

/// The exported styles; a style of a project in the Trash stays local too.
pub(super) const EXPORT_SQL: &str =
    "SELECT s.id, s.name, s.description, s.body, s.position, s.created_at, s.updated_at, \
     s.builtin_key, p.name AS project_name, p.path AS project_path \
     FROM response_styles s LEFT JOIN projects p ON p.id = s.project_id \
     WHERE s.deleted_at IS NULL AND (s.project_id IS NULL OR p.deleted_at IS NULL) \
     ORDER BY s.project_id IS NOT NULL, s.position";

/// A project's default style by id (`name, project_id`); one in the Trash is gone.
pub(super) const NAME_OF_SQL: &str =
    "SELECT name, project_id FROM response_styles WHERE id = ? AND deleted_at IS NULL";

/// A live style by id in a scope (`id`, then the scope, NULL = global).
pub(super) const LIVE_IN_SCOPE_SQL: &str = "SELECT id FROM response_styles \
     WHERE id = ? AND deleted_at IS NULL AND IFNULL(project_id, '') = IFNULL(?, '')";

/// A live style by name in a scope (the scope, NULL = global, then the name).
pub(super) const LIVE_BY_NAME_SQL: &str = "SELECT id FROM response_styles \
     WHERE deleted_at IS NULL AND IFNULL(project_id, '') = IFNULL(?, '') AND name = ? COLLATE NOCASE";

/// Writes an imported style onto its local row and takes that row out of the Trash; no row
/// changes when it is live and already the same (name, description, body, then the id, then
/// name, description, body again).
pub(super) const MERGE_SQL: &str =
    "UPDATE response_styles SET name = ?, description = ?, body = ?, updated_at = ?, deleted_at = NULL \
     WHERE id = ? AND (name IS NOT ? OR description IS NOT ? OR body IS NOT ? OR deleted_at IS NOT NULL)";

/// The local style an imported one merges into: the one with its id when live (in any scope:
/// the scope is part of what the user set up), else a live one with its name in `project_id`'s
/// scope, else the one with its id in the Trash, which [`MERGE_SQL`] brings back.
pub(super) async fn import_target(
    db: &Db,
    id: &str,
    project_id: Option<&str>,
    name: &str,
) -> Result<Option<String>, String> {
    let by_id: Option<(String, bool)> =
        sqlx::query_as("SELECT id, deleted_at IS NOT NULL FROM response_styles WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
    if let Some((id, false)) = by_id {
        return Ok(Some(id));
    }
    let by_name: Option<String> = sqlx::query_scalar(LIVE_BY_NAME_SQL)
        .bind(project_id)
        .bind(name)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(by_name.or(by_id.map(|(id, _)| id)))
}

/// Response styles plus session flags in the Trash: the import compares it before and after,
/// and a drop means it brought some back, so the Trash screen must refetch. A failed read
/// counts 0, like `trashed_project_count`: at worst one refetch event is sent or missed.
pub(super) async fn trashed_count(db: &Db) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM response_styles WHERE deleted_at IS NOT NULL) \
              + (SELECT COUNT(*) FROM session_flags WHERE deleted_at IS NOT NULL)",
    )
    .fetch_one(db)
    .await
    .unwrap_or(0)
}
