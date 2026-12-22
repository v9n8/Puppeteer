//! Tauri commands of the Discord bot (Settings › Channels › Discord, Threads › Add). All of them
//! need `integrations.discord` (not `integrations.slack`). The token only goes in
//! (`set_discord_bot_token`): no answer, error or log line carries it. Errors are
//! `"<code>: <fixed English detail>"`. Read only: nothing here posts to Discord.
//! Remote: not exposed (no phone action).

use crate::features;
use crate::slack_threads::discord::bot::{self, DiscordBotInfo, DiscordBotSource};
use crate::slack_threads::discord::FEATURE;
use crate::slack_threads::store::AddSlackThreadResult;
use crate::slack_threads::{CodedError, SlackThreadsState};
use serde::Serialize;
use tauri::State;

type CmdResult<T> = Result<T, String>;

async fn discord_only(state: &SlackThreadsState) -> CmdResult<()> {
    features::require(&state.ctx().db, FEATURE).await
}

/// The code only: details are fixed text, and Discord data never reaches the log.
fn failed(e: CodedError) -> String {
    tracing::info!(event = "discord_command_failed", code = %e.code);
    e.to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct ValidatedBot {
    /// The bot's name, read by the row's Validate line like a Slack team.
    pub team: String,
}

// The bodies take the state by reference so tests can call them without Tauri.

pub async fn list(state: &SlackThreadsState) -> CmdResult<Vec<DiscordBotSource>> {
    discord_only(state).await?;
    bot::list(&state.ctx().db, &state.ctx().discord).await.map_err(failed)
}

pub async fn set_token(state: &SlackThreadsState, token: &str) -> CmdResult<DiscordBotInfo> {
    discord_only(state).await?;
    bot::set(&state.ctx().db, &state.ctx().discord, token).await.map_err(failed)
}

pub async fn validate(state: &SlackThreadsState, id: &str) -> CmdResult<ValidatedBot> {
    discord_only(state).await?;
    let team = bot::validate(&state.ctx().db, &state.ctx().discord, id).await.map_err(failed)?;
    Ok(ValidatedBot { team })
}

pub async fn delete(state: &SlackThreadsState, id: &str) -> CmdResult<()> {
    discord_only(state).await?;
    bot::delete(&state.ctx().db, &state.ctx().discord, id).await.map_err(failed)
}

pub async fn add_thread(state: &SlackThreadsState, url: &str, project_id: Option<&str>) -> CmdResult<AddSlackThreadResult> {
    discord_only(state).await?;
    bot::add_thread(state, url, project_id).await.map_err(failed)
}

#[tauri::command]
pub async fn list_discord_bots(state: State<'_, SlackThreadsState>) -> CmdResult<Vec<DiscordBotSource>> {
    list(&state).await
}

#[tauri::command]
pub async fn set_discord_bot_token(state: State<'_, SlackThreadsState>, token: String) -> CmdResult<DiscordBotInfo> {
    set_token(&state, &token).await
}

#[tauri::command]
pub async fn validate_discord_bot(state: State<'_, SlackThreadsState>, id: String) -> CmdResult<ValidatedBot> {
    validate(&state, &id).await
}

#[tauri::command]
pub async fn delete_discord_bot(state: State<'_, SlackThreadsState>, id: String) -> CmdResult<()> {
    delete(&state, &id).await
}

/// Add a thread from a Discord thread or message link.
#[tauri::command]
pub async fn add_discord_thread(
    state: State<'_, SlackThreadsState>,
    url: String,
    project_id: Option<String>,
) -> CmdResult<AddSlackThreadResult> {
    add_thread(&state, &url, project_id.as_deref()).await
}
