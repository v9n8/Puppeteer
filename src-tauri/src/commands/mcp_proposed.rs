//! MCP servers an agent proposed with the built-in `mcp_server_propose` tool
//! (sidecar-mcp/lib/mcp-propose.mjs, migration 0037). The sidecar writes the row
//! turned off (`enabled = 0`, `proposed = 1`) with env / header names only; it
//! never runs, since every reader that launches a server wants `enabled = 1`.
//! The user reviews it in Settings › MCP › Pending review: saving it there
//! (`update_mcp_server`) clears `proposed`. Unreviewed rows stay out of backups.

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::commands::mcp::{row_to_server, McpServer, SELECT_COLS};
use crate::db::Db;

/// The review state of a server, flattened into `McpServer`.
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Proposal {
    /// Proposed by an agent and not reviewed yet.
    #[serde(default)]
    pub proposed: bool,
    /// The session that proposed it, and its title (None once that session is gone).
    #[serde(default)]
    pub proposed_run_id: Option<String>,
    #[serde(default)]
    pub proposed_run_title: Option<String>,
    #[serde(default)]
    pub proposed_at: Option<String>,
}

/// The review state of a row selected with `mcp::SELECT_COLS`.
pub(crate) fn proposal_of(row: &sqlx::sqlite::SqliteRow) -> Proposal {
    Proposal {
        proposed: row.get::<i64, _>("proposed") != 0,
        proposed_run_id: row.get("proposed_run_id"),
        proposed_run_title: row.get("proposed_run_title"),
        proposed_at: row.get("proposed_at"),
    }
}

/// The user saved server `id`: it is a reviewed one from now on.
pub(crate) async fn mark_reviewed(db: &Db, id: &str) -> Result<(), String> {
    sqlx::query("UPDATE mcp_servers SET proposed = 0 WHERE id = ? AND proposed = 1")
        .bind(id)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The servers a settings backup carries, by name: every one but an unreviewed proposal.
/// Where a reviewed one came from stays here: that session (and its title) means
/// nothing on another machine.
pub(crate) async fn backup_servers(db: &Db) -> Result<Vec<McpServer>, String> {
    let rows = sqlx::query(&format!("SELECT {SELECT_COLS} FROM mcp_servers WHERE proposed = 0 AND deleted_at IS NULL ORDER BY name"))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| McpServer { proposal: Proposal::default(), ..row_to_server(row) })
        .collect())
}

#[cfg(test)]
#[path = "mcp_proposed_tests.rs"]
mod tests;
