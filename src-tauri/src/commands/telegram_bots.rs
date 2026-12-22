//! Tauri commands of the Telegram bots (Settings › Channels › Telegram Bot, Threads › Add).
//! All of them need `integrations.telegram`. The token only goes in (`add_telegram_bot`): no
//! answer, error or log line carries it. Errors are `"<code>: <fixed English detail>"`.
//! Remote: not exposed (no phone action).

use crate::features;
use crate::slack_threads::store::AddSlackThreadResult;
use crate::slack_threads::telegram::bot_poll::{TelegramBotsState, FEATURE};
use crate::slack_threads::telegram::bot_store::{self, ChatRow};
use crate::slack_threads::telegram::bot_threads::{self, Pick, RecentChains, Target};
use crate::slack_threads::telegram::bots::{self, AddedBot};
use crate::slack_threads::{store, CodedError, SlackThreadsState};
use serde::Serialize;
use tauri::State;

type CmdResult<T> = Result<T, String>;

async fn telegram_only(state: &SlackThreadsState) -> CmdResult<()> {
    features::require(&state.ctx().db, FEATURE).await
}

/// The code only: details are fixed text, and Telegram data never reaches the log.
fn failed(e: CodedError) -> String {
    tracing::info!(event = "telegram_bot_command_failed", code = %e.code);
    e.to_string()
}

/// One bot row of Settings › Channels.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramBotSource {
    pub id: String,
    pub username: String,
    pub has_token: bool,
    /// The OS store could not be read: not "no token"; Validate stays available.
    pub token_unreadable: bool,
    /// The store's name per OS, the `{detail}` of store errors (never an OS name in the UI).
    pub store_name: &'static str,
    pub stopped: bool,
    pub watched: u32,
    pub pending: u32,
    pub last_update_at: Option<String>,
    pub last_error: Option<String>,
    pub pending_full: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ValidatedBot {
    /// `@username`, read by the row's Validate line like a Slack team.
    pub team: String,
}

#[tauri::command]
pub async fn list_telegram_bots(
    state: State<'_, SlackThreadsState>,
    bots: State<'_, TelegramBotsState>,
) -> CmdResult<Vec<TelegramBotSource>> {
    telegram_only(&state).await?;
    let rows = bot_store::list_bots(&state.ctx().db).await.map_err(|e| failed(store::internal(e)))?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let token = bots.tokens().get(&r.id).await;
        out.push(TelegramBotSource {
            id: r.id,
            username: r.username,
            has_token: matches!(token, Ok(Some(_))),
            token_unreadable: token.is_err(),
            store_name: crate::secrets::store_name(),
            stopped: r.stopped,
            watched: r.watched,
            pending: r.pending,
            last_update_at: r.last_update_at,
            last_error: r.last_error,
            pending_full: r.pending_full,
        });
    }
    Ok(out)
}

#[tauri::command]
pub async fn add_telegram_bot(
    state: State<'_, SlackThreadsState>,
    bots: State<'_, TelegramBotsState>,
    token: String,
) -> CmdResult<AddedBot> {
    telegram_only(&state).await?;
    bots::add(&state, &bots, &token).await.map_err(failed)
}

#[tauri::command]
pub async fn validate_telegram_bot(
    state: State<'_, SlackThreadsState>,
    bots: State<'_, TelegramBotsState>,
    id: String,
) -> CmdResult<ValidatedBot> {
    telegram_only(&state).await?;
    let team = bots::validate(&state, &bots, &id).await.map_err(failed)?;
    Ok(ValidatedBot { team })
}

#[tauri::command]
pub async fn remove_telegram_bot(
    state: State<'_, SlackThreadsState>,
    bots: State<'_, TelegramBotsState>,
    id: String,
) -> CmdResult<()> {
    telegram_only(&state).await?;
    bots::remove(&state, &bots, &id).await.map_err(failed)
}

#[tauri::command]
pub async fn list_telegram_bot_chats(state: State<'_, SlackThreadsState>, bot_id: String) -> CmdResult<Vec<ChatRow>> {
    telegram_only(&state).await?;
    bot_store::list_chats(&state.ctx().db, &bot_id, chrono::Utc::now())
        .await
        .map_err(|e| failed(store::internal(e)))
}

#[tauri::command]
pub async fn set_telegram_chat_state(
    state: State<'_, SlackThreadsState>,
    bot_id: String,
    chat_id: i64,
    chat_state: String,
) -> CmdResult<()> {
    telegram_only(&state).await?;
    bots::set_chat_state(&state.ctx().db, &bot_id, chat_id, &chat_state).await.map_err(failed)
}

#[tauri::command]
pub async fn list_telegram_recent_chains(
    state: State<'_, SlackThreadsState>,
    bot_id: String,
    chat_id: i64,
) -> CmdResult<RecentChains> {
    telegram_only(&state).await?;
    bot_threads::recent(&state.ctx().db, &bot_id, chat_id).await.map_err(failed)
}

/// Add a thread from a `t.me` link, or from a pick of the recent chains / topics.
#[tauri::command]
pub async fn add_telegram_bot_thread(
    state: State<'_, SlackThreadsState>,
    link: Option<String>,
    pick: Option<Pick>,
    project_id: Option<String>,
) -> CmdResult<AddSlackThreadResult> {
    telegram_only(&state).await?;
    let target = match (link, pick) {
        (Some(l), _) => Target::Link(l),
        (None, Some(p)) => Target::Pick(p),
        (None, None) => return Err(failed(CodedError::new(crate::slack_threads::telegram::TELEGRAM_INVALID_LINK, "no link given"))),
    };
    bot_threads::add(&state, &target, project_id.as_deref()).await.map_err(failed)
}
