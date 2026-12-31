//! The VPS server reads of a backup that know about the Trash: an export leaves out a server in
//! the Trash (no row, no secret, no project link), an import revives one whose label it brings.
//! A module of its own because `settings_backup.rs` is over the file-size cap.

use super::Upsert;
use crate::db::Db;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

#[cfg(test)]
#[path = "vps_tests.rs"]
mod tests;

/// The exported servers; their passphrase and key are read for these rows only.
pub(super) const EXPORT_SERVERS_SQL: &str = "SELECT id, label, host, port, username, auth_method, \
     private_key_path, tags, protected FROM servers WHERE deleted_at IS NULL ORDER BY label";

/// An imported server new to this machine (binds: id, label, host, port, username,
/// auth_method, private_key_path, tags, created_at).
pub(super) const INSERT_SERVER_SQL: &str = "INSERT INTO servers (id, label, host, port, username, auth_method, \
     private_key_path, tags, status, last_checked_at, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?)";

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

/// The "Production — always ask" flag of an exported row. Always `Some`: a new
/// export writes the field, so only a bundle made before it reads `None`.
pub(super) fn protected_of(row: &SqliteRow) -> Option<bool> {
    Some(row.get::<i64, _>("protected") != 0)
}

/// Writes an imported server's flag; `None` (an older bundle) keeps the local
/// value, so an import never turns protection off by leaving the field out. A
/// changed flag turns `Unchanged` into `Updated`.
pub(super) async fn import_protected(
    db: &Db,
    id: &str,
    flag: Option<bool>,
    outcome: Upsert,
) -> Result<Upsert, String> {
    let changed = crate::commands::vps_server_protection::set_flag(db, id, flag).await?;
    Ok(if changed && outcome == Upsert::Unchanged { Upsert::Updated } else { outcome })
}
