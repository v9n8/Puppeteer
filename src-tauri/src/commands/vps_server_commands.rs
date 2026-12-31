//! The per-server log of commands agents ran through `vps_run` (table `server_commands`,
//! written by sidecar-mcp `lib/vps-log.mjs`). Read-only here, so no feature gate, like
//! `list_vps_servers`. Desktop only (not in `remote::command::ALLOW_LIST`).

use crate::db::Db;
use serde::Serialize;
use sqlx::Row;
use tauri::State;

/// One `vps_run` call. `command` and `output_tail` were redacted and cut by sidecar-mcp.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ServerCommand {
    pub id: String,
    pub server_id: String,
    pub project_id: Option<String>,
    /// The Project's name while it is live; `None` once it is in the Trash or gone (shown as "—").
    pub project_name: Option<String>,
    pub run_id: Option<String>,
    pub source: String,
    pub command: String,
    /// `None` when ssh timed out, was stopped or could not start.
    pub exit_code: Option<i64>,
    pub ok: bool,
    pub duration_ms: i64,
    pub output_tail: Option<String>,
    pub created_at: String,
}

pub(crate) const DEFAULT_LIMIT: i64 = 50;
pub(crate) const MAX_LIMIT: i64 = 200;

#[tauri::command]
pub async fn list_server_commands(
    db: State<'_, Db>,
    server_id: String,
    limit: Option<i64>,
    before: Option<String>,
    before_id: Option<String>,
) -> Result<Vec<ServerCommand>, String> {
    let (before, before_id) = (before.as_deref(), before_id.as_deref());
    server_commands(db.inner(), &server_id, limit, before, before_id).await
}

/// Longest cursor part accepted; real values are an ISO time and a UUID.
const MAX_CURSOR_LEN: usize = 128;

/// One server's rows, newest first: `$filter` narrows them, `$limit` names the LIMIT parameter.
macro_rules! list_sql {
    ($filter:literal, $limit:literal) => {
        concat!(
            "SELECT c.id, c.server_id, c.project_id, p.name AS project_name, c.run_id, c.source, \
             c.command, c.exit_code, c.ok, c.duration_ms, c.output_tail, c.created_at \
             FROM server_commands c \
             LEFT JOIN projects p ON p.id = c.project_id AND p.deleted_at IS NULL \
             WHERE c.server_id = ?1",
            $filter,
            " ORDER BY c.created_at DESC, c.id DESC LIMIT ",
            $limit
        )
    };
}

const FIRST_PAGE_SQL: &str = list_sql!("", "?2");

/// A separate statement (not `?2 IS NULL OR ...`) so the `created_at` bound reaches the index
/// seek. `c.id < NULL` is never true, so a cursor without an id skips the whole tie.
const NEXT_PAGE_SQL: &str = list_sql!(
    " AND c.created_at <= ?2 AND (c.created_at < ?2 OR c.id < ?3)",
    "?4"
);

/// Newest first; the cursor is the `created_at` and `id` of the last row already shown
/// (exclusive, blank = none). Two sessions can log in the same millisecond, so the id breaks the
/// tie in the order and in the cursor: a page edge between such rows neither skips nor repeats one.
/// Without `before_id`, every row of that `created_at` counts as shown.
pub(crate) async fn server_commands(
    db: &Db,
    server_id: &str,
    limit: Option<i64>,
    before: Option<&str>,
    before_id: Option<&str>,
) -> Result<Vec<ServerCommand>, String> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let before = before.filter(|b| !b.trim().is_empty());
    let before_id = before_id.filter(|b| !b.trim().is_empty());
    let too_long = |v: Option<&str>| v.is_some_and(|v| v.len() > MAX_CURSOR_LEN);
    if too_long(before) || too_long(before_id) {
        return Err("invalid activity cursor".into());
    }
    let query = match before {
        None => sqlx::query(FIRST_PAGE_SQL).bind(server_id).bind(limit),
        Some(before) => sqlx::query(NEXT_PAGE_SQL)
            .bind(server_id)
            .bind(before)
            .bind(before_id)
            .bind(limit),
    };
    let rows = query.fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| ServerCommand {
            id: row.get("id"),
            server_id: row.get("server_id"),
            project_id: row.get("project_id"),
            project_name: row.get("project_name"),
            run_id: row.get("run_id"),
            source: row.get("source"),
            command: row.get("command"),
            exit_code: row.get("exit_code"),
            ok: row.get::<i64, _>("ok") != 0,
            duration_ms: row.get("duration_ms"),
            output_tail: row.get("output_tail"),
            created_at: row.get("created_at"),
        })
        .collect())
}

#[cfg(test)]
#[path = "vps_server_commands_tests.rs"]
mod tests;
