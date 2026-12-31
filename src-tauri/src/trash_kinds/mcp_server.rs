//! MCP servers in the Trash (`mcp_servers.deleted_at`). A trashed server keeps its stored
//! secrets until a purge, so a restore brings it back with them; its project links and session
//! overrides are dropped when it is moved here (`commands::mcp_impact`, shown before the move),
//! and a restore does not bring those back. Meanwhile every read that lists, loads, runs or
//! backs up a server skips it, so its secrets reach no run (Claude or Codex), export, backup,
//! broker or token lookup.
//!
//! `name` stays UNIQUE over every row (it is a column constraint), so a create or rename onto
//! a trashed server's name is refused with [`shared::name_in_trash`] instead of a raw clash.

use std::path::Path;

use tauri::AppHandle;

use super::{shared, PurgeOutcome, TrashItem, TrashKind};
use crate::commands::mcp::{row_to_server, McpServer, SELECT_COLS};
use crate::db::Db;
use crate::secrets::McpSecrets;

const TABLE: &str = "mcp_servers";

/// The trashed row's name when a live one already uses it. Binary `=` like the UNIQUE
/// column, which makes such a twin impossible today: the check only keeps restore safe.
const TWIN_SQL: &str = "SELECT t.name FROM mcp_servers t JOIN mcp_servers o \
                        ON o.id != t.id AND o.deleted_at IS NULL AND o.name = t.name WHERE t.id = ?";

/// Names of project `?`'s servers that a settings backup carries: reviewed, not in the Trash.
pub(crate) const BACKUP_PROJECT_NAMES: &str = "SELECT m.name FROM project_mcp_servers pm \
     JOIN mcp_servers m ON m.id = pm.server_id \
     WHERE pm.project_id = ? AND m.proposed = 0 AND m.deleted_at IS NULL ORDER BY m.name";

/// Servers a settings backup leaves out but its import still writes to by name: proposals
/// nobody reviewed (updated and marked reviewed) and servers in the Trash (brought back).
pub(crate) const UNEXPORTED_NAMES: &str =
    "SELECT name FROM mcp_servers WHERE proposed = 1 OR deleted_at IS NOT NULL ORDER BY name";

/// How many rows a settings-backup import can bring back from the Trash (projects, their
/// repos and MCP servers); the import tells the Trash screen when it moved. Here to keep that
/// file's size.
pub(crate) const BACKUP_REVIVABLE_COUNT: &str = "SELECT \
     (SELECT COUNT(*) FROM projects WHERE deleted_at IS NOT NULL) + \
     (SELECT COUNT(*) FROM repos WHERE deleted_at IS NOT NULL) + \
     (SELECT COUNT(*) FROM mcp_servers WHERE deleted_at IS NOT NULL)";

/// MCP servers in the Trash, last trashed first; `detail` is the transport.
pub(crate) async fn list(db: &Db) -> Result<Vec<TrashItem>, String> {
    let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT id, name, transport, deleted_at, created_at FROM mcp_servers \
         WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC, name",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(id, name, transport, deleted_at, created_at)| TrashItem {
            kind: TrashKind::McpServer,
            id,
            name,
            project_id: None,
            project_name: None,
            deleted_at,
            created_at,
            detail: Some(transport),
        })
        .collect())
}

/// Moves a live one to the Trash; `false` when there is none to move. Takes a transaction too:
/// the delete unbinds the server's projects and sessions in the same one (`commands::mcp_impact`).
pub(crate) async fn trash<'e>(conn: impl sqlx::SqliteExecutor<'e>, id: &str) -> Result<bool, String> {
    let done = sqlx::query("UPDATE mcp_servers SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL")
        .bind(shared::now())
        .bind(id)
        .execute(conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() > 0)
}

pub(crate) async fn restore(db: &Db, id: &str) -> Result<(), String> {
    shared::restore_checked(db, TABLE, id, Some(TWIN_SQL)).await
}

/// Deletes one in the Trash for good: the row (its project links go by cascade, its session
/// overrides by trigger) and its stored secrets. Secrets that cannot be removed are a leftover.
pub(crate) async fn purge(db: &Db, _app_data: &Path, id: &str) -> Result<PurgeOutcome, String> {
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM mcp_servers WHERE id = ? AND deleted_at IS NOT NULL")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
    let Some(name) = name else {
        return Err(shared::NOT_IN_TRASH.to_string());
    };
    delete_trashed_row(db, id).await?;
    let mut outcome = PurgeOutcome::default();
    outcome.leftovers.extend(secrets_leftover(id, &name, crate::secrets::delete_mcp_secrets(id)));
    Ok(outcome)
}

/// Deletes the row only while it is still in the Trash: a Restore landing after the purge's
/// check keeps the server, and the purge stops before its secrets.
async fn delete_trashed_row(db: &Db, id: &str) -> Result<(), String> {
    let deleted = sqlx::query("DELETE FROM mcp_servers WHERE id = ? AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    if deleted == 0 {
        return Err(shared::NOT_IN_TRASH.to_string());
    }
    Ok(())
}

