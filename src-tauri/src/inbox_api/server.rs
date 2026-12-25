//! Loopback HTTP server for the Puppeteer inbox (axum, 127.0.0.1 only): Slack
//! thread links, translation and grammar check.
//!
//! Security layers, in order: `Host` must be `127.0.0.1:<port>` /
//! `localhost:<port>` (DNS-rebinding guard); an `Origin`, when present, must be
//! a browser-extension origin; every `/v1/*` route needs the bearer token. The
//! body is only buffered after auth passes, capped at `MAX_SLACK_BODY_BYTES`
//! (`/v1/slack-threads`) / `MAX_TRANSLATE_BODY_BYTES` (`/v1/translate`,
//! `/v1/grammar`).
//!
//! The server runs only while the feature [`FEATURE`] is on (the
//! `integrations` module and its `inbox_api` prop, stored in
//! `inbox_api_enabled`); turning either off releases the port at runtime.

use super::InboxApiState;
use crate::commands::grammar;
use crate::commands::translate::{self, TranslateState, TurnEvent, MAX_INPUT_CHARS};
use crate::db::Db;
use crate::features::{self, apply::Change};
use crate::slack_threads::SlackThreadsState;
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use std::convert::Infallible;
use std::future::Future;
use std::ops::RangeInclusive;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

/// The feature switch the server follows.
pub const FEATURE: &str = "integrations.inbox_api";
/// Turning the prop on is refused while this module is off.
const MODULE: &str = "integrations";

/// Ports tried in order; the first free one wins.
pub const PORT_RANGE: RangeInclusive<u16> = 47821..=47830;
const API_VERSION: u32 = 1;
/// `X-Puppeteer-Project-Id` / `X-Puppeteer-Title` are ignored by every route but stay
/// allowed, so an old extension still sending them gets a real response (e.g.
/// 415 with a hint) instead of an opaque CORS failure.
const ALLOWED_HEADERS: &str = "Authorization, Content-Type, X-Puppeteer-Project-Id, X-Puppeteer-Title";

/// `/v1/slack-threads` request body cap.
pub const MAX_SLACK_BODY_BYTES: usize = 16 * 1024;
const SLACK_JSON_ONLY: &str = "Content-Type must be application/json ({\"url\": \"<slack thread link>\"}); zip/markdown uploads are no longer supported";

/// `/v1/translate` / `/v1/grammar` request body cap.
pub const MAX_TRANSLATE_BODY_BYTES: usize = 64 * 1024;
/// Concurrent `/v1/translate` + `/v1/grammar` requests allowed (they share the
/// warm sidecar) before answering 429.
pub const MAX_TRANSLATE_IN_FLIGHT: usize = 4;
/// JSON mode: max wait for the result. SSE mode: max gap between events.
pub const TRANSLATE_TIMEOUT: Duration = Duration::from_secs(90);
/// How long `stop_server` waits for a graceful shutdown before aborting.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// A submitted engine turn: its id, event channel and the resolved language
/// code (translation target / grammar explanation language).
pub struct SubmittedTurn {
    pub turn: u64,
    pub rx: UnboundedReceiver<TurnEvent>,
    pub target: String,
}

pub type TranslateSubmit = Result<SubmittedTurn, String>;

/// Starts an engine turn for `(text, lang)` — a translation, or a grammar
/// check (injected so tests need no `AppHandle` / sidecar).
pub type Translator = Arc<
    dyn Fn(String, Option<String>) -> Pin<Box<dyn Future<Output = TranslateSubmit> + Send>>
        + Send
        + Sync,
>;

/// Called with a turn id when a request gives up on it (timeout), so a hung
/// turn does not block the shared translation queue.
pub type AbandonTurn = Arc<dyn Fn(u64) + Send + Sync>;

