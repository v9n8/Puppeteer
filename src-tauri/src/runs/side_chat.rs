//! Side chat (TU-09): a quick question asked beside a session, in a panel, on a
//! hidden fork of it ([`super::fork_core::ForkMode::Side`]). The main session
//! goes on as it was: its log, row, scheduled sends and running turn are never
//! touched; an answer only reaches it through the user's "Bring back" quote.
//!
//! The fork's `runs.side_of_run_id` names the main session and keeps the fork out
//! of every run list. A main session may have many open side chats, one per tab
//! of its panel. Closing one (its tab's trash, or hiding a tab that never ran a
//! turn) archives it; "Keep as session" clears the mark, so it shows in History
//! under the user's name for it, else as "<main title> (side chat)".

use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use super::fork_core::log_path;
use super::rewind::{is_prompt, kind};
use super::RunRegistry;
use crate::db::Db;

/// An open side chat of a main session: one tab of its panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SideChat {
    pub id: String,
    pub main_run_id: String,
    pub project_id: String,
    pub engine: String,
    pub status: String,
    pub session_id: Option<String>,
    /// The user's name for it (rename); None: titled from `prompt`.
    pub title: Option<String>,
    /// Byte offset of the side chat's log where its own turns start.
    pub from: u64,
    /// The engine conversation came along; false = the history is shown, the model starts afresh.
    pub conversation: bool,
    /// Text of the first prompt of its own turns: its tab's title while the
    /// side chat is unnamed. "" for one with no text (or a log that cannot be
    /// read); None before any.
    pub prompt: Option<String>,
    /// The side run's own accounts (None = the project / global default): its
    /// turns run on them, so a tab rebuilt after a restart shows them.
    pub claude_account_id: Option<String>,
    pub codex_account_id: Option<String>,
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
    claude_account_id: Option<String>,
    codex_account_id: Option<String>,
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

const COLUMNS: &str = "SELECT r.id, r.project_id, r.engine, r.status, r.session_id, r.title, r.side_from, p.path AS project_path,
     r.claude_account_id, r.codex_account_id
     FROM runs r JOIN projects p ON p.id = r.project_id";

/// The longest first prompt kept, in chars. The tab title is read from it on
/// the frontend (a quote's note follows the quote), so it must hold one
/// maximum-size quote whole: 20 000 chars of excerpt, up to twice that once
/// each line gets its `> `, then the note. Nothing bounds a whole prompt (50
/// quotes, any typed text), so a cap still keeps a pasted megabyte out of
/// `side_chat_list` / `side_chat_refs`. `SIDE_CHAT_PROMPT_MAX_CHARS` in
/// src/lib/sideChatPromptTitle.ts mirrors it, so a live tab reads the same title.
const PROMPT_MAX_CHARS: usize = 64_000;

fn side_chat(main_run_id: &str, row: Row) -> SideChat {
    let log = log_path(&row.project_path, &row.id);
    let from = row.side_from.unwrap_or(0).max(0) as u64;
    // Not started yet: its pending fork record says whether the conversation comes along.
    let conversation = row.session_id.is_some() || super::fork::pending_in(&log).is_some_and(|f| f.session_id.is_some());
    let prompt = first_prompt_at(&log, from);
    SideChat {
        id: row.id,
        main_run_id: main_run_id.to_string(),
        project_id: row.project_id,
        engine: row.engine,
        status: row.status,
        session_id: row.session_id,
        title: row.title,
        from,
        conversation,
        prompt,
        claude_account_id: row.claude_account_id,
        codex_account_id: row.codex_account_id,
    }
}

/// The first prompt of `log` (read from a side chat's `side_from`): its text,
/// capped at [`PROMPT_MAX_CHARS`] chars; "" when it has none. None before any.
pub(crate) fn first_prompt(mut log: impl BufRead) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if log.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        if line.first() != Some(&b'{') {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if is_prompt(&v) {
            return Ok(Some(super::fork_mirrored::prompt_text(&v).trim().chars().take(PROMPT_MAX_CHARS).collect()));
        }
    }
}

/// [`first_prompt`] of the side chat log at `log`, from byte `from`. A log that
/// is there but cannot be read counts as one with a prompt: hiding the panel
/// archives only tabs that never ran a turn, so it must not take this one.
fn first_prompt_at(log: &Path, from: u64) -> Option<String> {
    let read = || -> std::io::Result<Option<String>> {
        let mut file = super::rewind::open_log(log, std::fs::OpenOptions::new().read(true))?;
        file.seek(SeekFrom::Start(from))?;
        first_prompt(BufReader::new(file))
    };
    match read() {
        Ok(prompt) => prompt,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            tracing::warn!(event = "side_chat_prompt_unreadable", log = %log.display(), error = %e);
            Some(String::new())
        }
    }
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

/// The open side chats of `main_run_id`, oldest first: its panel's tabs.
pub(crate) async fn list(db: &Db, main_run_id: &str) -> Result<Vec<SideChat>, String> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "{COLUMNS} WHERE r.side_of_run_id = ? AND r.archived_at IS NULL AND r.deleted_at IS NULL ORDER BY r.created_at, r.rowid"
    ))
    .bind(main_run_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|row| side_chat(main_run_id, row)).collect())
}

/// A new side chat of `main_run_id`, whatever others are open: a new tab.
pub(crate) async fn create(db: &Db, registry: &RunRegistry, main_run_id: &str) -> Result<SideChat, String> {
    create_in(db, registry, main_run_id, None).await
}

