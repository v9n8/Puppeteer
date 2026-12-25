//! Integration tests for the Slack thread pipeline: a mock Slack Web API
//! (axum on 127.0.0.1), an in-memory DB, a temp `<app_data>` and a fake
//! translation engine. No real network.

use super::api::HttpConfig;
use super::translate::tests::FakeEngine;
use super::*;
use axum::extract::{Path as AxPath, Query, State as AxState};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

// ---- shared helpers (also used by inbox_api::server tests) -----------------

/// Fake token store: `server_id → token`, plus matching `mcp_servers` rows.
#[derive(Clone, Default)]
pub struct Tokens(Arc<Mutex<HashMap<String, String>>>);

impl Tokens {
    pub fn lookup(&self) -> SecretLookup {
        let map = self.0.clone();
        Arc::new(move |id: &str| map.lock().unwrap().get(id).cloned())
    }

    /// Register an MCP server `server_id` holding `token`.
    pub async fn set(&self, db: &Db, server_id: &str, token: &str) {
        sqlx::query(
            "INSERT OR IGNORE INTO mcp_servers (id, name, transport, env_keys, created_at) \
             VALUES (?, ?, 'stdio', '[\"SLACK_MCP_XOXP_TOKEN\"]', ?)",
        )
        .bind(server_id)
        .bind(server_id)
        .bind(format!(
            "2026-01-01T00:00:0{}Z",
            self.0.lock().unwrap().len()
        ))
        .execute(db)
        .await
        .unwrap();
        // On for every project, so a project's thread may use it.
        sqlx::query("INSERT OR IGNORE INTO project_mcp_servers (project_id, server_id, enabled_at) SELECT id, ?, 'c' FROM projects")
            .bind(server_id)
            .execute(db)
            .await
            .unwrap();
        self.0
            .lock()
            .unwrap()
            .insert(server_id.to_string(), token.to_string());
    }
}

/// Records every event.
#[derive(Default)]
pub struct RecEvents {
    pub changed: Mutex<Vec<(String, String)>>,
    pub progress: Mutex<Vec<SlackThreadProgress>>,
    pub finished: Mutex<Vec<(String, bool)>>,
    pub received: Mutex<Vec<String>>,
    /// `trash_changed` calls.
    pub trash_changed: Mutex<usize>,
}

impl SlackEvents for RecEvents {
    fn changed(&self, id: &str, action: &str) {
        self.changed
            .lock()
            .unwrap()
            .push((id.to_string(), action.to_string()));
    }
    fn progress(&self, p: &SlackThreadProgress) {
        self.progress.lock().unwrap().push(p.clone());
    }
    fn api_thread_received(&self, id: &str) {
        self.received.lock().unwrap().push(id.to_string());
    }
    fn api_job_finished(&self, id: &str, _title: &str, ready: bool) {
        self.finished.lock().unwrap().push((id.to_string(), ready));
    }
    fn trash_changed(&self) {
        *self.trash_changed.lock().unwrap() += 1;
    }
}

/// State without network access (jobs are not run).
pub fn offline_state(db: &Db, app_data: &Path, tokens: &Tokens) -> SlackThreadsState {
    SlackThreadsState::new(SlackCtx::new(
        db.clone(),
        app_data.to_path_buf(),
        Arc::new(RecEvents::default()),
        tokens.lookup(),
        HttpConfig {
            api_base: "http://127.0.0.1:9/api/".into(),
            ..Default::default()
        },
        Arc::new(FakeEngine::new()),
    ))
}

pub async fn memory_db() -> Db {
    // The DB lives only as long as its one connection. With the default `test_before_acquire`,
    // an acquire cancelled during its liveness ping (a test aborting a task that polls the DB)
    // drops that connection, and the next query opens a fresh, empty DB ("no such table").
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .test_before_acquire(false)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at) VALUES \
         ('p1', 'proj', '/tmp/p1', '2026-01-01'), ('p2', 'proj2', '/tmp/p2', '2026-01-01')",
    )
    .execute(&db)
    .await
    .unwrap();
    // Jobs only run while the feature is on (a fresh install has it off).
    set_slack(&db, true).await;
    db
}

