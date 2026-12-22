//! A fake Discord (axum on 127.0.0.1) for the tests: scripted answers per path, a thread's
//! messages served in pages (newest first, like Discord), CDN files, and a log of every request
//! (method, path, headers, time) with the largest number in flight at once. No real network,
//! no real token (`TEST.TEST.<n>` shapes), synthetic snowflakes.

use super::token::FakeToken;
use super::DiscordDeps;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TOKEN: &str = "TEST.TEST.token-one";
pub const TOKEN2: &str = "TEST.TEST.token-two";
pub const BOT: u64 = 900_000_000_000_000_001;
pub const BOT2: u64 = 900_000_000_000_000_002;
pub const GUILD: u64 = 100_000_000_000_000_001;
/// A text channel, a thread in it (started from message `THREAD`), and a forum with a post.
pub const TEXT_CH: u64 = 200_000_000_000_000_001;
pub const THREAD: u64 = 300_000_000_000_000_001;
pub const FORUM_CH: u64 = 200_000_000_000_000_002;
pub const POST: u64 = 300_000_000_000_000_002;
pub const USER: u64 = 400_000_000_000_000_001;
pub const UNIT: Duration = Duration::from_millis(20);

#[derive(Clone)]
pub enum Body2 {
    Json(Value),
    /// A JSON body of about this many bytes.
    Big(usize),
    /// The same, streamed without `Content-Length` (chunked), so only the running total can stop it.
    Chunked(usize),
}

#[derive(Clone)]
pub struct Reply {
    pub status: u16,
    pub body: Body2,
    pub headers: Vec<(String, String)>,
}

impl Reply {
    pub fn json(status: u16, v: Value) -> Reply {
        Reply { status, body: Body2::Json(v), headers: Vec::new() }
    }

    pub fn ok(v: Value) -> Reply {
        Reply::json(200, v)
    }

    pub fn error(status: u16, code: i64) -> Reply {
        Reply::json(status, json!({ "code": code, "message": format!("Error {code}") }))
    }

    pub fn big(status: u16, bytes: usize) -> Reply {
        Reply { status, body: Body2::Big(bytes), headers: Vec::new() }
    }

    pub fn chunked(status: u16, bytes: usize) -> Reply {
        Reply { status, body: Body2::Chunked(bytes), headers: Vec::new() }
    }

    pub fn header(mut self, k: &str, v: &str) -> Reply {
        self.headers.push((k.into(), v.into()));
        self
    }
}

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    /// Path under the API base (`channels/1/messages?limit=100&after=0`), or the full path for
    /// anything else (`/cdn/…`).
    pub path: String,
    pub auth: Option<String>,
    pub agent: Option<String>,
    pub at: Instant,
}

#[derive(Default)]
pub struct Data {
    pub requests: Vec<Req>,
    in_flight: usize,
    pub max_in_flight: usize,
    /// Answers given once each, in order, before `fixed`.
    pub queued: HashMap<String, VecDeque<Reply>>,
    pub fixed: HashMap<String, Reply>,
    /// Thread id → its messages (any order); served by `after` in pages, newest first.
    pub threads: HashMap<u64, Vec<Value>>,
    /// Full path (`/cdn/…`) → file bytes.
    pub files: HashMap<String, Vec<u8>>,
}

struct Flight(Arc<Mutex<Data>>);

impl Drop for Flight {
    fn drop(&mut self) {
        if let Ok(mut d) = self.0.lock() {
            d.in_flight -= 1;
        }
    }
}

#[derive(Clone)]
pub struct FakeDiscord {
    pub data: Arc<Mutex<Data>>,
    pub origin: String,
}

const API: &str = "/api/v10/";

