//! VPS server in the Trash (`servers.deleted_at`). Its project links,
//! passphrase and managed key folder stay while it is in the Trash, so a
//! restore brings them back; every reader of `servers` skips it, so runs, MCP
//! and backups cannot use them meanwhile. A purge deletes them with the row.

use std::path::Path;

use sqlx::Row;
use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::db::Db;

const TABLE: &str = "servers";

/// VPS servers in the Trash, the last trashed first, with `user@host:port`.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows = sqlx::query(
        "SELECT id, label, host, port, username, deleted_at, created_at \
         FROM servers WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| TrashItem {
            kind: TrashKind::VpsServer,
            id: row.get("id"),
            name: row.get("label"),
            project_id: None,
            project_name: None,
            deleted_at: row.get("deleted_at"),
            created_at: row.get("created_at"),
            detail: Some(format!(
                "{}@{}:{}",
                row.get::<String, _>("username"),
                row.get::<String, _>("host"),
                row.get::<i64, _>("port")
            )),
        })
        .collect())
}

/// Moves a live one to the Trash; `false` when there is none to move. Takes a transaction too:
/// the delete stamps it in the one that checked no run uses it (`commands::infra_delete`).
pub(crate) async fn trash<'e>(conn: impl sqlx::SqliteExecutor<'e>, id: &str) -> Result<bool, String> {
    shared::stamp(conn, TABLE, id).await
}

/// `label` is not unique, so nothing blocks a restore.
pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    shared::restore_checked(db, TABLE, id, None).await
}

/// Deletes one in the Trash for good, with its project links, passphrase and
/// key folder (which lives under the data root, not `app_data`).
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    if !shared::in_trash(db, TABLE, id).await? {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    let leftovers = crate::commands::vps_servers::hard_delete_server(db, id).await?;
    Ok(PurgeOutcome { leftovers })
}

/// The Servers screen has no list event of its own: it reloads on
/// `trash:changed`, which every caller emits next.
pub(crate) fn changed(_app: &AppHandle) {}

#[cfg(test)]
#[path = "vps_server_tests.rs"]
mod tests;