#[derive(Clone)]
pub struct HttpState {
    pub db: Db,
    pub api: InboxApiState,
    pub version: String,
    /// Port this server is bound to (for the `Host` check).
    pub port: u16,
    pub translator: Translator,
    /// Grammar check of `(text, explain_lang)`; `Done` carries the raw answer.
    pub grammar: Translator,
    pub abandon: AbandonTurn,
    /// Permits for in-flight `/v1/translate` + `/v1/grammar` requests.
    pub translate_slots: Arc<Semaphore>,
    /// See `TRANSLATE_TIMEOUT` (shortened in tests).
    pub translate_timeout: Duration,
    /// Flips to `true` when the server is stopping, so long-lived translate
    /// requests (SSE streams) end instead of holding the shutdown open.
    pub shutdown: watch::Receiver<bool>,
    /// Slack thread add / re-import + job queue.
    pub slack: SlackThreadsState,
}

/// A running server: signal `shutdown`, then await / abort `task`.
pub struct ServerHandle {
    shutdown: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

/// Resolves once `rx` reads `true`; never if the sender is gone without it.
async fn stopped(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Start the server unless it is disabled or already running (startup path).
pub async fn start_server(
    app: AppHandle,
    db: Db,
    api: InboxApiState,
    translate_state: TranslateState,
    slack: SlackThreadsState,
) {
    let mut slot = api.server.lock().await;
    start_locked(&mut slot, &api, PORT_RANGE, |port, shutdown| {
        app_state(app, db, &api, translate_state, slack, port, shutdown)
    })
    .await;
}

/// Persist the on/off switch and start / stop the server accordingly. The
/// server lock is held throughout, so concurrent toggles (and the startup
/// spawn) apply in a consistent order.
pub async fn set_enabled(
    app: AppHandle,
    db: Db,
    api: InboxApiState,
    translate_state: TranslateState,
    slack: SlackThreadsState,
    enabled: bool,
) -> Result<(), String> {
    let toggle_db = db.clone();
    toggle(&api, &toggle_db, enabled, PORT_RANGE, |port, shutdown| {
        app_state(app, db, &api, translate_state, slack, port, shutdown)
    })
    .await
}

/// `features::apply` hook: open or close the port as soon as [`FEATURE`]
/// changes, including through its module.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    if features::effective(change.before, FEATURE) == features::effective(change.after, FEATURE) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let db = app.state::<Db>().inner().clone();
        let api = app.state::<InboxApiState>().inner().clone();
        let translate_state = app.state::<TranslateState>().inner().clone();
        let slack = app.state::<SlackThreadsState>().inner().clone();
        let follow_db = db.clone();
        follow(&api, &follow_db, PORT_RANGE, |port, shutdown| {
            app_state(app, db, &api, translate_state, slack, port, shutdown)
        })
        .await;
    });
}

/// `HttpState` wired to the real app: the shared translator (also used for
/// grammar checks) + Slack queue.
fn app_state(
    app: AppHandle,
    db: Db,
    api: &InboxApiState,
    translate_state: TranslateState,
    slack: SlackThreadsState,
    port: u16,
    shutdown: watch::Receiver<bool>,
) -> HttpState {
    let (translate_app, translate_db, submit_state) =
        (app.clone(), db.clone(), translate_state.clone());
    let translator: Translator = Arc::new(move |text, target_lang| {
        let (app, db, ts) = (
            translate_app.clone(),
            translate_db.clone(),
            submit_state.clone(),
        );
        Box::pin(async move {
            // Run detached: a client disconnect drops this future, and `submit`
            // must not be cancelled between enqueueing the turn and writing its
            // prompt (that would leave a ghost turn in the FIFO).
            let (turn, rx, target) = tokio::spawn(async move {
                translate::submit(&app, &db, &ts, text, target_lang, true).await
            })
            .await
            .map_err(|e| e.to_string())??;
            let rx = rx.ok_or("translation channel unavailable")?;
            Ok(SubmittedTurn { turn, rx, target })
        })
    });
    let (grammar_app, grammar_db, grammar_state) =
        (app.clone(), db.clone(), translate_state.clone());
    let grammar: Translator = Arc::new(move |text, explain_lang| {
        let (app, db, ts) = (
            grammar_app.clone(),
            grammar_db.clone(),
            grammar_state.clone(),
        );
        Box::pin(async move {
            // Detached for the same reason as the translator above.
            let (turn, rx, target) = tokio::spawn(async move {
                grammar::submit(&app, &db, &ts, text, explain_lang, true).await
            })
            .await
            .map_err(|e| e.to_string())??;
            let rx = rx.ok_or("grammar channel unavailable")?;
            Ok(SubmittedTurn { turn, rx, target })
        })
    });
    let abandon: AbandonTurn = Arc::new(move |turn| {
        let ts = translate_state.clone();
        tokio::spawn(async move { ts.abandon_turn(turn).await });
    });
    HttpState {
        db,
        api: api.clone(),
        version: app.package_info().version.to_string(),
        port,
        translator,
        grammar,
        abandon,
        translate_slots: Arc::new(Semaphore::new(MAX_TRANSLATE_IN_FLIGHT)),
        translate_timeout: TRANSLATE_TIMEOUT,
        shutdown,
        slack,
    }
}

