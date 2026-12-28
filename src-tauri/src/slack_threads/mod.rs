//! Slack Thread Translate: threads are added by link, fetched from the Slack
//! Web API, stored per message (original + Vietnamese) in the `slack_*`
//! tables and translated by a dedicated warm sidecar.
//!
//! - `link`: link parsing (pure)
//! - `token`: token lookup / workspace matching / scopes
//! - `api`: Slack Web API client
//! - `mrkdwn`: placeholder protection, plain text, prompt text (pure)
//! - `translate`: batching + prompt + output parsing, `run_translation`
//! - `files`: file downloads + avatar cache
//! - `file_safety`: risky-extension check + macOS quarantine
//! - `store`: SQL for the commands
//! - `run_links`: thread ↔ session (run) links
//! - `sources`: thread sources, their props / gates, translate defaults
//! - `fetched`: source-neutral fetched thread + `LateSteps`
//! - `slack_fetch`: the Slack source of a job (every Slack call of a refresh)
//! - `telegram`: Telegram Desktop export import (the Telegram source of a job)
//! - `discord`: Discord threads through a read-only bot (the Discord source of a job)
//! - `untrusted`: text written by others → escaped mrkdwn (non-Slack sources)
//! - `job` (+ `job_store`, `job_translate`): one fetch + translate job, the
//!   only writer of a fetched thread
//!
//! A background worker (≤ 2 jobs in parallel, 1 per thread) drains an
//! in-memory queue; the DB is the source of truth, so `startup_recover`
//! re-queues unfinished threads after a restart.
//!
//! [`FEATURE`] off: no job runs for Slack rows (they stay `pending`), the
//! Slack-only commands and the Inbox API route refuse; turning it back on
//! resumes the queue. Commands on stored threads stay open while another
//! source prop is on (`sources`), showing only rows of enabled sources.

pub mod api;
pub mod channel_info;
pub mod discord;
pub mod dm;
pub mod dm_scopes;
pub mod fetched;
pub mod file_safety;
pub mod files;
pub mod job;
mod job_store;
mod job_translate;
pub use job_translate::JobMode;
pub mod link;
pub mod mrkdwn;
pub mod open_file;
pub mod run_links;
pub mod slack_fetch;
pub mod sources;
pub mod store;
pub mod telegram;
pub mod token;
pub mod translate;
pub mod untrusted;

use crate::commands::translate::{TranslateState, TurnEvent};
use crate::db::Db;
use crate::features::{self, apply::Change};
use api::HttpConfig;
use async_trait::async_trait;
use futures_util::FutureExt;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store::{AddSlackThreadResult, SlackThreadSummary};
use tauri::{AppHandle, Emitter, Manager};
use token::{AuthCache, SecretLookup};
use tokio::sync::{Notify, Semaphore};
use translate::{EngineError, TranslateEngine};

/// The feature switch every Slack command, job and API route follows.
pub const FEATURE: &str = "integrations.slack";

pub const CHANGED_EVENT: &str = "slack-threads://changed";
pub const PROGRESS_EVENT: &str = "slack-threads://progress";
/// Emitted when an OS notification is clicked; payload `{ id, kind: 'slack' }`.
pub const NOTIFICATION_CLICKED_EVENT: &str = "capture-notification-clicked";
/// Emitted when a thread arrives over the Inbox API; payload `{ id }`. The
/// main window opens the Slack threads window on it.
pub const API_RECEIVED_EVENT: &str = "slack-threads://api-received";

const MAX_PARALLEL_JOBS: usize = 2;
/// Error banner text after a job panicked (the panic itself is in puppeteer.log).
const PANIC_DETAIL: &str = "the job stopped unexpectedly; details are in puppeteer.log";
/// Warm translate session recycled after this many batches.
const TRANSLATE_RECYCLE_AFTER: u32 = 6;
const BATCH_TIMEOUT: Duration = Duration::from_secs(180);
/// At most 4 progress events per second per thread (phase changes and the
/// final event always go out).
const PROGRESS_MIN_GAP: Duration = Duration::from_millis(250);
/// `fetch_error_code`s retried automatically at startup.
const TRANSIENT_CODES: [&str; 6] = [
    "no_token",
    token::OFF_FOR_PROJECT,
    "no_token_for_workspace",
    "invalid_auth",
    "network",
    "rate_limited",
];