fn page(d: &Data, path: &str) -> Option<Reply> {
    let (p, q) = path.split_once('?')?;
    let thread: u64 = p.strip_prefix("channels/")?.strip_suffix("/messages")?.parse().ok()?;
    let msgs = d.threads.get(&thread)?;
    let mut limit = 50usize;
    let mut after = 0u64;
    for kv in q.split('&') {
        match kv.split_once('=') {
            Some(("limit", v)) => limit = v.parse().ok()?,
            Some(("after", v)) => after = v.parse().ok()?,
            _ => {}
        }
    }
    let mut newer: Vec<&Value> = msgs.iter().filter(|m| id_of(m) > after).collect();
    newer.sort_by_key(|m| id_of(m));
    newer.truncate(limit);
    newer.reverse();
    Some(Reply::ok(Value::Array(newer.into_iter().cloned().collect())))
}

fn id_of(m: &Value) -> u64 {
    m["id"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0)
}

async fn handle(State(data): State<Arc<Mutex<Data>>>, req: Request) -> Response {
    let full = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
    let path = full.strip_prefix(API).map(str::to_string).unwrap_or_else(|| full.clone());
    let (reply, file, _flight) = {
        // Borrows of the request (not `Sync`) end here, before the await below.
        let header = |k: &str| req.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        let mut d = data.lock().unwrap();
        d.requests.push(Req {
            method: req.method().to_string(),
            path: path.clone(),
            auth: header("authorization"),
            agent: header("user-agent"),
            at: Instant::now(),
        });
        d.in_flight += 1;
        d.max_in_flight = d.max_in_flight.max(d.in_flight);
        let flight = Flight(data.clone());
        let file = d.files.get(&full).cloned();
        let queued = d.queued.get_mut(&path).and_then(VecDeque::pop_front);
        let reply = queued.or_else(|| d.fixed.get(&path).cloned()).or_else(|| page(&d, &path));
        (reply, file, flight)
    };
    drop(req);
    // Each request takes a moment, so overlapping requests would be seen in flight together.
    tokio::time::sleep(Duration::from_millis(2)).await;
    if let Some(bytes) = file {
        return (StatusCode::OK, bytes).into_response();
    }
    let reply = reply.unwrap_or_else(|| Reply::error(404, 10003));
    let mut resp = match reply.body {
        Body2::Json(v) => (StatusCode::from_u16(reply.status).unwrap(), axum::Json(v)).into_response(),
        Body2::Big(n) => {
            let mut body = br#"{"pad":""#.to_vec();
            body.resize(n, b'x');
            body.extend_from_slice(b"\"}");
            let mut r = Response::new(Body::from(body));
            *r.status_mut() = StatusCode::from_u16(reply.status).unwrap();
            r
        }
        Body2::Chunked(n) => {
            const PIECE: usize = 64 * 1024;
            let pieces = (0..n.div_ceil(PIECE)).map(move |i| Ok::<_, std::io::Error>(vec![b'x'; PIECE.min(n - i * PIECE)]));
            let mut r = Response::new(Body::from_stream(futures_util::stream::iter(pieces)));
            *r.status_mut() = StatusCode::from_u16(reply.status).unwrap();
            r
        }
    };
    for (k, v) in reply.headers {
        resp.headers_mut().insert(
            axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            axum::http::HeaderValue::from_str(&v).unwrap(),
        );
    }
    resp
}