/// Persist `enabled` and apply it, all under the server lock. Turning on is
/// refused while the `integrations` module is off, and as `database_busy` when
/// the switch cannot be read (the module may well be on).
async fn toggle<F>(
    api: &InboxApiState,
    db: &Db,
    enabled: bool,
    ports: RangeInclusive<u16>,
    make_state: F,
) -> Result<(), String>
where
    F: FnOnce(u16, watch::Receiver<bool>) -> HttpState,
{
    let mut slot = api.server.lock().await;
    if enabled {
        features::require(db, MODULE).await?;
    }
    super::save_enabled(db, enabled)
        .await
        .map_err(|e| e.to_string())?;
    apply_locked(&mut slot, api, enabled, ports, make_state).await;
    Ok(())
}

/// Start or stop the server to match [`FEATURE`] as stored now. The switch is
/// read under the server lock, so racing calls end on the latest write.
async fn follow<F>(api: &InboxApiState, db: &Db, ports: RangeInclusive<u16>, make_state: F)
where
    F: FnOnce(u16, watch::Receiver<bool>) -> HttpState,
{
    let mut slot = api.server.lock().await;
    let enabled = features::is_on(db, FEATURE).await;
    apply_locked(&mut slot, api, enabled, ports, make_state).await;
}

/// Record `enabled` and start or stop the server. Caller holds the server lock.
async fn apply_locked<F>(
    slot: &mut Option<ServerHandle>,
    api: &InboxApiState,
    enabled: bool,
    ports: RangeInclusive<u16>,
    make_state: F,
) where
    F: FnOnce(u16, watch::Receiver<bool>) -> HttpState,
{
    api.set_enabled(enabled);
    if enabled {
        start_locked(slot, api, ports, make_state).await;
    } else {
        stop_locked(slot, api).await;
    }
}

/// Bind the first free port in `ports`, record it in `InboxApiState` and serve
/// until stopped. No-op if disabled or already running (a handle whose task
/// has exited counts as stopped); leaves the state "not running" if every port
/// is taken. Caller holds the server lock.
async fn start_locked<F>(
    slot: &mut Option<ServerHandle>,
    api: &InboxApiState,
    ports: RangeInclusive<u16>,
    make_state: F,
) where
    F: FnOnce(u16, watch::Receiver<bool>) -> HttpState,
{
    if !api.enabled() {
        return;
    }
    if let Some(h) = slot.as_ref() {
        if !h.task.is_finished() {
            return;
        }
        *slot = None;
    }
    let mut bound = None;
    for port in ports {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => {
                bound = Some(listener);
                break;
            }
            Err(e) => tracing::debug!(event = "inbox_api_port_busy", port = port, error = %e),
        }
    }
    let Some((listener, port)) = bound.and_then(|l| {
        let port = l.local_addr().ok()?.port();
        Some((l, port))
    }) else {
        tracing::error!(event = "inbox_api_no_free_port");
        api.set_port(None);
        return;
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let state = make_state(port, shutdown_rx.clone());
    api.set_port(Some(port));
    tracing::info!(event = "inbox_api_listening", port = port);
    let serve_api = api.clone();
    let task = tokio::spawn(async move {
        let result = axum::serve(listener, router(state))
            .with_graceful_shutdown(stopped(shutdown_rx.clone()))
            .await;
        if let Err(e) = result {
            tracing::error!(event = "inbox_api_serve_failed", error = %e);
        }
        // An unexpected exit clears the port; a requested stop is handled by
        // `stop_locked` (a restart may already own a new port by now).
        if !*shutdown_rx.borrow() {
            serve_api.set_port(None);
        }
    });
    *slot = Some(ServerHandle {
        shutdown: shutdown_tx,
        task,
    });
}

