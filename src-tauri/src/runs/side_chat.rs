//! Side chat (TU-09): a quick question asked beside a session, in a panel, on a
//! hidden fork of it ([`super::fork_core::ForkMode::Side`]). The main session
//! goes on as it was: its log, row, scheduled sends and running turn are never
//! touched; an answer only reaches it through the user's "Bring back" quote.
//!
//! The fork's `runs.side_of_run_id` names the main session and keeps the fork out
//! of every run list. A main session has at most one open side chat (a partial
//! unique index). Closing archives it; "Keep as session" clears the mark, so it
//! shows in History as "<main title> (side chat)".

use std::io::BufRead;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use super::fork_core::log_path;
use super::rewind::{is_prompt, kind};
use super::RunRegistry;
use crate::db::Db;

/// The open side chat of a main session, for its panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SideChat {
    pub id: String,
    pub main_run_id: String,
    pub project_id: String,
    pub engine: String,
    pub status: String,
    pub session_id: Option<String>,
    pub title: Option<String>,
    /// Byte offset of the side chat's log where its own turns start.
    pub from: u64,
    /// The engine conversation came along; false = the history is shown, the model starts afresh.
    pub conversation: bool,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    project_id: String,
    engine: String,
    status: String,
    session_id: Option<String>,
    title: Option<String>,
    side_from: Option<i64>,
    project_path: String,
}

/// The turns of a log, read up to the end of its complete lines.
pub(crate) struct LogTurns {
    /// Where the last finished turn starts (its prompt record); None before any.
    pub done: Option<u64>,
    /// The end of the complete lines (a line still being written is left out).
    pub end: u64,
    /// A prompt starts after the last finished turn: a turn begun after the
    /// session's status was read, one that never finished (stopped or crashed
    /// without a `result`), or a local command, which never gets a `result`.
    /// A side chat leaves it out; with no finished turn
    /// before it, the whole log is copied, or the panel would wait for ever.
    pub open: bool,
}

/// Where the last finished turn of `log` starts (the prompt record of the last
/// turn with a top-level `result`, or with the end mark of a log synced from a
/// transcript, which has no `result`; None before any), and the end of its
/// complete lines (a line still being written is left out).
pub(crate) fn completed_through(log: impl BufRead) -> std::io::Result<(Option<u64>, u64)> {
    log_turns(log).map(|t| (t.done, t.end))
}

/// [`completed_through`], and whether a turn is open after the last finished one.
pub(crate) fn log_turns(mut log: impl BufRead) -> std::io::Result<LogTurns> {
    let mut line = Vec::new();
    let (mut end, mut turn, mut through) = (0u64, None::<u64>, None::<u64>);
    loop {
        line.clear();
        let n = log.read_until(b'\n', &mut line)?;
        if n == 0 || line.last() != Some(&b'\n') {
            return Ok(LogTurns { done: through, end, open: turn.is_some() && turn != through });
        }
        let at = end;
        end += n as u64;
        if line.first() != Some(&b'{') {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if is_prompt(&v) {
            turn = Some(at);
        } else if (kind(&v) == Some("result") && v.get("parent_tool_use_id").is_none_or(Value::is_null)) || synced_turn_end(&v) {
            through = turn.or(through);
        }
    }
}

/// A synced log's end mark (`runs::turn_marks`): only the sync gives it the
/// transcript's `duration_ms`. The drain's own mark has none and follows a
/// `result` that may be a sub-agent's, so it must not close a turn.
fn synced_turn_end(v: &Value) -> bool {
    kind(v) == Some(super::turn_marks::TURN_END) && v.get("duration_ms").is_some()
}

/// The open side chat of `main_run_id`, if any.
pub(crate) async fn get(db: &Db, main_run_id: &str) -> Result<Option<SideChat>, String> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT r.id, r.project_id, r.engine, r.status, r.session_id, r.title, r.side_from, p.path AS project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.side_of_run_id = ? AND r.archived_at IS NULL AND r.deleted_at IS NULL",
    )
    .bind(main_run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let Some(row) = row else {
        return Ok(None);
    };
    // Not started yet: its pending fork record says whether the conversation comes along.
    let conversation = row.session_id.is_some()
        || super::fork::pending_in(&log_path(&row.project_path, &row.id)).is_some_and(|f| f.session_id.is_some());
    Ok(Some(SideChat {
        id: row.id,
        main_run_id: main_run_id.to_string(),
        project_id: row.project_id,
        engine: row.engine,
        status: row.status,
        session_id: row.session_id,
        title: row.title,
        from: row.side_from.unwrap_or(0).max(0) as u64,
        conversation,
    }))
}