pub async fn set_slack(db: &Db, on: bool) {
    crate::commands::settings::set_setting(db, "feature.integrations.slack", &on.to_string())
        .await
        .unwrap();
}

fn temp_dir(label: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "puppeteer-slack-{}-{}-{}",
        label,
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ---- mock Slack -------------------------------------------------------------

#[derive(Default)]
struct MockData {
    /// token → (team_id, team, url)
    teams: HashMap<String, (String, String, String)>,
    /// `x-oauth-scopes` header (None = omitted)
    scopes: Option<String>,
    /// channel → conversations.info response
    channel_info: HashMap<String, Value>,
    /// thread ts → pages of messages
    replies: HashMap<String, Vec<Vec<Value>>>,
    replies_error: Option<Value>,
    /// 429 answers left (then normal); usize::MAX = always
    rate_limit: usize,
    users: HashMap<String, Value>,
    /// file id → (status, content type, body)
    files: HashMap<String, (u16, String, Vec<u8>)>,
    /// file id → (chunks, gap): stream the body slowly (each chunk = `body`)
    slow: HashMap<String, (usize, Duration)>,
    /// (path, authorization header) of every request
    log: Vec<(String, Option<String>)>,
    /// JSON bodies received by `chat.postMessage`
    posted: Vec<Value>,
    /// `chat.postMessage` answer override (e.g. a missing scope)
    post_error: Option<Value>,
}

#[derive(Clone, Default)]
struct Mock(Arc<Mutex<MockData>>);

impl Mock {
    fn with<R>(&self, f: impl FnOnce(&mut MockData) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }

    fn requests(&self, prefix: &str) -> Vec<(String, Option<String>)> {
        self.with(|d| {
            d.log
                .iter()
                .filter(|(p, _)| p.starts_with(prefix))
                .cloned()
                .collect()
        })
    }

    fn record(&self, path: String, headers: &HeaderMap) -> Option<String> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        self.with(|d| d.log.push((path, auth.clone())));
        auth
    }
}

fn token_of(auth: &Option<String>) -> String {
    auth.as_deref()
        .and_then(|a| a.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string()
}

async fn api(
    AxState(mock): AxState<Mock>,
    AxPath(method): AxPath<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let auth = mock.record(format!("/api/{method}"), &headers);
    let token = token_of(&auth);
    let limited = mock.with(|d| {
        if d.rate_limit > 0 {
            if d.rate_limit != usize::MAX {
                d.rate_limit -= 1;
            }
            true
        } else {
            false
        }
    });
    if limited {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", "1")],
            "slow down",
        )
            .into_response();
    }
    let Some((team_id, team, url)) = mock.with(|d| d.teams.get(&token).cloned()) else {
        return Json(json!({ "ok": false, "error": "invalid_auth" })).into_response();
    };
    match method.as_str() {
        "auth.test" => {
            let body = Json(json!({ "ok": true, "team_id": team_id, "team": team, "url": url, "user_id": format!("U-{team_id}") }));
            match mock.with(|d| d.scopes.clone()) {
                Some(s) => ([("x-oauth-scopes", s)], body).into_response(),
                None => body.into_response(),
            }
        }
        "conversations.info" => {
            let ch = q.get("channel").cloned().unwrap_or_default();
            let v = mock.with(|d| d.channel_info.get(&ch).cloned());
            Json(v.unwrap_or_else(|| {
                json!({ "ok": true, "channel": { "id": ch, "name": format!("ch-{}", ch.to_lowercase()) } })
            }))
            .into_response()
        }
        "conversations.replies" => {
            if let Some(e) = mock.with(|d| d.replies_error.clone()) {
                return Json(e).into_response();
            }
            let ts = q.get("ts").cloned().unwrap_or_default();
            let page: usize = q.get("cursor").and_then(|c| c.parse().ok()).unwrap_or(0);
            let pages = mock.with(|d| d.replies.get(&ts).cloned());
            let Some(pages) = pages else {
                return Json(json!({ "ok": false, "error": "thread_not_found" })).into_response();
            };
            let next = if page + 1 < pages.len() {
                (page + 1).to_string()
            } else {
                String::new()
            };
            Json(json!({
                "ok": true,
                "messages": pages[page],
                "has_more": !next.is_empty(),
                "response_metadata": { "next_cursor": next }
            }))
            .into_response()
        }
        "users.info" => {
            let u = q.get("user").cloned().unwrap_or_default();
            match mock.with(|d| d.users.get(&u).cloned()) {
                Some(user) => Json(json!({ "ok": true, "user": user })).into_response(),
                None => Json(json!({ "ok": false, "error": "user_not_found" })).into_response(),
            }
        }
        _ => Json(json!({ "ok": false, "error": "unknown_method" })).into_response(),
    }
}