/// Stop the server and release its port. Waits up to `SHUTDOWN_GRACE` for
/// open connections to finish, then aborts. No-op when not running. Caller
/// holds the server lock.
async fn stop_locked(slot: &mut Option<ServerHandle>, api: &InboxApiState) {
    let Some(ServerHandle { shutdown, mut task }) = slot.take() else {
        return;
    };
    let _ = shutdown.send(true);
    if tokio::time::timeout(SHUTDOWN_GRACE, &mut task)
        .await
        .is_err()
    {
        tracing::warn!(event = "inbox_api_shutdown_timeout");
        task.abort();
    }
    api.set_port(None);
    tracing::info!(event = "inbox_api_stopped");
}

pub fn router(state: HttpState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/projects", get(list_projects))
        .route("/v1/slack-threads", post(post_slack_thread))
        .route("/v1/translate", post(post_translate))
        .route("/v1/grammar", post(post_grammar))
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

fn error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

fn is_allowed_origin(origin: &str) -> bool {
    origin.starts_with("chrome-extension://") || origin.starts_with("moz-extension://")
}

/// Host / Origin checks, CORS preflight, and CORS headers on every response.
async fn guard(State(state): State<HttpState>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if host != format!("127.0.0.1:{}", state.port) && host != format!("localhost:{}", state.port) {
        return error(StatusCode::FORBIDDEN, "forbidden host");
    }

    let origin = req.headers().get(header::ORIGIN).cloned();
    if let Some(o) = &origin {
        if !o.to_str().map(is_allowed_origin).unwrap_or(false) {
            return error(StatusCode::FORBIDDEN, "forbidden origin");
        }
    }

    let mut resp = if req.method() == Method::OPTIONS {
        let mut r = StatusCode::NO_CONTENT.into_response();
        let h = r.headers_mut();
        h.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(ALLOWED_HEADERS),
        );
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        // Chrome Private Network Access preflight for loopback targets.
        h.insert(
            "access-control-allow-private-network",
            HeaderValue::from_static("true"),
        );
        r
    } else {
        next.run(req).await
    };
    if let Some(o) = origin {
        let h = resp.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    resp
}

/// `None` when the bearer token matches; otherwise the 401 response.
fn check_auth(state: &HttpState, headers: &HeaderMap) -> Option<Response> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .map(str::trim);
    match token {
        Some(t) if state.api.check_token(t) => None,
        _ => Some(error(StatusCode::UNAUTHORIZED, "invalid or missing token")),
    }
}

async fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not found")
}

/// `slack-thread-link` is advertised only while `integrations.slack` is on
/// (its route answers 404 otherwise).
async fn health(State(state): State<HttpState>) -> Response {
    let mut advertised = vec!["translate", "grammar"];
    if features::is_on(&state.db, crate::slack_threads::FEATURE).await {
        advertised.push("slack-thread-link");
    }
    Json(json!({
        "app": "puppeteer",
        "version": state.version,
        "api": API_VERSION,
        "features": advertised,
    }))
    .into_response()
}

