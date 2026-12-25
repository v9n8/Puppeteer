//! Tauri commands of the Threads window (SRS §10.2). Errors are
//! `"<code>: <detail>"` strings. Commands on stored threads (list, get, rename,
//! …) run while one of the source props is on and only see rows of enabled
//! sources (`sources::require_shared` / `require_visible`), as do refresh and
//! re-translate; Slack-only commands (add by link, reply, token checks) need
//! `integrations.slack`.

use crate::commands::translate::{submit_prompt, TranslateState, TurnEvent};
use crate::db::Db;
use crate::slack_threads::open_file;
use crate::slack_threads::run_links::{self, LinkRunResult, SlackThreadRunLink};
use crate::slack_threads::store::{
    self, AddSlackThreadResult, SlackThreadSummary, SlackThreadView,
};
use crate::slack_threads::channel_info::{self, SlackChannelCheck, SlackChannelSource};
use crate::slack_threads::dm_scopes::{self, DmScopeResult};
use crate::slack_threads::token::{self, SlackTokenStatus};
use crate::slack_threads::translate::build_reply_prompt;
use crate::slack_threads::sources;
use crate::slack_threads::{CodedError, SlackThreadsState, MAX_REPLY_CHARS};
use std::time::Duration;
use tauri::{AppHandle, State};

const REPLY_TRANSLATE_TIMEOUT: Duration = Duration::from_secs(90);

type CmdResult<T> = Result<T, String>;

fn err(e: CodedError) -> String {
    e.to_string()
}

/// Shared gate: the enabled sources.
async fn shared(state: &SlackThreadsState) -> CmdResult<Vec<&'static str>> {
    sources::require_shared(&state.ctx().db).await
}

/// Shared gate + the row `id` belongs to an enabled source (else `not_found`).
async fn shared_row(state: &SlackThreadsState, id: &str) -> CmdResult<()> {
    let on = shared(state).await?;
    sources::require_visible(&state.ctx().db, id, &on).await.map_err(err)
}

async fn slack_only(state: &SlackThreadsState) -> CmdResult<()> {
    sources::require_slack(&state.ctx().db).await
}

/// Slack gate + the row `id` belongs to an enabled source: a row of a source
/// that is off answers `not_found` here too (it cannot be refreshed, reset or
/// probed by id).
async fn slack_row(state: &SlackThreadsState, id: &str) -> CmdResult<()> {
    slack_only(state).await?;
    shared_row(state, id).await
}

