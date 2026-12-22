//! Tauri commands of optional translation (DV-91): the per-thread "Translate this
//! thread" switch, "Retry failed translations" and the per-source default for new
//! threads. Shared by every source: allowed while one source prop is on, and a row
//! of an off source answers `not_found`. None is reachable from the phone
//! Controller.

use crate::commands::settings::set_setting;
use crate::db::Db;
use crate::slack_threads::sources::{self, SOURCES, TRANSLATE_DEFAULT_PREFIX};
use crate::slack_threads::store::{self, SlackThreadSummary};
use crate::slack_threads::{CodedError, JobMode, SlackThreadsState};
use serde::Serialize;
use tauri::State;

type CmdResult<T> = Result<T, String>;

fn err(e: CodedError) -> String {
    e.to_string()
}

async fn shared(state: &SlackThreadsState) -> CmdResult<Vec<&'static str>> {
    sources::require_shared(&state.ctx().db).await
}

async fn shared_row(state: &SlackThreadsState, id: &str) -> CmdResult<()> {
    let on = shared(state).await?;
    sources::require_visible(&state.ctx().db, id, &on).await.map_err(err)
}

/// Whether new threads of `source` are translated.
#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTranslateDefault {
    pub source: String,
    pub on: bool,
}

/// Switch translation of one thread. On: what is not translated yet is
/// translated without fetching the source. Off: a job in flight finishes, the
/// next one skips translation. Remote: not exposed.
#[tauri::command]
pub async fn set_slack_thread_translate(
    state: State<'_, SlackThreadsState>,
    id: String,
    on: bool,
) -> CmdResult<SlackThreadSummary> {
    shared_row(&state, &id).await?;
    set_translate(&state, &id, on).await.map_err(err)
}

/// Translate again only the messages whose translation failed (no fetch). A
/// thread with translation off or without a failed message is left as is.
/// Remote: not exposed.
#[tauri::command]
pub async fn retry_failed_translations(
    state: State<'_, SlackThreadsState>,
    id: String,
) -> CmdResult<SlackThreadSummary> {
    shared_row(&state, &id).await?;
    retry_failed(&state, &id).await.map_err(err)
}

/// The translate default of every known source. Remote: not exposed.
#[tauri::command]
pub async fn get_thread_translate_defaults(
    state: State<'_, SlackThreadsState>,
) -> CmdResult<Vec<ThreadTranslateDefault>> {
    shared(&state).await?;
    Ok(translate_defaults(&state.ctx().db).await)
}

/// Set whether new threads of `source` are translated (existing threads keep
/// their switch). Remote: not exposed.
#[tauri::command]
pub async fn set_thread_translate_default(
    state: State<'_, SlackThreadsState>,
    source: String,
    on: bool,
) -> CmdResult<()> {
    shared(&state).await?;
    set_translate_default(&state.ctx().db, &source, on)
        .await
        .map_err(err)
}

pub async fn set_translate(
    state: &SlackThreadsState,
    id: &str,
    on: bool,
) -> Result<SlackThreadSummary, CodedError> {
    let db = &state.ctx().db;
    let r = sqlx::query("UPDATE slack_threads SET translate = ? WHERE id = ?")
        .bind(on)
        .bind(id)
        .execute(db)
        .await
        .map_err(store::internal)?;
    if r.rows_affected() == 0 {
        return Err(store::not_found(id));
    }
    // On: translate what is left, or what a running fetch is storing right now
    // (it read `translate` off at its start). Off: a translate-only pass re-derives
    // the title and search text from the originals.
    if !on || state.is_running(id) || has_untranslated(db, id, false).await? {
        queue(state, id, JobMode::Translate).await?;
    }
    state.ctx().emit_changed(id, "updated");
    store::get_summary(db, id).await
}

pub async fn retry_failed(
    state: &SlackThreadsState,
    id: &str,
) -> Result<SlackThreadSummary, CodedError> {
    let db = &state.ctx().db;
    let summary = store::get_summary(db, id).await?;
    if !summary.translate || !has_untranslated(db, id, true).await? {
        return Ok(summary);
    }
    queue(state, id, JobMode::RetryFailed).await?;
    state.ctx().emit_changed(id, "updated");
    store::get_summary(db, id).await
}

pub async fn translate_defaults(db: &Db) -> Vec<ThreadTranslateDefault> {
    let mut out = Vec::with_capacity(SOURCES.len());
    for (source, _) in SOURCES {
        out.push(ThreadTranslateDefault {
            source: source.to_string(),
            on: sources::translate_default(db, source).await,
        });
    }
    out
}

pub async fn set_translate_default(db: &Db, source: &str, on: bool) -> Result<(), CodedError> {
    if sources::prop_of(source).is_none() {
        return Err(CodedError::new(
            "invalid_source",
            format!("unknown thread source: {source}"),
        ));
    }
    let key = format!("{TRANSLATE_DEFAULT_PREFIX}{source}");
    set_setting(db, &key, if on { "true" } else { "false" })
        .await
        .map_err(|e| CodedError::new("internal", e))
}

/// `only_errors`: messages whose translation failed; else also the ones not
/// translated yet.
async fn has_untranslated(db: &Db, id: &str, only_errors: bool) -> Result<bool, CodedError> {
    let sql = if only_errors {
        "SELECT EXISTS(SELECT 1 FROM slack_messages WHERE thread_id = ? \
         AND translate_status = 'error')"
    } else {
        "SELECT EXISTS(SELECT 1 FROM slack_messages WHERE thread_id = ? \
         AND translate_status IN ('pending', 'error'))"
    };
    sqlx::query_scalar::<_, bool>(sql)
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(store::internal)
}

/// Queue a translate-only job (a job in flight gets one re-run). A fetch error
/// stays shown: the job does not fetch the source again.
async fn queue(state: &SlackThreadsState, id: &str, mode: JobMode) -> Result<(), CodedError> {
    if !state.is_running(id) {
        store::request_translate_only(&state.ctx().db, id)
            .await
            .map_err(store::internal)?;
    }
    state.enqueue_mode(id, false, mode);
    Ok(())
}