async fn list_projects(State(state): State<HttpState>, headers: HeaderMap) -> Response {
    if let Some(r) = check_auth(&state, &headers) {
        return r;
    }
    match sqlx::query("SELECT id, name FROM projects WHERE deleted_at IS NULL ORDER BY position ASC, name ASC")
        .fetch_all(&state.db)
        .await
    {
        Ok(rows) => {
            let list: Vec<_> = rows
                .iter()
                .map(|r| {
                    json!({ "id": r.get::<String, _>("id"), "name": r.get::<String, _>("name") })
                })
                .collect();
            Json(list).into_response()
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

fn coded_error(status: StatusCode, code: &str, msg: &str) -> Response {
    (status, Json(json!({ "error": msg, "code": code }))).into_response()
}

/// `POST /v1/slack-threads`: JSON `{url, projectId?, title?}` → `202`; the
/// thread is fetched and translated in the background. Headers
/// `X-Puppeteer-Project-Id` / `X-Puppeteer-Title` are ignored here. `404`
/// (as if the route did not exist) while `integrations.slack` is off.
async fn post_slack_thread(State(state): State<HttpState>, req: Request) -> Response {
    if !features::is_on(&state.db, crate::slack_threads::FEATURE).await {
        return not_found().await;
    }
    let headers = req.headers().clone();
    if let Some(r) = check_auth(&state, &headers) {
        return r;
    }
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE, SLACK_JSON_ONLY);
    }
    let too_large = || {
        error(
            StatusCode::PAYLOAD_TOO_LARGE,
            &format!("payload exceeds {} KB", MAX_SLACK_BODY_BYTES / 1024),
        )
    };
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());
    if declared.is_some_and(|n| n > MAX_SLACK_BODY_BYTES) {
        return too_large();
    }
    let body = match axum::body::to_bytes(req.into_body(), MAX_SLACK_BODY_BYTES).await {
        Ok(b) => b,
        Err(_) => return too_large(),
    };
    let Ok(serde_json::Value::Object(obj)) = serde_json::from_slice::<serde_json::Value>(&body)
    else {
        return coded_error(StatusCode::BAD_REQUEST, "invalid_json", "invalid JSON body");
    };
    let Some(url) = obj.get("url").and_then(|v| v.as_str()) else {
        return coded_error(
            StatusCode::BAD_REQUEST,
            "invalid_link",
            crate::slack_threads::link::INVALID_LINK_MESSAGE,
        );
    };
    let project_id = match obj.get("projectId") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(p)) => Some(p.as_str()),
        Some(_) => {
            return coded_error(
                StatusCode::BAD_REQUEST,
                "invalid_project",
                "projectId must be a string",
            )
        }
    };
    let title = match obj.get("title") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(t)) => Some(t.as_str()),
        Some(_) => {
            return coded_error(
                StatusCode::BAD_REQUEST,
                "invalid_title",
                "title must be a string",
            )
        }
    };
    if *state.shutdown.borrow() {
        return error(StatusCode::SERVICE_UNAVAILABLE, SERVER_STOPPING);
    }
    match state.slack.add_thread(url, project_id, title, true).await {
        Ok(r) => {
            let mut body = json!({
                "id": r.id,
                "status": r.status,
                "fetchStatus": r.fetch_status,
            });
            if let Some(code) = r.error_code {
                body["errorCode"] = json!(code);
            }
            (StatusCode::ACCEPTED, Json(body)).into_response()
        }
        Err(e) => match e.code.as_str() {
            "invalid_link" | "dm_unsupported" | "invalid_project" | "project_trashed"
            | "invalid_title" => coded_error(StatusCode::BAD_REQUEST, &e.code, &e.detail),
            _ => {
                tracing::error!(event = "inbox_api_slack_add_failed", code = %e.code);
                error(StatusCode::INTERNAL_SERVER_ERROR, &e.detail)
            }
        },
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranslateRequest {
    text: String,
    target_lang: Option<String>,
}

/// What ended a wait for the next turn event.
enum Waited {
    Event(TurnEvent),
    /// The channel closed without a terminal event.
    Closed,
    Timeout,
    Stopping,
}

async fn next_event(
    rx: &mut UnboundedReceiver<TurnEvent>,
    timeout: Duration,
    shutdown: &watch::Receiver<bool>,
) -> Waited {
    tokio::select! {
        r = tokio::time::timeout(timeout, rx.recv()) => match r {
            Ok(Some(ev)) => Waited::Event(ev),
            Ok(None) => Waited::Closed,
            Err(_) => Waited::Timeout,
        },
        _ = stopped(shutdown.clone()) => Waited::Stopping,
    }
}

const ENDED_UNEXPECTEDLY: &str = "translation ended unexpectedly";
const SERVER_STOPPING: &str = "server stopping";

/// The translation engine reports errors in the UI's language; the API speaks
/// English. Known messages are mapped, anything else (sidecar / OS detail) is
/// passed through.
fn english_error(msg: &str) -> String {
    match msg {
        translate::ERR_SESSION_ENDED => ENDED_UNEXPECTEDLY.to_string(),
        translate::ERR_EMPTY_RESULT => "empty translation".to_string(),
        translate::ERR_FAILED => "translation failed".to_string(),
        _ => match msg.strip_prefix(translate::ERR_SEND_PREFIX) {
            Some(detail) => format!("failed to send the request: {detail}"),
            None => msg.to_string(),
        },
    }
}

/// Shared front half of `/v1/translate` and `/v1/grammar`: auth → content
/// type → body (≤ 64 KB). Returns the request headers and the raw body.
async fn read_engine_body(
    state: &HttpState,
    req: Request,
) -> Result<(HeaderMap, axum::body::Bytes), Response> {
    let headers = req.headers().clone();
    if let Some(r) = check_auth(state, &headers) {
        return Err(r);
    }
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        ));
    }
    let too_large = || {
        error(
            StatusCode::PAYLOAD_TOO_LARGE,
            &format!("payload exceeds {} KB", MAX_TRANSLATE_BODY_BYTES / 1024),
        )
    };
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());
    if declared.is_some_and(|n| n > MAX_TRANSLATE_BODY_BYTES) {
        return Err(too_large());
    }
    match axum::body::to_bytes(req.into_body(), MAX_TRANSLATE_BODY_BYTES).await {
        Ok(b) => Ok((headers, b)),
        Err(_) => Err(too_large()),
    }
}

