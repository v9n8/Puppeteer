//! Tauri commands of the Telegram export import (read only). All of them need
//! `integrations.telegram`. The path comes from the file dialog as is (any OS,
//! any folder name) and is only read, never stored or echoed back: errors are
//! `"<code>: <fixed English detail>"`. Remote: not exposed.

use crate::features;
use crate::slack_threads::store::AddSlackThreadResult;
use crate::slack_threads::telegram::import::{
    self, ImportArgs, TelegramExport, TelegramImportChat,
};
use crate::slack_threads::{CodedError, SlackThreadsState};
use std::path::PathBuf;
use tauri::State;

type CmdResult<T> = Result<T, String>;

pub const FEATURE: &str = "integrations.telegram";

async fn telegram_only(state: &SlackThreadsState) -> CmdResult<()> {
    features::require(&state.ctx().db, FEATURE).await
}

/// The code only: the detail is fixed text, and a file's content or path never
/// reaches the log.
fn failed(e: CodedError) -> String {
    tracing::info!(event = "telegram_import_failed", code = %e.code);
    e.to_string()
}

/// Chats, forum topics and reply chains of an export. Writes nothing.
#[tauri::command]
pub async fn telegram_export_inspect(
    state: State<'_, SlackThreadsState>,
    path: String,
) -> CmdResult<TelegramExport> {
    telegram_only(&state).await?;
    let export = import::read(PathBuf::from(path)).await.map_err(failed)?;
    Ok(import::inspect(&export))
}

/// Import the picked chains (or a whole topic) of one chat as threads.
#[tauri::command]
pub async fn telegram_export_import(
    state: State<'_, SlackThreadsState>,
    path: String,
    peer: String,
    topic_id: Option<i64>,
    roots: Vec<i64>,
    whole_topic: bool,
    project_id: Option<String>,
) -> CmdResult<Vec<AddSlackThreadResult>> {
    telegram_only(&state).await?;
    let args = ImportArgs {
        peer,
        topic_id,
        roots,
        whole_topic,
    };
    import::import(&state, PathBuf::from(path), &args, project_id.as_deref())
        .await
        .map_err(failed)
}

/// Settings › Channels: one row per imported chat.
#[tauri::command]
pub async fn list_telegram_import_chats(
    state: State<'_, SlackThreadsState>,
) -> CmdResult<Vec<TelegramImportChat>> {
    telegram_only(&state).await?;
    import::list_chats(&state.ctx().db).await.map_err(|e| e.to_string())
}