/// `chat.postMessage`: records the body and appends the reply to its thread.
async fn post_api(
    AxState(mock): AxState<Mock>,
    AxPath(method): AxPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let auth = mock.record(format!("/api/{method}"), &headers);
    if mock.with(|d| !d.teams.contains_key(&token_of(&auth))) {
        return Json(json!({ "ok": false, "error": "invalid_auth" })).into_response();
    }
    if method != "chat.postMessage" {
        return Json(json!({ "ok": false, "error": "unknown_method" })).into_response();
    }
    if let Some(e) = mock.with(|d| d.post_error.clone()) {
        return Json(e).into_response();
    }
    let root = body["thread_ts"].as_str().unwrap_or_default().to_string();
    let ts = "1789877300.000300";
    let msg = json!({ "type": "message", "ts": ts, "thread_ts": root, "user": "U1", "text": body["text"] });
    mock.with(|d| {
        d.posted.push(body.clone());
        if let Some(last) = d.replies.get_mut(&root).and_then(|p| p.last_mut()) {
            last.push(msg);
        }
    });
    Json(json!({ "ok": true, "channel": body["channel"], "ts": ts })).into_response()
}

async fn file(
    AxState(mock): AxState<Mock>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    mock.record(format!("/files/{id}"), &headers);
    if let Some((chunks, gap)) = mock.with(|d| d.slow.get(&id).copied()) {
        let body = mock.with(|d| d.files[&id].2.clone());
        let stream = futures_util::stream::unfold(0usize, move |i| {
            let body = body.clone();
            async move {
                if i == chunks {
                    return None;
                }
                tokio::time::sleep(gap).await;
                Some((Ok::<_, std::io::Error>(body), i + 1))
            }
        });
        return (
            [("content-type", "application/octet-stream")],
            axum::body::Body::from_stream(stream),
        )
            .into_response();
    }
    match mock.with(|d| d.files.get(&id).cloned()) {
        Some((status, ct, body)) => (
            StatusCode::from_u16(status).unwrap(),
            [("content-type", ct)],
            body,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn avatar(
    AxState(mock): AxState<Mock>,
    AxPath(name): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    mock.record(format!("/avatars/{name}"), &headers);
    ([("content-type", "image/png")], b"\x89PNGavatar".to_vec()).into_response()
}

struct Env {
    db: Db,
    app_data: PathBuf,
    mock: Mock,
    base: String,
    engine: Arc<FakeEngine>,
    events: Arc<RecEvents>,
    tokens: Tokens,
    state: SlackThreadsState,
}

const CH: &str = "C0B83GHDTFG";
const ROOT: &str = "1789877283.026359";
const LINK: &str = "https://malme.slack.com/archives/C0B83GHDTFG/p1789877283026359";
const TOKEN: &str = "xoxp-secret-1";

impl Env {
    async fn new(label: &str) -> Env {
        Self::with_engine(label, FakeEngine::new()).await
    }

    async fn with_engine(label: &str, engine: FakeEngine) -> Env {
        Self::with_config(label, engine, |_| {}).await
    }

    async fn with_config(
        label: &str,
        engine: FakeEngine,
        tweak: impl FnOnce(&mut HttpConfig),
    ) -> Env {
        let db = memory_db().await;
        let app_data = temp_dir(label);
        let mock = Mock::default();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = Router::new()
            .route("/api/:method", get(api).post(post_api))
            .route("/files/:id", get(file))
            .route("/avatars/:name", get(avatar))
            .with_state(mock.clone());
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let base = format!("http://127.0.0.1:{port}");
        let engine = Arc::new(engine);
        let events = Arc::new(RecEvents::default());
        let tokens = Tokens::default();
        tokens.set(&db, "srv1", TOKEN).await;
        mock.with(|d| {
            d.teams.insert(
                TOKEN.into(),
                (
                    "T1".into(),
                    "Malme".into(),
                    "https://malme.slack.com/".into(),
                ),
            );
            d.scopes = Some(
                "channels:history,groups:history,channels:read,groups:read,users:read,files:read"
                    .into(),
            );
        });
        let mut http = HttpConfig {
            api_base: format!("{base}/api/"),
            trusted_test_origin: Some(base.clone()),
            wait_unit: Duration::from_millis(5),
            timeout: Duration::from_secs(10),
            ..Default::default()
        };
        tweak(&mut http);
        let ctx = SlackCtx::new(
            db.clone(),
            app_data.clone(),
            events.clone(),
            tokens.lookup(),
            http,
            engine.clone(),
        );
        let state = SlackThreadsState::new(ctx);
        Env {
            db,
            app_data,
            mock,
            base,
            engine,
            events,
            tokens,
            state,
        }
    }

    fn msg(&self, ts: &str, user: &str, text: &str) -> Value {
        json!({ "type": "message", "ts": ts, "thread_ts": ROOT, "user": user, "text": text })
    }

    fn file_meta(&self, id: &str, name: &str, mime: &str, size: i64) -> Value {
        json!({
            "id": id, "name": name, "title": name, "mimetype": mime,
            "filetype": name.rsplit('.').next().unwrap(), "size": size, "created": 1789877283,
            "permalink": format!("https://malme.slack.com/files/U1/{id}/x"),
            "url_private_download": format!("{}/files/{id}", self.base),
        })
    }

    /// Default thread: parent (JA, mention, code, reaction, 2 files), a reply
    /// from U2 and an edited reply.
    fn seed_thread(&self) {
        let mut parent = self.msg(ROOT, "U1", "デプロイ失敗 <@U2> `npm run build` :fire:");
        parent["reactions"] = json!([{ "name": "+1", "count": 2 }]);
        parent["files"] = json!([
            self.file_meta("F1", "shot one.png", "image/png", 4),
            self.file_meta("F2", "log.pdf", "application/pdf", 3),
        ]);
        let r1 = self.msg(
            "1789877290.000100",
            "U2",
            "Looking into it\n```\nerror: <foo>\n```",
        );
        let mut r2 = self.msg(
            "1789877295.000200",
            "U1",
            "Fixed, see <https://ci.example.com|CI>",
        );
        r2["edited"] = json!({ "ts": "1789877299.000000" });
        let avatar = |u: &str| format!("{}/avatars/{u}.png", self.base);
        self.mock.with(|d| {
            d.replies.insert(ROOT.into(), vec![vec![parent, r1, r2]]);
            d.users.insert(
                "U1".into(),
                json!({ "name": "alice", "profile": { "display_name": "Alice", "real_name": "Alice A", "image_72": avatar("U1") } }),
            );
            d.users.insert(
                "U2".into(),
                json!({ "name": "bob", "profile": { "display_name": "", "real_name": "Bob B", "image_72": avatar("U2") } }),
            );
            d.files.insert("F1".into(), (200, "image/png".into(), b"\x89PNG".to_vec()));
            d.files.insert("F2".into(), (200, "application/pdf".into(), b"pdf".to_vec()));
        });
    }

    async fn add(&self, url: &str) -> String {
        self.state
            .add_thread(url, None, None, false)
            .await
            .unwrap()
            .id
    }

    /// Run the queued job(s) for `id` (and a re-run if one was flagged).
    async fn run(&self, id: &str) {
        let popped = self.state.pop();
        let (pid, api) = popped.unwrap_or((id.to_string(), false));
        self.state.run_one(&pid, api).await;
        while let Some((next, api)) = self.state.pop() {
            self.state.run_one(&next, api).await;
        }
    }

    async fn status(&self, id: &str) -> (String, Option<String>, Vec<String>) {
        let (s, c, w): (String, Option<String>, String) = sqlx::query_as(
            "SELECT fetch_status, fetch_error_code, warnings FROM slack_threads WHERE id = ?",
        )
        .bind(id)
        .fetch_one(&self.db)
        .await
        .unwrap();
        (s, c, serde_json::from_str(&w).unwrap())
    }

    async fn view(&self, id: &str) -> store::SlackThreadView {
        store::get_view(&self.db, &self.app_data, id).await.unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.app_data);
    }
}

/// Insert a legacy row like migration 0041 produces.
fn b_url() -> String {
    "https://malme.slack.com/archives/C0000000002/p1789877283026359".into()
}

async fn legacy_row(
    env: &Env,
    id: &str,
    url: Option<&str>,
    channel_id: Option<&str>,
    updated: &str,
) {
    sqlx::query(
        "INSERT INTO slack_threads (id, title, title_custom, project_id, position, created_at, \
         updated_at, channel_id, thread_ts, thread_url, fetch_status, legacy, legacy_content) \
         VALUES (?, ?, 1, 'p1', 5, '2026-10-01', ?, ?, ?, ?, 'pending', 1, '# Old body')",
    )
    .bind(id)
    .bind(format!("Title {id}"))
    .bind(updated)
    .bind(channel_id)
    .bind(channel_id.map(|_| ROOT))
    .bind(url)
    .execute(&env.db)
    .await
    .unwrap();
    let dir = env.app_data.join(format!("slack-threads/{id}/files"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old.png"), b"old").unwrap();
    sqlx::query(
        "INSERT INTO slack_files (id, thread_id, name, size, file_path, download_status, created_at) \
         VALUES (?, ?, 'old.png', 3, ?, 'done', '2026-10-01')",
    )
    .bind(format!("att-{id}"))
    .bind(id)
    .bind(format!("slack-threads/{id}/files/old.png"))
    .execute(&env.db)
    .await
    .unwrap();
}

/// Switch a source's prop (`integrations.<prop>`) on or off.
async fn set_prop(db: &Db, prop: &str, on: bool) {
    crate::commands::settings::set_setting(db, &format!("feature.integrations.{prop}"), &on.to_string())
        .await
        .unwrap();
}

/// A stored thread row of `source` (no messages, `ready`).
async fn source_row(db: &Db, id: &str, source: &str, channel_id: &str, url: Option<&str>) {
    sqlx::query(
        "INSERT INTO slack_threads (id, title, created_at, updated_at, channel_id, thread_ts, \
         thread_url, fetch_status, source, translate) \
         VALUES (?, ?, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', ?, ?, ?, 'ready', ?, 0)",
    )
    .bind(id)
    .bind(format!("{source} thread"))
    .bind(channel_id)
    .bind(ROOT)
    .bind(url)
    .bind(source)
    .execute(db)
    .await
    .unwrap();
}

// ---- tests by topic --------------------------------------------------------

mod fetch;
mod queue;
mod downloads;
mod translation;
mod legacy;
mod thread_runs;
mod reply;
mod source_gates;
mod partial_fetch;
mod optional_translate;
mod telegram_import;
mod telegram_bot;
mod telegram_bot_more;
mod write_lock;
mod trash;

#[path = "../dm_tests.rs"]
mod dm_tests;
#[path = "../token_scope_tests.rs"]
mod token_scope_tests;
#[path = "../open_file_tests.rs"]
mod open_file_tests;
#[path = "../dm_scopes_tests.rs"]
mod dm_scopes_tests;