/// Trimmed `text`, or the 400 / 413 status + message when empty / too long.
fn validate_text(text: &str) -> Result<String, (StatusCode, String)> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "text is empty".into()));
    }
    if text.chars().count() > MAX_INPUT_CHARS {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("text exceeds {} characters", MAX_INPUT_CHARS),
        ));
    }
    Ok(text)
}

/// JSON mode: wait (one overall deadline) for the turn's final text, mapping
/// engine errors / timeout / shutdown to their responses.
async fn wait_done(
    state: &HttpState,
    turn: u64,
    rx: &mut UnboundedReceiver<TurnEvent>,
) -> Result<String, Response> {
    let deadline = tokio::time::Instant::now() + state.translate_timeout;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match next_event(rx, left, &state.shutdown).await {
            Waited::Event(TurnEvent::Chunk(_)) => {}
            Waited::Event(TurnEvent::Done(text)) => return Ok(text),
            Waited::Event(TurnEvent::Error(e)) => {
                return Err(error(StatusCode::BAD_GATEWAY, &english_error(&e)))
            }
            Waited::Closed => return Err(error(StatusCode::BAD_GATEWAY, ENDED_UNEXPECTEDLY)),
            Waited::Timeout => {
                (state.abandon)(turn);
                return Err(error(StatusCode::GATEWAY_TIMEOUT, "timeout"));
            }
            Waited::Stopping => {
                return Err(error(StatusCode::SERVICE_UNAVAILABLE, SERVER_STOPPING))
            }
        }
    }
}

