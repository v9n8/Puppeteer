//! The VPS server reads of a backup that know about the Trash: an export leaves out a server in
//! the Trash (no row, no secret, no project link), an import revives one whose label it brings.
//! A module of its own because `settings_backup.rs` is over the file-size cap.

use crate::db::Db;
use sqlx::Row;

#[cfg(test)]
#[path = "vps_tests.rs"]
mod tests;

/// The exported servers; their passphrase and key are read for these rows only.
pub(super) const EXPORT_SERVERS_SQL: &str = "SELECT id, label, host, port, username, auth_method, \
     private_key_path, tags FROM servers WHERE deleted_at IS NULL ORDER BY label";

/// A project's exported server links (one `?`, the project id).
pub(super) const PROJECT_LINKS_SQL: &str = "SELECT s.label, ps.role FROM project_servers ps \
     JOIN servers s ON s.id = ps.server_id \
     WHERE ps.project_id = ? AND s.deleted_at IS NULL ORDER BY ps.role, s.label";

/// The local row an imported server lands on.
pub(super) struct LocalServer {
    pub id: String,
    pub private_key_path: Option<String>,
    /// In the Trash: the import brings it back ([`revive`]).
    pub trashed: bool,
}

/// The local server for `label` (not unique): a live one first, else one in the Trash.
pub(super) async fn local_server(db: &Db, label: &str) -> Result<Option<LocalServer>, String> {
    let row = sqlx::query(
        "SELECT id, private_key_path, deleted_at IS NOT NULL AS trashed FROM servers \
         WHERE label = ? ORDER BY deleted_at IS NOT NULL LIMIT 1",
    )
    .bind(label)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(row.map(|row| LocalServer {
        id: row.get("id"),
        private_key_path: row.get("private_key_path"),
        trashed: row.get::<i64, _>("trashed") != 0,
    }))
}

/// Takes the server `id` out of the Trash once its import is written; `false` when it was not in.
pub(super) async fn revive(db: &Db, id: &str) -> Result<bool, String> {
    let r =
        sqlx::query("UPDATE servers SET deleted_at = NULL WHERE id = ? AND deleted_at IS NOT NULL")
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(r.rows_affected() > 0)
}

/// The live server a project link names; one in the Trash is "not found".
pub(super) async fn live_server_id(db: &Db, label: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar("SELECT id FROM servers WHERE label = ? AND deleted_at IS NULL LIMIT 1")
        .bind(label)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
}