/// [`create`], with a card synced from the CLI synced first; `claude_dirs` are
/// the Claude transcript stores (None: the app's, as Fork).
pub(crate) async fn create_in(
    db: &Db,
    registry: &RunRegistry,
    main_run_id: &str,
    claude_dirs: Option<Vec<PathBuf>>,
) -> Result<SideChat, String> {
    let out = super::fork_mirrored::side_fork_in(db, registry, main_run_id, claude_dirs).await?;
    let row: Row = sqlx::query_as(&format!("{COLUMNS} WHERE r.id = ?"))
        .bind(&out.run.id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let mut side = side_chat(main_run_id, row);
    side.conversation = out.conversation;
    Ok(side)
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

/// Keep side chat `run_id` as a normal session: unhidden, keeping the user's
/// name for it, else named after its main session.
pub(crate) async fn keep(db: &Db, run_id: &str) -> Result<(), String> {
    let main = main_of(db, run_id).await?;
    let main_title: Option<String> = sqlx::query_scalar::<_, Option<String>>("SELECT title FROM runs WHERE id = ?")
        .bind(&main)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .flatten();
    sqlx::query(
        "UPDATE runs SET side_of_run_id = NULL, side_from = NULL, title = COALESCE(title, ?)
         WHERE id = ? AND side_of_run_id IS NOT NULL",
    )
    .bind(main_title.map(|t| format!("{t} (side chat)")))
    .bind(run_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    // Its prompts still open were raised as a side chat's: they now belong to this session.
    super::permission::clear_side_of(run_id);
    Ok(())
}

/// Which of `ids` are side chats that can still show again: open, or trashed
/// with their session (a restore brings them back). The panel keeps a draft per
/// side chat in the webview's storage and drops those whose id is not here:
/// purged with its session (Trash, storage cleanup), closed (never reopened),
/// or kept as a session (its composer has its own draft).
pub(crate) async fn existing(db: &Db, ids: &[String]) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for id in ids {
        let row: Option<String> = sqlx::query_scalar(
            "SELECT id FROM runs WHERE id = ? AND side_of_run_id IS NOT NULL AND archived_at IS NULL",
        )
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
        found.extend(row);
    }
    Ok(found)
}

/// The open side chats among `ids` (a reload's live runs), each with its main
/// session and project: the app re-attaches them as side chats, which
/// `list_runs` never names. Missing: any other run, closed, kept, trashed or unknown.
pub(crate) async fn by_ids(db: &Db, ids: &[String]) -> Result<Vec<SideChat>, String> {
    let mut found = Vec::new();
    for id in ids {
        let main: Option<String> = sqlx::query_scalar(
            "SELECT side_of_run_id FROM runs
             WHERE id = ? AND side_of_run_id IS NOT NULL AND archived_at IS NULL AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        let Some(main) = main else { continue };
        let row: Option<Row> = sqlx::query_as(&format!("{COLUMNS} WHERE r.id = ?"))
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
        found.extend(row.map(|row| side_chat(&main, row)));
    }
    Ok(found)
}

/// A side chat a draft of its main session may reference (SE-40): open or
/// closed, not trashed. A kept one is a session and is not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SideChatRef {
    pub id: String,
    /// Byte offset of its log where its own turns start.
    pub from: u64,
    /// The first prompt of its own turns, as [`SideChat::prompt`]: the
    /// reference's title while it is unnamed ([`Self::title`] None).
    pub prompt: Option<String>,
    /// The user's name for it (rename); None: titled from `prompt`.
    pub title: Option<String>,
    /// Closed (archived): the reference still reads, its tab is gone.
    pub archived: bool,
}

#[derive(sqlx::FromRow)]
struct RefRow {
    id: String,
    side_from: Option<i64>,
    title: Option<String>,
    archived: bool,
    project_path: String,
}

/// The side chats of `main_run_id` a reference may name, oldest first: open and
/// closed ones, not trashed. The panel lists only the open ones, but a draft
/// may still name a closed one, and the panel may never have been opened.
pub(crate) async fn refs(db: &Db, main_run_id: &str) -> Result<Vec<SideChatRef>, String> {
    let rows: Vec<RefRow> = sqlx::query_as(
        "SELECT r.id, r.side_from, r.title, r.archived_at IS NOT NULL AS archived, p.path AS project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.side_of_run_id = ? AND r.deleted_at IS NULL ORDER BY r.created_at, r.rowid",
    )
    .bind(main_run_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let from = row.side_from.unwrap_or(0).max(0) as u64;
            let prompt = first_prompt_at(&log_path(&row.project_path, &row.id), from);
            SideChatRef { id: row.id, from, prompt, title: row.title, archived: row.archived }
        })
        .collect())
}

#[tauri::command]
pub async fn side_chat_existing(db: State<'_, Db>, ids: Vec<String>) -> Result<Vec<String>, String> {
    existing(db.inner(), &ids).await
}

#[tauri::command]
pub async fn side_chat_by_ids(db: State<'_, Db>, ids: Vec<String>) -> Result<Vec<SideChat>, String> {
    by_ids(db.inner(), &ids).await
}

#[tauri::command]
pub async fn side_chat_refs(db: State<'_, Db>, main_run_id: String) -> Result<Vec<SideChatRef>, String> {
    refs(db.inner(), &main_run_id).await
}

#[tauri::command]
pub async fn side_chat_list(db: State<'_, Db>, main_run_id: String) -> Result<Vec<SideChat>, String> {
    list(db.inner(), &main_run_id).await
}

#[tauri::command]
pub async fn side_chat_new(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    main_run_id: String,
) -> Result<SideChat, String> {
    create(db.inner(), registry.inner(), &main_run_id).await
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

#[cfg(test)]
#[path = "side_chat_sync_tests.rs"]
mod sync_tests;