impl FakeDiscord {
    pub async fn start() -> FakeDiscord {
        let data = Arc::new(Mutex::new(Data::default()));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let app = Router::new().fallback(handle).with_state(data.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        FakeDiscord { data, origin }
    }

    /// Deps pointing at this server, with `tokens` as the store.
    pub fn deps(&self, tokens: Arc<FakeToken>) -> DiscordDeps {
        DiscordDeps {
            tokens,
            api_base: format!("{}{API}", self.origin),
            cdn_base: format!("{}/cdn/", self.origin),
            test_origin: Some(self.origin.clone()),
            wait_unit: UNIT,
            timeout: Duration::from_secs(5),
            connect_timeout: Duration::from_secs(5),
            download_idle: Duration::from_secs(5),
        }
    }

    pub fn fix(&self, path: &str, reply: Reply) {
        self.data.lock().unwrap().fixed.insert(path.into(), reply);
    }

    pub fn queue(&self, path: &str, reply: Reply) {
        self.data.lock().unwrap().queued.entry(path.into()).or_default().push_back(reply);
    }

    pub fn requests(&self) -> Vec<Req> {
        self.data.lock().unwrap().requests.clone()
    }

    /// Requests whose path starts with `prefix`.
    pub fn count(&self, prefix: &str) -> usize {
        self.requests().iter().filter(|r| r.path.starts_with(prefix)).count()
    }

    pub fn max_in_flight(&self) -> usize {
        self.data.lock().unwrap().max_in_flight
    }

    pub fn set_thread(&self, thread: u64, messages: Vec<Value>) {
        self.data.lock().unwrap().threads.insert(thread, messages);
    }

    pub fn add_file(&self, path: &str, bytes: &[u8]) {
        self.data.lock().unwrap().files.insert(path.into(), bytes.to_vec());
    }

    /// A bot whose token works: `/users/@me`, `/applications/@me` (intent on or off) and
    /// `n` servers.
    pub fn bot(&self, id: u64, name: &str, intent: bool, servers: usize) {
        self.fix("users/@me", Reply::ok(json!({ "id": id.to_string(), "username": name, "global_name": null, "bot": true })));
        self.app(intent);
        let guilds: Vec<Value> = (0..servers).map(|i| json!({ "id": (GUILD + i as u64).to_string(), "name": format!("S{i}") })).collect();
        self.fix("users/@me/guilds?limit=200", Reply::ok(Value::Array(guilds)));
    }

    pub fn app(&self, intent: bool) {
        let flags = if intent { 1u64 << 19 } else { 1u64 << 23 };
        self.fix("applications/@me", Reply::ok(json!({ "id": "1", "flags": flags })));
    }

    /// The guild, a text channel with a message-started thread, and a forum with a post.
    pub fn guild(&self) {
        self.fix(&format!("guilds/{GUILD}"), Reply::ok(json!({ "id": GUILD.to_string(), "name": "Test server" })));
        self.fix(&format!("channels/{TEXT_CH}"), Reply::ok(channel(TEXT_CH, 0, None, "general")));
        self.fix(&format!("channels/{THREAD}"), Reply::ok(channel(THREAD, 11, Some(TEXT_CH), "Release plan")));
        self.fix(&format!("channels/{FORUM_CH}"), Reply::ok(channel(FORUM_CH, 15, None, "help")));
        self.fix(&format!("channels/{POST}"), Reply::ok(channel(POST, 11, Some(FORUM_CH), "Crash on start")));
    }
}

pub fn channel(id: u64, kind: u8, parent: Option<u64>, name: &str) -> Value {
    json!({
        "id": id.to_string(), "type": kind, "guild_id": GUILD.to_string(),
        "parent_id": parent.map(|p| p.to_string()), "name": name,
    })
}

/// A message by `USER` (or `author`).
pub fn msg(id: u64, content: &str) -> Value {
    json!({
        "id": id.to_string(), "type": 0, "content": content,
        "author": { "id": USER.to_string(), "username": "alice", "global_name": "Alice A", "avatar": "abc123", "bot": false },
        "attachments": [], "embeds": [], "mentions": [], "mention_roles": [],
        "timestamp": "2026-12-01T00:00:00+00:00", "edited_timestamp": null,
    })
}

/// Every tracing line (TRACE and up) written while it lives.
#[derive(Clone, Default)]
pub struct Lines(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Lines {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).to_string()
    }
}

pub struct Capture {
    pub lines: Lines,
    _guard: tracing::subscriber::DefaultGuard,
    _second: tracing::Dispatch,
}

/// Capture the current thread's tracing output at TRACE (use with a current-thread runtime).
pub fn capture() -> Capture {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    // A parallel test without a subscriber can switch a callsite off for good; a second
    // registered dispatcher makes its interest the union (as in `channel_info_tests.rs`).
    let second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();
    Capture { lines, _guard: guard, _second: second }
}
