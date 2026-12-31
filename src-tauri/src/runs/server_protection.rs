//! Servers with "Production — always ask" on (`servers.protected`). A Claude run
//! gets the list in [`ENV`] (id, label, ssh alias, host: nothing secret): its
//! sidecar's PreToolUse hook (sidecar/server-protection.mjs) sends every
//! `vps_run` on one, and every shell command naming one after ssh / scp / sftp /
//! rsync, to the app's approval dialog, once only, in every permission mode.
//! Any other engine (Codex) never gets them: no Host block in its ssh config, no
//! line in its prompt, and the built-in MCP server hides them unless the run's
//! MCP config carries [`MCP_GATE_ENV`], which only a Claude run gets.
//!
//! Read at spawn, like `runs::user_hooks`: a flag turned on while a process runs
//! applies from its next spawn ([`ENV`] is in `warm_idle::SPAWN_ENV`, so a parked
//! process with an older list is not adopted). Until then the built-in MCP server
//! refuses `vps_run` on a server protected after the spawn (its id is not in the
//! gate's list).

use std::collections::HashSet;

use serde::Serialize;
use sqlx::Row;
use tokio::process::Command;

use crate::db::Db;

#[cfg(test)]
#[path = "server_protection_tests.rs"]
mod tests;

/// The run's protected servers for the Claude sidecar: a JSON list, or [`UNAVAILABLE`].
pub const ENV: &str = "PUPPETEER_PROTECTED_SERVERS";
/// In the built-in MCP server's env of a Claude run only: the JSON list of the
/// ids protected at spawn. Without it the server hides every protected server.
pub const MCP_GATE_ENV: &str = "PUPPETEER_PROTECTED_SERVERS_GATED";
/// The list could not be read: the sidecar then treats every target as protected.
pub const UNAVAILABLE: &str = "unavailable";

/// Whether a run may reach protected servers at all: only a Claude run, whose
/// sidecar asks the user before each command on one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectedServers {
    Include,
    Exclude,
}

impl ProtectedServers {
    pub fn for_engine(engine: &str) -> Self {
        if engine == "claude" {
            Self::Include
        } else {
            Self::Exclude
        }
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct ProtectedServer {
    pub id: String,
    pub label: String,
    /// The alias this project's run ssh config gives it; None when not linked.
    pub alias: Option<String>,
    pub host: String,
}

/// Ids of every protected server, the Trash included (still a real machine).
pub(crate) async fn protected_ids(db: &Db) -> Result<HashSet<String>, String> {
    sqlx::query_scalar::<_, String>("SELECT id FROM servers WHERE protected = 1")
        .fetch_all(db)
        .await
        .map(|ids| ids.into_iter().collect())
        .map_err(|e| e.to_string())
}

/// Every protected server, not only this project's: a raw `ssh root@<host>`
/// reaches one that is not linked too. The alias is the run config's own.
pub(crate) async fn load(db: &Db, project_id: &str) -> Result<Vec<ProtectedServer>, String> {
    let rows = sqlx::query("SELECT id, label, host FROM servers WHERE protected = 1 ORDER BY label, id")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let aliases = crate::runs::ssh_access::project_aliases(db, project_id).await?;
    Ok(rows
        .iter()
        .map(|row| {
            let id: String = row.get("id");
            ProtectedServer { alias: aliases.get(&id).cloned(), label: row.get("label"), host: row.get("host"), id }
        })
        .collect())
}

/// Give a Claude spawn the list. A failed read sets [`UNAVAILABLE`], never
/// nothing, so the sidecar asks for every ssh-like command instead of none.
/// Returns the [`MCP_GATE_ENV`] value from the same read: a gate read apart could
/// name a server turned on in between, which this list would not ask for.
pub async fn apply(db: &Db, project_id: &str, cmd: &mut Command) -> String {
    let (value, gate) = match load(db, project_id).await {
        Ok(list) => {
            let mut ids: Vec<&str> = list.iter().map(|s| s.id.as_str()).collect();
            ids.sort_unstable();
            match (serde_json::to_string(&list), serde_json::to_string(&ids)) {
                (Ok(value), Ok(gate)) => (value, gate),
                _ => (UNAVAILABLE.to_string(), UNAVAILABLE.to_string()),
            }
        }
        Err(e) => {
            tracing::warn!(event = "protected_servers_read_failed", error = %e);
            (UNAVAILABLE.to_string(), UNAVAILABLE.to_string())
        }
    };
    cmd.env(ENV, value);
    gate
}

/// The value of [`MCP_GATE_ENV`]: the protected ids as a JSON list, sorted, or
/// [`UNAVAILABLE`] (the MCP server then refuses every protected server).
pub(crate) async fn gate_value(db: &Db) -> String {
    match protected_ids(db).await {
        Ok(ids) => {
            let mut ids: Vec<String> = ids.into_iter().collect();
            ids.sort();
            serde_json::to_string(&ids).unwrap_or_else(|_| UNAVAILABLE.to_string())
        }
        Err(e) => {
            tracing::warn!(event = "protected_servers_read_failed", error = %e);
            UNAVAILABLE.to_string()
        }
    }
}