/// The open side chat of `main_run_id`, made first when there is none.
pub(crate) async fn open(db: &Db, registry: &RunRegistry, main_run_id: &str) -> Result<SideChat, String> {
    open_in(db, registry, main_run_id, None).await
}

/// [`open`], with a card synced from the CLI synced first; `claude_dirs` are
/// the Claude transcript stores (None: the app's, as Fork).
pub(crate) async fn open_in(
    db: &Db,
    registry: &RunRegistry,
    main_run_id: &str,
    claude_dirs: Option<Vec<PathBuf>>,
) -> Result<SideChat, String> {
    if let Some(side) = get(db, main_run_id).await? {
        return Ok(side);
    }
    match super::fork_mirrored::side_fork_in(db, registry, main_run_id, claude_dirs).await {
        Ok(out) => {
            let mut side = get(db, main_run_id).await?.ok_or("side chat not found")?;
            side.conversation = out.conversation;
            Ok(side)
        }
        // Two opens raced and the unique index let one through: that one is the side chat.
        Err(e) if e.contains("UNIQUE constraint failed") => get(db, main_run_id).await?.ok_or(e),
        Err(e) => Err(e),
    }
}

/// The main session of side chat `run_id`; 'not_side_chat' for any other run.
async fn main_of(db: &Db, run_id: &str) -> Result<String, String> {
    let main: Option<Option<String>> = sqlx::query_scalar("SELECT side_of_run_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    main.flatten().ok_or_else(|| "not_side_chat".to_string())
}

/// Close side chat `run_id`: it is archived (and stays hidden). Refused while
/// it runs ('run_active'): the panel stops it first.
pub(crate) async fn close(db: &Db, registry: &RunRegistry, run_id: &str) -> Result<(), String> {
    main_of(db, run_id).await?;
    // Also closes its warm process; held so no resume starts meanwhile.
    let _claim = super::claim::take(registry, run_id).await.map_err(|_| "run_active")?;
    let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    if status == "running" {
        return Err("run_active".into());
    }
    sqlx::query("UPDATE runs SET archived_at = ? WHERE id = ? AND archived_at IS NULL")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(run_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    // Only the side chat's own: nothing may continue it once closed.
    crate::runs::auto_send::cancel_pending(db, run_id).await;
    Ok(())
}

/// Keep side chat `run_id` as a normal session: unhidden, named after its main session.
pub(crate) async fn keep(db: &Db, run_id: &str) -> Result<(), String> {
    let main = main_of(db, run_id).await?;
    let main_title: Option<String> = sqlx::query_scalar::<_, Option<String>>("SELECT title FROM runs WHERE id = ?")
        .bind(&main)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .flatten();
    sqlx::query(
        "UPDATE runs SET side_of_run_id = NULL, side_from = NULL, title = COALESCE(?, title)
         WHERE id = ? AND side_of_run_id IS NOT NULL",
    )
    .bind(main_title.map(|t| format!("{t} (side chat)")))
    .bind(run_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn side_chat_get(db: State<'_, Db>, main_run_id: String) -> Result<Option<SideChat>, String> {
    get(db.inner(), &main_run_id).await
}

#[tauri::command]
pub async fn side_chat_open(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    main_run_id: String,
) -> Result<SideChat, String> {
    open(db.inner(), registry.inner(), &main_run_id).await
}

#[tauri::command]
pub async fn side_chat_close(db: State<'_, Db>, registry: State<'_, RunRegistry>, run_id: String) -> Result<(), String> {
    close(db.inner(), registry.inner(), &run_id).await
}

#[tauri::command]
pub async fn side_chat_keep(db: State<'_, Db>, run_id: String) -> Result<(), String> {
    keep(db.inner(), &run_id).await?;
    // A session now: searchable, and on the phone's lists.
    crate::commands::session_search::refresh_run_later(db.inner(), &run_id);
    crate::commands::run_archive::notify_lists_changed();
    Ok(())
}

#[cfg(test)]
#[path = "side_chat_tests.rs"]
mod tests;