/// Longest reply accepted by `post_reply` (Slack truncates `text` at 40k).
pub const MAX_REPLY_CHARS: usize = 8_000;

/// `chat.postMessage` failures as coded errors.
fn post_error(e: api::SlackError) -> CodedError {
    use api::SlackError;
    match e {
        SlackError::Api { code, needed } => match code.as_str() {
            "missing_scope" => CodedError::new(
                "post_missing_scope",
                needed.unwrap_or_else(|| "chat:write".into()),
            ),
            "not_in_channel" | "channel_not_found" | "is_archived" | "thread_not_found"
            | "restricted_action" | "msg_too_long" | "rate_limited" => {
                CodedError::new(code.clone(), code)
            }
            _ => token::auth_error(SlackError::Api { code, needed }),
        },
        // The request may have reached Slack: never retried automatically.
        SlackError::Network(d) => CodedError::new("post_network", d),
        other => token::auth_error(other),
    }
}

/// Error carried to the FE / API as `"<code>: <detail>"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodedError {
    pub code: String,
    pub detail: String,
}

impl CodedError {
    pub fn new(code: impl Into<String>, detail: impl Into<String>) -> Self {
        CodedError {
            code: code.into(),
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for CodedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl From<CodedError> for String {
    fn from(e: CodedError) -> Self {
        e.to_string()
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlackThreadProgress {
    pub id: String,
    pub status: String,
    /// queued | auth | messages | users | files | translate | done
    pub phase: String,
    pub done: usize,
    pub total: Option<usize>,
    pub error_code: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ChangedPayload<'a> {
    id: &'a str,
    action: &'a str,
}

/// `changed` for every thread (empty id) from code without a `SlackCtx` —
/// e.g. a run delete dropped session links. Listeners reload the list and
/// the open thread.
pub fn emit_all_changed(app: &AppHandle) {
    let _ = app.emit(
        CHANGED_EVENT,
        ChangedPayload {
            id: "",
            action: "updated",
        },
    );
}

/// Outbound notifications (Tauri events / OS notification); a no-op double in
/// tests.
pub trait SlackEvents: Send + Sync {
    fn changed(&self, id: &str, action: &str);
    fn progress(&self, p: &SlackThreadProgress);
    /// A thread was added / re-requested over the Inbox API.
    fn api_thread_received(&self, id: &str);
    /// An Inbox-API job ended (`ready` or `error`).
    fn api_job_finished(&self, id: &str, title: &str, ready: bool);
    /// A thread went to the Trash or came back from it (re-added).
    fn trash_changed(&self) {}
}

/// Real events: Tauri emits + clickable OS notification.
pub struct AppEvents {
    pub app: AppHandle,
}

#[derive(Clone, Serialize)]
struct ApiReceived<'a> {
    id: &'a str,
}

#[derive(Clone, Serialize)]
struct NotificationClick {
    id: String,
    kind: &'static str,
}

impl SlackEvents for AppEvents {
    fn changed(&self, id: &str, action: &str) {
        let _ = self.app.emit(CHANGED_EVENT, ChangedPayload { id, action });
    }

    fn progress(&self, p: &SlackThreadProgress) {
        let _ = self.app.emit(PROGRESS_EVENT, p);
    }

    fn api_thread_received(&self, id: &str) {
        let _ = self.app.emit(API_RECEIVED_EVENT, ApiReceived { id });
    }

    fn trash_changed(&self) {
        crate::commands::trash::emit_changed(&self.app);
    }

    fn api_job_finished(&self, id: &str, title: &str, ready: bool) {
        let body = if ready {
            format!("Đã dịch xong thread Slack: {title}")
        } else {
            format!("Không lấy được thread Slack: {title}")
        };
        let id = id.to_string();
        crate::commands::notifications::show_clickable(
            self.app.clone(),
            "Puppeteer".to_string(),
            body,
            "slack thread notification",
            move |app| {
                let _ = app.emit(
                    NOTIFICATION_CLICKED_EVENT,
                    NotificationClick { id, kind: "slack" },
                );
            },
        );
    }
}

/// The dedicated warm translation sidecar for Slack threads (separate from the
/// popover / `/v1/translate` one so long jobs never block them).
#[derive(Clone)]
pub struct SlackTranslateState(pub TranslateState);

impl Default for SlackTranslateState {
    fn default() -> Self {
        SlackTranslateState(
            TranslateState::default()
                .with_recycle_after(TRANSLATE_RECYCLE_AFTER)
                .silent()
                .tracked_as(crate::procs::ProcKind::SlackTranslate),
        )
    }
}

/// Engine errors reach the DB / API in English (§8.3): known UI messages are
/// mapped; anything else that is not plain ASCII (another localized message)
/// becomes a generic English one.
fn english_engine_error(msg: &str) -> String {
    use crate::commands::translate as t;
    let ascii_or = |s: &str, fallback: &str| {
        if s.is_ascii() {
            s.to_string()
        } else {
            fallback.to_string()
        }
    };
    match msg {
        t::ERR_SESSION_ENDED => "translation ended unexpectedly".into(),
        t::ERR_EMPTY_RESULT => "empty translation".into(),
        t::ERR_FAILED => "translation failed".into(),
        t::ERR_NOTHING_TO_TRANSLATE => "nothing to translate".into(),
        _ => match msg.strip_prefix(t::ERR_SEND_PREFIX) {
            Some(d) => format!("failed to send the request: {}", ascii_or(d, "write error")),
            None => ascii_or(msg, "translation engine error"),
        },
    }
}

/// `TranslateEngine` over `SlackTranslateState` (`translate::submit_prompt`).
pub struct SidecarEngine {
    pub app: AppHandle,
    pub db: Db,
    pub state: SlackTranslateState,
}

#[async_trait]
impl TranslateEngine for SidecarEngine {
    async fn style_instruction(&self) -> String {
        let style = crate::commands::translate::load_style(&self.db)
            .await
            .unwrap_or_default();
        crate::commands::translate::style_instruction(&style).to_string()
    }

    async fn translate(&self, prompt: String) -> Result<String, EngineError> {
        use crate::commands::translate::submit_prompt;
        let (app, db, state) = (self.app.clone(), self.db.clone(), self.state.0.clone());
        // Detached so the turn is never cancelled between enqueue and write.
        let (turn, rx) =
            tokio::spawn(async move { submit_prompt(&app, &db, &state, prompt, true).await })
                .await
                .map_err(|e| EngineError::Unavailable(e.to_string()))?
                .map_err(|e| EngineError::Unavailable(english_engine_error(&e)))?;
        let mut rx = rx.ok_or_else(|| EngineError::Unavailable("no result channel".into()))?;
        let wait = async {
            loop {
                match rx.recv().await {
                    Some(TurnEvent::Chunk(_)) => continue,
                    Some(TurnEvent::Done(text)) => return Ok(text),
                    Some(TurnEvent::Error(e)) => {
                        return Err(EngineError::Failed(english_engine_error(&e)))
                    }
                    None => {
                        return Err(EngineError::Failed("translation ended unexpectedly".into()))
                    }
                }
            }
        };
        match tokio::time::timeout(BATCH_TIMEOUT, wait).await {
            Ok(r) => r,
            Err(_) => {
                self.state.0.abandon_turn(turn).await;
                Err(EngineError::Failed("timeout".into()))
            }
        }
    }
}

/// Everything a job needs (cheap to clone).
#[derive(Clone)]
pub struct SlackCtx {
    pub db: Db,
    pub app_data: PathBuf,
    pub events: Arc<dyn SlackEvents>,
    pub lookup: SecretLookup,
    pub http: Arc<HttpConfig>,
    pub token_http: reqwest::Client,
    pub public_http: reqwest::Client,
    pub engine: Arc<dyn TranslateEngine>,
    pub auth_cache: AuthCache,
    /// Threads an import handed over for the next job of a row.
    pub imports: fetched::ImportInbox,
    pub discord: discord::DiscordDeps,
    last_progress: Arc<Mutex<ProgressMemo>>,
}

/// Per thread: time, phase and status of the last emitted progress event.
type ProgressMemo = HashMap<String, (Instant, String, String)>;

impl SlackCtx {
    pub fn new(
        db: Db,
        app_data: PathBuf,
        events: Arc<dyn SlackEvents>,
        lookup: SecretLookup,
        http: HttpConfig,
        engine: Arc<dyn TranslateEngine>,
    ) -> Self {
        let http = Arc::new(http);
        SlackCtx {
            token_http: http.token_client(),
            public_http: http.public_client(),
            db,
            app_data,
            events,
            lookup,
            http,
            engine,
            auth_cache: AuthCache::default(),
            imports: fetched::ImportInbox::default(),
            discord: discord::DiscordDeps::default(),
            last_progress: Arc::default(),
        }
    }

    pub fn emit_changed(&self, id: &str, action: &str) {
        self.events.changed(id, action);
    }

    /// Throttled progress (≤ 4/s/thread); phase/status changes, the `done`
    /// phase and errors are never dropped.
    pub fn emit_progress(&self, p: SlackThreadProgress) {
        let terminal = p.phase == "done" || p.status == "error";
        let complete = p.total.is_some_and(|t| p.done >= t);
        if let Ok(mut last) = self.last_progress.lock() {
            let now = Instant::now();
            let send = match last.get(&p.id) {
                Some((at, phase, status)) => {
                    terminal
                        || complete
                        || *phase != p.phase
                        || *status != p.status
                        || now.duration_since(*at) >= PROGRESS_MIN_GAP
                }
                None => true,
            };
            if !send {
                return;
            }
            if terminal {
                last.remove(&p.id);
            } else {
                last.insert(p.id.clone(), (now, p.phase.clone(), p.status.clone()));
            }
        }
        self.events.progress(&p);
    }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<String>,
    /// Queued / running ids that came from the Inbox API (notify at the end).
    from_api: HashSet<String>,
    running: HashSet<String>,
    /// Re-run requested while running (value: requested via the API).
    rerun: HashMap<String, bool>,
    /// Mode of the next job of an id when it is not [`JobMode::Full`]
    /// (requests merge into the larger mode).
    modes: HashMap<String, JobMode>,
    /// Mode of a popped job until `run_one` reads it (a request that comes in
    /// meanwhile stays in `modes` for the re-run).
    started: HashMap<String, JobMode>,
}

/// Job queue + worker + the operations shared by commands and the Inbox API.
#[derive(Clone)]
pub struct SlackThreadsState {
    ctx: SlackCtx,
    queue: Arc<Mutex<Queue>>,
    notify: Arc<Notify>,
}

impl SlackThreadsState {
    pub fn new(ctx: SlackCtx) -> Self {
        SlackThreadsState {
            ctx,
            queue: Arc::default(),
            notify: Arc::new(Notify::new()),
        }
    }

    /// The real app wiring.
    pub fn for_app(
        app: &AppHandle,
        db: Db,
        app_data: PathBuf,
        translate: SlackTranslateState,
    ) -> Self {
        let engine = Arc::new(SidecarEngine {
            app: app.clone(),
            db: db.clone(),
            state: translate,
        });
        SlackThreadsState::new(SlackCtx::new(
            db,
            app_data,
            Arc::new(AppEvents { app: app.clone() }),
            token::keychain_lookup(),
            HttpConfig::default(),
            engine,
        ))
    }

    pub fn ctx(&self) -> &SlackCtx {
        &self.ctx
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.queue.lock().is_ok_and(|q| q.running.contains(id))
    }

    /// Queue a job, or flag one re-run if a job for `id` is in flight.
    pub fn enqueue(&self, id: &str, from_api: bool) {
        self.enqueue_mode(id, from_api, JobMode::Full);
    }

    /// [`Self::enqueue`] for a job in `mode`, merged with a request already
    /// waiting for `id` (the larger mode wins).
    pub fn enqueue_mode(&self, id: &str, from_api: bool, mode: JobMode) {
        if let Ok(mut q) = self.queue.lock() {
            let merged = q.modes.get(id).map_or(mode, |m| (*m).max(mode));
            q.modes.insert(id.to_string(), merged);
            if q.running.contains(id) {
                let api = q.rerun.get(id).copied().unwrap_or(false) || from_api;
                q.rerun.insert(id.to_string(), api);
            } else if !q.pending.iter().any(|x| x == id) {
                q.pending.push_back(id.to_string());
            }
            if from_api {
                q.from_api.insert(id.to_string());
            }
        }
        self.notify.notify_one();
    }

    fn pop(&self) -> Option<(String, bool)> {
        let mut q = self.queue.lock().ok()?;
        let id = q.pending.pop_front()?;
        q.running.insert(id.clone());
        if let Some(mode) = q.modes.remove(&id) {
            q.started.insert(id.clone(), mode);
        }
        let api = q.from_api.remove(&id);
        Some((id, api))
    }

    /// Spawn the worker loop (call once, inside the async runtime).
    pub fn start_worker(&self) {
        let st = self.clone();
        tokio::spawn(async move {
            let slots = Arc::new(Semaphore::new(MAX_PARALLEL_JOBS));
            loop {
                let Ok(permit) = slots.clone().acquire_owned().await else {
                    return;
                };
                let (id, from_api) = loop {
                    if let Some(next) = st.pop() {
                        break next;
                    }
                    st.notify.notified().await;
                };
                let st = st.clone();
                tokio::spawn(async move {
                    st.run_guarded(&id, st.run_one(&id, from_api)).await;
                    drop(permit);
                });
            }
        });
    }

    /// Await `job` (`id`'s [`Self::run_one`]). A panic in it would leave `id`
    /// in `running`, where every later request only flags a re-run: the row
    /// ends as an `internal` error instead.
    async fn run_guarded(&self, id: &str, job: impl std::future::Future<Output = ()>) {
        if AssertUnwindSafe(job).catch_unwind().await.is_err() {
            self.after_panic(id).await;
        }
    }

    /// Forget `id`'s queue state (a re-run asked for meanwhile is dropped; the
    /// next Refresh / poll queues it) and show the row as failed.
    async fn after_panic(&self, id: &str) {
        tracing::warn!(event = "slack_job_panicked", id = %id);
        if let Ok(mut q) = self.queue.lock() {
            q.running.remove(id);
            q.rerun.remove(id);
            q.modes.remove(id);
            q.started.remove(id);
            q.from_api.remove(id);
        }
        let r = sqlx::query(
            "UPDATE slack_threads SET fetch_status = 'error', fetch_error_code = 'internal', \
             fetch_error = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(PANIC_DETAIL)
        .bind(id)
        .execute(&self.ctx.db)
        .await;
        match r {
            Ok(r) if r.rows_affected() > 0 => {
                self.ctx.emit_changed(id, "updated");
                self.ctx.emit_progress(SlackThreadProgress {
                    id: id.to_string(),
                    status: "error".into(),
                    phase: "done".into(),
                    done: 0,
                    total: None,
                    error_code: Some("internal".into()),
                    error: Some(PANIC_DETAIL.into()),
                });
            }
            Ok(_) => {} // The row is gone: nothing to show.
            Err(e) => tracing::warn!(event = "slack_job_panic_status_failed", id = %id, error = %e),
        }
    }

    /// Run one job and handle its follow-ups (notification, merge, re-run).
    pub async fn run_one(&self, id: &str, from_api: bool) {
        let mode = self
            .queue
            .lock()
            .ok()
            .and_then(|mut q| q.started.remove(id).or_else(|| q.modes.remove(id)))
            .unwrap_or(JobMode::Full);
        // The row's source switched off after it was queued: no network call;
        // the row stays `pending` for `resume`.
        if !self.source_on(id).await {
            if let Ok(mut q) = self.queue.lock() {
                q.running.remove(id);
                q.rerun.remove(id);
                // Kept for `resume`, so the row runs in the mode it was asked for.
                let kept = q.modes.get(id).map_or(mode, |m| (*m).max(mode));
                q.modes.insert(id.to_string(), kept);
            }
            return;
        }
        let end = job::run_job_mode(&self.ctx, id, mode).await;
        match &end {
            job::JobEnd::Finished { ready, title } if from_api => {
                self.ctx.events.api_job_finished(id, title, *ready);
            }
            _ => {}
        }
        let rerun = self.queue.lock().ok().and_then(|mut q| {
            q.running.remove(id);
            if !matches!(end, job::JobEnd::Finished { .. }) {
                // The row is gone: a mode asked for meanwhile has nothing to run.
                q.modes.remove(id);
            }
            q.rerun.remove(id)
        });
        if let job::JobEnd::MergedInto(other) = &end {
            if self.is_running(other) {
                // A job is already on the kept row: only flag one re-run (§6.1).
                self.enqueue(other, from_api);
            } else if let Ok(n) =
                store::set_requested_status(&self.ctx.db, other, "pending", None).await
            {
                // n == 0: the kept row vanished too, nothing to run.
                if n > 0 {
                    self.ctx.emit_changed(other, "updated");
                    self.enqueue(other, from_api);
                }
            }
        }
        if let (Some(api), job::JobEnd::Finished { .. }) = (rerun, &end) {
            let full = self.queue.lock().is_ok_and(|q| q.modes.get(id) == Some(&JobMode::Full));
            let requested = if full {
                store::set_requested_status(&self.ctx.db, id, "pending", None).await
            } else {
                // Translate-only re-run: a fetch error of the job that just ended stays.
                store::request_translate_only(&self.ctx.db, id).await
            };
            if let Ok(n) = requested {
                if n > 0 {
                    self.ctx.emit_changed(id, "updated");
                    // The mode requested while it ran is still in `modes`.
                    self.enqueue_mode(id, api, JobMode::RetryFailed);
                }
            }
        }
    }

    /// Whether the prop of `id`'s source is on (a source this build does not
    /// know is off). A row that is gone counts as Slack: its job just ends.
    async fn source_on(&self, id: &str) -> bool {
        let source: Option<String> =
            sqlx::query_scalar("SELECT source FROM slack_threads WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.ctx.db)
                .await
                .ok()
                .flatten();
        match sources::prop_of(source.as_deref().unwrap_or("slack")) {
            Some(prop) => features::is_on(&self.ctx.db, prop).await,
            None => false,
        }
    }

    /// After a restart: unfinished rows back to `pending`, legacy / transient
    /// errors retried, merged-away legacy dirs removed, then [`Self::resume`].
    pub async fn startup_recover(&self) {
        let db = &self.ctx.db;
        if let Err(e) = sqlx::query(
            "UPDATE slack_threads SET fetch_status = 'pending' \
             WHERE fetch_status IN ('fetching', 'translating')",
        )
        .execute(db)
        .await
        {
            tracing::warn!(event = "slack_recover_unfinished_reset_failed", error = %e);
        }
        let codes = TRANSIENT_CODES.map(|c| format!("'{c}'")).join(", ");
        if let Err(e) = sqlx::query(&format!(
            "UPDATE slack_threads SET fetch_status = 'pending' WHERE fetch_status = 'error' \
             AND (legacy = 1 OR fetch_error_code IN ({codes}))"
        ))
        .execute(db)
        .await
        {
            tracing::warn!(event = "slack_recover_error_retry_failed", error = %e);
        }
        let orphans: Vec<String> = sqlx::query_scalar("SELECT id FROM slack_legacy_orphans")
            .fetch_all(db)
            .await
            .unwrap_or_default();
        for id in orphans {
            store::remove_thread_dir(&self.ctx.app_data, &id);
            if let Err(e) = sqlx::query("DELETE FROM slack_legacy_orphans WHERE id = ?")
                .bind(&id)
                .execute(db)
                .await
            {
                tracing::warn!(event = "slack_recover_orphan_delete_failed", id = %id, error = %e);
            }
        }
        self.resume().await;
    }

    /// Queue every `pending` row whose source is switched on now.
    pub async fn resume(&self) {
        let Ok(on) = sources::enabled_sources(&self.ctx.db).await else {
            return;
        };
        if on.is_empty() {
            return;
        }
        let rows: Vec<(String, String, String, bool)> = sqlx::query_as(
            &format!(
                "SELECT id, source, fetch_status, {} FROM slack_threads \
                 WHERE fetch_status IN ('pending', 'error') AND deleted_at IS NULL \
                 ORDER BY position ASC, updated_at DESC",
                telegram::source::STORED
            ),
        )
        .fetch_all(&self.ctx.db)
        .await
        .unwrap_or_default();
        for (id, source, status, stored) in rows {
            if !on.contains(&source.as_str()) {
                continue;
            }
            // A job dropped while its source was off keeps its mode; an `error`
            // row only runs again for the translate pass it was asked for.
            let kept = self.queue.lock().ok().and_then(|q| q.modes.get(&id).copied());
            match (status.as_str(), kept) {
                ("pending", mode) => {
                    let mode = mode.unwrap_or_else(|| telegram::source::resume_mode(&source, stored));
                    self.enqueue_mode(&id, false, mode)
                }
                (_, Some(mode)) if mode != JobMode::Full => self.enqueue_mode(&id, false, mode),
                _ => {}
            }
        }
    }

    /// Add (or re-import) a thread by link. `title` only comes from the API.
    pub async fn add_thread(
        &self,
        url: &str,
        project_id: Option<&str>,
        title: Option<&str>,
        from_api: bool,
    ) -> Result<AddSlackThreadResult, CodedError> {
        let link = link::parse_thread_link_any(url)?;
        let title = title.map(store::validate_title).transpose()?;
        let project_id = project_id.map(str::trim).filter(|p| !p.is_empty());
        if let Some(pid) = project_id {
            store::check_project(&self.ctx.db, pid).await?;
        }
        // A re-added thread keeps a project it already has (`store::add_or_requeue`), so the
        // DM and token gates read the project the row ends up with.
        let existing = store::find_by_key(&self.ctx.db, &link.channel_id, &link.thread_ts, None)
            .await
            .map_err(store::internal)?;
        let kept = match existing {
            Some(id) => store::get_summary(&self.ctx.db, &id).await?.project_id,
            // A row in the Trash with this key comes back with its project.
            None => store::trashed_by_key(&self.ctx.db, &link.channel_id, &link.thread_ts)
                .await
                .map_err(store::internal)?
                .and_then(|(_, project)| project),
        };
        let gate_project = kept.as_deref().or(project_id);
        if link.is_dm() {
            dm::check(&self.ctx.db, gate_project).await?;
        }
        let found = token::sources(&self.ctx.db, &self.ctx.lookup, gate_project)
            .await
            .map_err(store::internal)?;
        let missing_token = match found.is_empty() {
            true => Some(
                token::missing_token_code(&self.ctx.db, &self.ctx.lookup, gate_project)
                    .await
                    .map_err(store::internal)?,
            ),
            false => None,
        };
        let is_running = |id: &str| self.is_running(id);
        let out = store::add_or_requeue(
            &self.ctx.db,
            "slack",
            &link,
            project_id,
            title.as_deref(),
            missing_token,
            &is_running,
        )
        .await?;
        if out.enqueue {
            self.enqueue(&out.result.id, from_api);
        }
        if out.result.revived {
            self.ctx.events.trash_changed();
        }
        let action = if out.result.status == "created" {
            "created"
        } else {
            "updated"
        };
        self.ctx.emit_changed(&out.result.id, action);
        if from_api {
            self.ctx.events.api_thread_received(&out.result.id);
        }
        Ok(out.result)
    }

    /// Manual refresh: `pending` + queue (or one re-run if in flight).
    pub async fn refresh(&self, id: &str) -> Result<SlackThreadSummary, CodedError> {
        let summary = store::get_summary(&self.ctx.db, id).await?;
        telegram::source::refresh_gate(&summary)?;
        if summary.legacy
            && summary
                .thread_url
                .as_deref()
                .is_none_or(|u| link::parse_thread_link_any(u).is_err())
        {
            return Err(CodedError::new(
                "legacy_no_url",
                "legacy snapshot has no parsable Slack thread_url",
            ));
        }
        if !self.is_running(id) {
            store::set_requested_status(&self.ctx.db, id, "pending", None)
                .await
                .map_err(store::internal)?;
        }
        self.enqueue(id, false);
        self.ctx.emit_changed(id, "updated");
        store::get_summary(&self.ctx.db, id).await
    }

    /// Re-translate the whole thread: every message back to `pending`, then a
    /// normal refresh (a job in flight gets one re-run). A thread that cannot be
    /// refreshed (an import) gets a translate-only pass instead; this is decided
    /// before the reset, so a refused refresh never leaves it half reset.
    pub async fn retranslate(&self, id: &str) -> Result<SlackThreadSummary, CodedError> {
        let db = &self.ctx.db;
        let refreshable = telegram::source::refresh_gate(&store::get_summary(db, id).await?).is_ok();
        store::reset_translations(db, id).await.map_err(store::internal)?;
        if refreshable {
            return self.refresh(id).await;
        }
        if !self.is_running(id) {
            store::request_translate_only(db, id).await.map_err(store::internal)?;
        }
        self.enqueue_mode(id, false, JobMode::Translate);
        self.ctx.emit_changed(id, "updated");
        store::get_summary(db, id).await
    }

    /// Post `text` as a reply in the thread (as the token's user), then refresh
    /// the thread so the new message shows up.
    pub async fn post_reply(&self, id: &str, text: &str) -> Result<SlackThreadSummary, CodedError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(CodedError::new("empty_reply", "reply text is empty"));
        }
        if text.chars().count() > MAX_REPLY_CHARS {
            return Err(CodedError::new(
                "reply_too_long",
                format!("reply exceeds {MAX_REPLY_CHARS} characters"),
            ));
        }
        let summary = store::get_summary(&self.ctx.db, id).await?;
        sources::check_reply(&summary.source)?;
        let link = summary
            .thread_url
            .as_deref()
            .and_then(|u| link::parse_thread_link_any(u).ok())
            .ok_or_else(|| {
                CodedError::new("invalid_link", "thread has no parsable Slack thread_url")
            })?;
        let found = token::sources(&self.ctx.db, &self.ctx.lookup, summary.project_id.as_deref())
            .await
            .map_err(store::internal)?;
        if found.is_empty() {
            let code = token::missing_token_code(&self.ctx.db, &self.ctx.lookup, summary.project_id.as_deref())
                .await
                .map_err(store::internal)?;
            return Err(CodedError::new(code, token::missing_token_detail(code)));
        }
        let (client, _) = token::resolve(
            &found,
            &link.host,
            &self.ctx.http,
            &self.ctx.token_http,
            &self.ctx.auth_cache,
        )
        .await?;
        // A fetched thread knows its root ts even when the link was a reply.
        let thread_ts = summary.thread_ts.as_deref().unwrap_or(&link.thread_ts);
        client
            .post_thread_reply(&link.channel_id, thread_ts, text)
            .await
            .map_err(post_error)?;
        self.refresh(id).await
    }

    /// Drops `ids` from the job queue and the import inbox.
    pub fn forget(&self, ids: &[String]) {
        if let Ok(mut q) = self.queue.lock() {
            q.pending.retain(|x| !ids.contains(x));
            for id in ids {
                q.rerun.remove(id);
                q.from_api.remove(id);
                q.modes.remove(id);
            }
        }
        self.ctx.imports.drop_ids(ids);
    }

    /// Moves threads to the Trash: messages, files, session links and the
    /// thread dir stay until a purge. A job already running for one stops at
    /// its next write (the row is filtered out).
    pub async fn delete(&self, ids: &[String]) -> Result<(), CodedError> {
        self.forget(ids);
        let mut trashed = 0;
        for id in ids {
            if crate::trash_kinds::thread::trash(&self.ctx.db, id)
                .await
                .map_err(store::internal)?
            {
                trashed += 1;
                self.ctx.emit_changed(id, "deleted");
            }
        }
        if trashed > 0 {
            self.ctx.events.trash_changed();
        }
        Ok(())
    }
}

/// `features::apply` hook: turning a source's prop back on resumes the queue.
/// Turning it off needs nothing here: `run_one` drops what is still queued.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    let same = sources::SOURCES.iter().all(|(_, prop)| {
        features::effective(change.before, prop) == features::effective(change.after, prop)
    });
    if same {
        return;
    }
    let state = app.state::<SlackThreadsState>().inner().clone();
    tauri::async_runtime::spawn(async move { state.resume().await });
}

#[cfg(test)]
pub(crate) mod tests;