/// `POST /v1/translate`: auth → content type → body (≤ 64 KB) → validate →
/// in-flight limit → submit to the shared warm translation sidecar, answering
/// as JSON or as an SSE stream (`Accept: text/event-stream`).
async fn post_translate(State(state): State<HttpState>, req: Request) -> Response {
    let (headers, body) = match read_engine_body(&state, req).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let Ok(parsed) = serde_json::from_slice::<TranslateRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid JSON body");
    };
    let text = match validate_text(&parsed.text) {
        Ok(t) => t,
        Err((status, msg)) => return error(status, &msg),
    };
    let Ok(permit) = state.translate_slots.clone().try_acquire_owned() else {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "too many translations in flight",
        );
    };
    let wants_sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("text/event-stream"));

    let SubmittedTurn {
        turn,
        mut rx,
        target,
    } = match (state.translator)(text, parsed.target_lang).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(event = "inbox_api_translate_submit_failed", error = %e);
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                &format!("translation engine unavailable: {}", english_error(&e)),
            );
        }
    };

    if wants_sse {
        return translate_sse(state, turn, rx, target, permit);
    }
    match wait_done(&state, turn, &mut rx).await {
        Ok(text) => Json(json!({ "text": text, "targetLang": target })).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrammarRequest {
    text: String,
    explain_lang: Option<String>,
}

/// `POST /v1/grammar`: same pipeline and limits as `/v1/translate` (shared
/// in-flight slots and warm sidecar), JSON response only:
/// `{corrected, issues: [{original, suggestion, explanation}], explainLang}`.
async fn post_grammar(State(state): State<HttpState>, req: Request) -> Response {
    let body = match read_engine_body(&state, req).await {
        Ok((_, b)) => b,
        Err(r) => return r,
    };
    let Ok(parsed) = serde_json::from_slice::<GrammarRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid JSON body");
    };
    let text = match validate_text(&parsed.text) {
        Ok(t) => t,
        Err((status, msg)) => return error(status, &msg),
    };
    let Ok(_permit) = state.translate_slots.clone().try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "too many requests in flight");
    };
    let SubmittedTurn {
        turn,
        mut rx,
        target,
    } = match (state.grammar)(text, parsed.explain_lang).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(event = "inbox_api_grammar_submit_failed", error = %e);
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                &format!("grammar engine unavailable: {}", english_error(&e)),
            );
        }
    };
    let raw = match wait_done(&state, turn, &mut rx).await {
        Ok(raw) => raw,
        Err(r) => return r,
    };
    match grammar::parse_result(&raw) {
        Some(r) => Json(json!({
            "corrected": r.corrected,
            "issues": r.issues,
            "explainLang": target,
        }))
        .into_response(),
        None => {
            tracing::warn!(event = "inbox_api_grammar_unparseable", len = raw.len());
            error(StatusCode::BAD_GATEWAY, "invalid grammar result")
        }
    }
}

/// SSE mode: `chunk` events, then one terminal `done` / `error` event. The
/// in-flight permit lives as long as the stream (dropped on client disconnect).
fn translate_sse(
    state: HttpState,
    turn: u64,
    rx: UnboundedReceiver<TurnEvent>,
    target: String,
    permit: OwnedSemaphorePermit,
) -> Response {
    struct Stream {
        turn: u64,
        abandon: AbandonTurn,
        rx: UnboundedReceiver<TurnEvent>,
        target: String,
        timeout: Duration,
        shutdown: watch::Receiver<bool>,
        finished: bool,
        _permit: OwnedSemaphorePermit,
    }
    let init = Stream {
        turn,
        abandon: state.abandon.clone(),
        rx,
        target,
        timeout: state.translate_timeout,
        shutdown: state.shutdown.clone(),
        finished: false,
        _permit: permit,
    };
    let error_event = |msg: &str| {
        Event::default()
            .event("error")
            .data(json!({ "error": msg }).to_string())
    };
    let stream = futures_util::stream::unfold(init, move |mut st| async move {
        if st.finished {
            return None;
        }
        let event = match next_event(&mut st.rx, st.timeout, &st.shutdown).await {
            Waited::Event(TurnEvent::Chunk(delta)) => Event::default()
                .event("chunk")
                .data(json!({ "delta": delta }).to_string()),
            Waited::Event(TurnEvent::Done(text)) => {
                st.finished = true;
                Event::default()
                    .event("done")
                    .data(json!({ "text": text, "targetLang": st.target }).to_string())
            }
            Waited::Event(TurnEvent::Error(e)) => {
                st.finished = true;
                error_event(&english_error(&e))
            }
            Waited::Closed => {
                st.finished = true;
                error_event(ENDED_UNEXPECTEDLY)
            }
            Waited::Timeout => {
                st.finished = true;
                (st.abandon)(st.turn);
                error_event("timeout")
            }
            Waited::Stopping => {
                st.finished = true;
                error_event(SERVER_STOPPING)
            }
        };
        Some((Ok::<_, Infallible>(event), st))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