/// Add a thread by link (or re-import it when it already exists).
#[tauri::command]
pub async fn add_slack_thread(
    state: State<'_, SlackThreadsState>,
    url: String,
    project_id: Option<String>,
) -> CmdResult<AddSlackThreadResult> {
    slack_only(&state).await?;
    state
        .add_thread(&url, project_id.as_deref(), None, false)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn list_slack_threads(
    state: State<'_, SlackThreadsState>,
    project_id: Option<String>,
    query: Option<String>,
) -> CmdResult<Vec<SlackThreadSummary>> {
    let on = shared(&state).await?;
    let rows = store::list(&state.ctx().db, project_id.as_deref(), query.as_deref())
        .await
        .map_err(err)?;
    Ok(sources::keep_enabled(rows, &on))
}

#[tauri::command]
pub async fn get_slack_thread(
    state: State<'_, SlackThreadsState>,
    id: String,
) -> CmdResult<SlackThreadView> {
    shared_row(&state, &id).await?;
    let ctx = state.ctx();
    store::get_view(&ctx.db, &ctx.app_data, &id)
        .await
        .map_err(err)
}

/// Open a downloaded file with the OS default app, by record id only. The
/// webview's own `openPath` is denied on Slack downloads (default.json), so
/// this is the one way to open one; an executable is refused (`risky_file`).
#[tauri::command]
pub async fn open_slack_file(state: State<'_, SlackThreadsState>, id: String) -> CmdResult<()> {
    let on = shared(&state).await?;
    let ctx = state.ctx();
    sources::require_visible_file(&ctx.db, &id, &on).await.map_err(err)?;
    let file = store::file_by_id(&ctx.db, &ctx.app_data, &id)
        .await
        .map_err(|e| err(store::internal(e)))?
        .ok_or_else(|| err(CodedError::new("not_found", "no such Slack file")))?;
    let path = open_file::open_target(&ctx.app_data, &file).map_err(err)?;
    tauri_plugin_opener::open_path(&path, None::<&str>)
        .map_err(|e| err(CodedError::new("open_failed", e.to_string())))
}

/// Refresh a thread from its source: gated by the row's own source, so a
/// Telegram thread answers `reimport_required` with Slack off.
#[tauri::command]
pub async fn refresh_slack_thread(
    state: State<'_, SlackThreadsState>,
    id: String,
) -> CmdResult<SlackThreadSummary> {
    shared_row(&state, &id).await?;
    state.refresh(&id).await.map_err(err)
}

/// Re-translate every message of the thread (and refresh it from its source;
/// an imported thread only translates again).
#[tauri::command]
pub async fn retranslate_slack_thread(
    state: State<'_, SlackThreadsState>,
    id: String,
) -> CmdResult<SlackThreadSummary> {
    shared_row(&state, &id).await?;
    state.retranslate(&id).await.map_err(err)
}

#[tauri::command]
pub async fn mark_slack_thread_seen(
    state: State<'_, SlackThreadsState>,
    id: String,
) -> CmdResult<()> {
    shared_row(&state, &id).await?;
    store::mark_seen(&state.ctx().db, &id).await.map_err(err)?;
    state.ctx().emit_changed(&id, "updated");
    Ok(())
}

#[tauri::command]
pub async fn rename_slack_thread(
    state: State<'_, SlackThreadsState>,
    id: String,
    title: String,
) -> CmdResult<SlackThreadSummary> {
    shared_row(&state, &id).await?;
    let s = store::rename(&state.ctx().db, &id, &title)
        .await
        .map_err(err)?;
    state.ctx().emit_changed(&id, "updated");
    Ok(s)
}

#[tauri::command]
pub async fn set_slack_thread_project(
    state: State<'_, SlackThreadsState>,
    id: String,
    project_id: Option<String>,
) -> CmdResult<()> {
    shared_row(&state, &id).await?;
    store::set_project(&state.ctx().db, &id, project_id.as_deref())
        .await
        .map_err(err)?;
    state.ctx().emit_changed(&id, "updated");
    Ok(())
}

#[tauri::command]
pub async fn reorder_slack_threads(
    state: State<'_, SlackThreadsState>,
    ids: Vec<String>,
) -> CmdResult<()> {
    let on = shared(&state).await?;
    let ids = sources::visible_ids(&state.ctx().db, &ids, &on).await.map_err(err)?;
    store::reorder(&state.ctx().db, &ids).await.map_err(err)?;
    for id in &ids {
        state.ctx().emit_changed(id, "updated");
    }
    Ok(())
}

/// Move threads to the Trash (`SlackThreadsState::delete`); the Trash restores or purges them.
#[tauri::command]
pub async fn delete_slack_threads(
    state: State<'_, SlackThreadsState>,
    ids: Vec<String>,
) -> CmdResult<()> {
    let on = shared(&state).await?;
    let ids = sources::visible_ids(&state.ctx().db, &ids, &on).await.map_err(err)?;
    state.delete(&ids).await.map_err(err)
}

/// Translate a reply draft (Vietnamese) into English on the popover's warm
/// translate sidecar (the Slack one may be busy with long thread jobs).
#[tauri::command]
pub async fn translate_slack_reply(
    app: AppHandle,
    db: State<'_, Db>,
    state: State<'_, TranslateState>,
    text: String,
) -> CmdResult<String> {
    sources::require_slack(db.inner()).await?;
    let text = text.trim();
    if text.is_empty() {
        return Err(err(CodedError::new("empty_reply", "reply text is empty")));
    }
    if text.chars().count() > MAX_REPLY_CHARS {
        return Err(err(CodedError::new(
            "reply_too_long",
            format!("reply exceeds {MAX_REPLY_CHARS} characters"),
        )));
    }
    let fail = |d: String| err(CodedError::new("reply_translate_failed", d));
    let prompt = build_reply_prompt(text);
    let (turn, rx) = submit_prompt(&app, &db, &state, prompt, true)
        .await
        .map_err(fail)?;
    let mut rx = rx.ok_or_else(|| fail("no result channel".into()))?;
    let wait = async {
        loop {
            match rx.recv().await {
                Some(TurnEvent::Chunk(_)) => continue,
                Some(TurnEvent::Done(t)) => return Ok(t),
                Some(TurnEvent::Error(e)) => return Err(e),
                None => return Err("translation ended unexpectedly".to_string()),
            }
        }
    };
    match tokio::time::timeout(REPLY_TRANSLATE_TIMEOUT, wait).await {
        Ok(Ok(t)) => Ok(t.trim().to_string()),
        Ok(Err(e)) => Err(fail(e)),
        Err(_) => {
            state.abandon_turn(turn).await;
            Err(fail("timeout".into()))
        }
    }
}

/// Post an (already translated) reply to the thread, then refresh it.
#[tauri::command]
pub async fn post_slack_thread_reply(
    state: State<'_, SlackThreadsState>,
    id: String,
    text: String,
) -> CmdResult<SlackThreadSummary> {
    slack_row(&state, &id).await?;
    state.post_reply(&id, &text).await.map_err(err)
}

/// Which MCP servers provide a Slack token (no network call).
#[tauri::command]
pub async fn get_slack_token_status(
    state: State<'_, SlackThreadsState>,
) -> CmdResult<SlackTokenStatus> {
    slack_only(&state).await?;
    let ctx = state.ctx();
    token::token_status(&ctx.db, &ctx.lookup)
        .await
        .map_err(|e| err(store::internal(e)))
}

/// Whether each Slack token (of a server on app-wide) can read DM threads: asks Slack
/// afresh, at most `dm_scopes::CHECK_TIMEOUT` per token. Never returns a token
/// (it only goes to Slack).
#[tauri::command]
pub async fn check_slack_dm_scopes(state: State<'_, SlackThreadsState>) -> CmdResult<Vec<DmScopeResult>> {
    slack_only(&state).await?;
    let ctx = state.ctx();
    dm_scopes::check_all(&ctx.db, &ctx.lookup, &ctx.http, &ctx.token_http, &ctx.auth_cache, dm_scopes::CHECK_TIMEOUT)
        .await
        .map_err(|e| err(store::internal(e)))
}

/// Settings › Channels: every MCP server that declares the Slack token key, with its
/// projects and the cached workspace name. No network call, never a token.
/// Remote: not exposed.
#[tauri::command]
pub async fn list_slack_channel_sources(
    state: State<'_, SlackThreadsState>,
) -> CmdResult<Vec<SlackChannelSource>> {
    slack_only(&state).await?;
    let ctx = state.ctx();
    channel_info::list(&ctx.db, &ctx.lookup, &ctx.auth_cache)
        .await
        .map_err(err)
}

/// Settings › Channels Validate: `auth.test` for MCP server `id`'s token only, at most
/// `dm_scopes::CHECK_TIMEOUT`. Never returns a token. Remote: not exposed.
#[tauri::command]
pub async fn validate_slack_channel_source(
    state: State<'_, SlackThreadsState>,
    id: String,
) -> CmdResult<SlackChannelCheck> {
    slack_only(&state).await?;
    let ctx = state.ctx();
    channel_info::validate(&ctx.db, &ctx.lookup, &ctx.http, &ctx.token_http, &ctx.auth_cache, &id, dm_scopes::CHECK_TIMEOUT)
        .await
        .map_err(err)
}

/// Link a thread to a session (idempotent). A thread without a project takes
/// the run's.
#[tauri::command]
pub async fn link_slack_thread_run(
    state: State<'_, SlackThreadsState>,
    thread_id: String,
    run_id: String,
    source: String,
) -> CmdResult<LinkRunResult> {
    shared_row(&state, &thread_id).await?;
    let r = run_links::link(&state.ctx().db, &thread_id, &run_id, &source)
        .await
        .map_err(err)?;
    if r.created || r.project_set {
        state.ctx().emit_changed(&thread_id, "updated");
    }
    Ok(r)
}

#[tauri::command]
pub async fn unlink_slack_thread_run(
    state: State<'_, SlackThreadsState>,
    thread_id: String,
    run_id: String,
) -> CmdResult<()> {
    shared_row(&state, &thread_id).await?;
    if run_links::unlink(&state.ctx().db, &thread_id, &run_id)
        .await
        .map_err(err)?
    {
        state.ctx().emit_changed(&thread_id, "updated");
    }
    Ok(())
}

/// Sessions linked to a thread (runs that still exist).
#[tauri::command]
pub async fn list_slack_thread_runs(
    state: State<'_, SlackThreadsState>,
    thread_id: String,
) -> CmdResult<Vec<SlackThreadRunLink>> {
    shared_row(&state, &thread_id).await?;
    run_links::runs_of_thread(&state.ctx().db, &thread_id)
        .await
        .map_err(err)
}

/// Threads linked to a session.
#[tauri::command]
pub async fn list_run_slack_threads(
    state: State<'_, SlackThreadsState>,
    run_id: String,
) -> CmdResult<Vec<SlackThreadSummary>> {
    let on = shared(&state).await?;
    let rows = run_links::threads_of_run(&state.ctx().db, &run_id)
        .await
        .map_err(err)?;
    Ok(sources::keep_enabled(rows, &on))
}