/// The purge leftover for server `id` (`name`) when removing its stored secrets failed. The
/// error is logged, never shown: it comes from the secret store, and the text names the server only.
fn secrets_leftover(id: &str, name: &str, removed: anyhow::Result<()>) -> Option<String> {
    let e = removed.err()?;
    tracing::warn!(event = "mcp_purge_secrets_failed", server = %id, error = %e);
    Some(format!("MCP server '{name}': its stored secrets could not be removed"))
}

/// Emits the event its screen refetches on.
pub(crate) fn changed(app: &AppHandle) {
    crate::commands::lists_sync::mcp_changed(app);
}

/// Whether server `id` is in the Trash.
pub(crate) async fn is_trashed(db: &Db, id: &str) -> Result<bool, String> {
    shared::in_trash(db, TABLE, id).await
}

/// The stored secrets "Test connection" may reuse for server `id`: only a live row lends its
/// own. A new server, one in the Trash, an id with no row (secrets a failed purge left behind)
/// or a failed read lends nothing.
pub(crate) async fn stored_secrets_if_live(db: &Db, id: Option<&str>) -> McpSecrets {
    let Some(id) = id else { return McpSecrets::default() };
    let live: Result<Option<i64>, sqlx::Error> =
        sqlx::query_scalar("SELECT 1 FROM mcp_servers WHERE id = ? AND deleted_at IS NULL")
            .bind(id)
            .fetch_optional(db)
            .await;
    if matches!(live, Ok(Some(_))) {
        crate::secrets::get_mcp_secrets(id)
    } else {
        McpSecrets::default()
    }
}

/// Whether the phone's toggle refuses item `id` of `table`: an MCP server in the Trash is not
/// there for it. A failed read is an error the caller refuses on (fail closed), so the phone
/// hears a host failure, not "not found".
pub(crate) async fn remote_toggle_refused(db: &Db, table: &str, id: &str) -> Result<bool, String> {
    if table != TABLE {
        return Ok(false);
    }
    is_trashed(db, id).await
}

/// The MCP list of Settings: every server not in the Trash, by name.
pub(crate) async fn live_servers(db: &Db) -> Result<Vec<McpServer>, String> {
    let rows = sqlx::query(&format!(
        "SELECT {SELECT_COLS} FROM mcp_servers WHERE deleted_at IS NULL ORDER BY name"
    ))
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(row_to_server).collect())
}

/// Server `id` unless it is in the Trash. Only key names, never secret VALUEs.
pub(crate) async fn live_server(db: &Db, id: &str) -> Result<McpServer, String> {
    let row = sqlx::query(&format!(
        "SELECT {SELECT_COLS} FROM mcp_servers WHERE id = ? AND deleted_at IS NULL"
    ))
    .bind(id)
    .fetch_one(db)
    .await
    .map_err(|e| format!("MCP server not found: {e}"))?;
    Ok(row_to_server(&row))
}

/// Err when a server other than `except_id` is named `name`: a live one keeps the old
/// message, one in the Trash says so (the name is not free until it is restored or purged).
pub(crate) async fn check_name_free(db: &Db, name: &str, except_id: Option<&str>) -> Result<(), String> {
    let trashed: Option<bool> = sqlx::query_scalar(
        "SELECT deleted_at IS NOT NULL FROM mcp_servers WHERE name = ? AND id <> IFNULL(?, '')",
    )
    .bind(name)
    .bind(except_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    match trashed {
        None => Ok(()),
        Some(true) => Err(shared::name_in_trash(name)),
        Some(false) => Err(format!("MCP server '{name}' already exists")),
    }
}

/// Whether only servers in the Trash hold `name` (case-insensitive, like `import::name_taken`):
/// an import that would skip or overwrite it is refused instead of pointing at a trashed one.
pub(crate) async fn name_held_by_trashed(db: &Db, name: &str) -> Result<bool, String> {
    let first: Option<bool> = sqlx::query_scalar(
        "SELECT deleted_at IS NOT NULL AS trashed FROM mcp_servers WHERE name = ? COLLATE NOCASE \
         ORDER BY trashed LIMIT 1",
    )
    .bind(name)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(first == Some(true))
}

/// Takes the server named `name` out of the Trash, for a settings-backup import of that name
/// (it restores the server rather than failing on the UNIQUE name); `false` when none was there.
pub(crate) async fn revive_by_name(db: &Db, name: &str) -> Result<bool, String> {
    let done = sqlx::query("UPDATE mcp_servers SET deleted_at = NULL WHERE name = ? AND deleted_at IS NOT NULL")
        .bind(name)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() > 0)
}

/// Drops project `project_id`'s server links before its list is saved again, except those of
/// servers in the Trash: the list on screen no longer shows them, and a restore brings them back.
pub(crate) async fn clear_project_links(conn: &mut sqlx::SqliteConnection, project_id: &str) -> Result<(), String> {
    sqlx::query(
        "DELETE FROM project_mcp_servers WHERE project_id = ? \
         AND server_id NOT IN (SELECT id FROM mcp_servers WHERE deleted_at IS NOT NULL)",
    )
    .bind(project_id)
    .execute(conn)
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "mcp_server_tests.rs"]
mod tests;
