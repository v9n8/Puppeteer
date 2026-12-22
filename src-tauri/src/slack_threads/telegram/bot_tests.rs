//! The Bot API client and the poll loop against a fake Telegram server (axum on 127.0.0.1).
//! No real network, no real token (fake `123456:TEST-…` shapes), no machine secret store.

use super::bot_api::{ApiError, BotApi, BotApiConfig, ALLOWED_UPDATES, MAX_BODY_BYTES};
use super::bot_poll::TelegramBotsState;
use super::bot_store;
use super::bot_tokens::{BotTokens, FakeTokens};
use crate::db::Db;
use crate::slack_threads::tests::{memory_db, offline_state, Tokens};
use crate::slack_threads::SlackThreadsState;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const TOKEN: &str = "123456:TEST-token-one";
pub(crate) const BOT: &str = "123456";
pub(crate) const TOKEN2: &str = "777000:TEST-token-two";
pub(crate) const BOT2: &str = "777000";
/// Bot API id of the test supergroup; its peer is `1234567890`.
pub(crate) const CHAT: i64 = -1001234567890;
pub(crate) const PEER: &str = "1234567890";
pub(crate) const UNIT: Duration = Duration::from_millis(20);

pub(crate) enum Reply {
    Json(u16, Value),
    Redirect,
    Big,
}

pub(crate) struct Req {
    pub token: String,
    pub method: String,
    pub body: Value,
    pub at: Instant,
}

#[derive(Default)]
pub(crate) struct TgData {
    pub requests: Vec<Req>,
    in_flight: HashMap<String, usize>,
    /// Two requests of one token were in flight at once.
    pub overlapped: bool,
    /// token → `getMe` result (a token not here answers 401).
    pub me: HashMap<String, Value>,
    /// `"<token>/<method>"` → answers to give, in order; then the default one.
    pub replies: HashMap<String, VecDeque<Reply>>,
    /// How long an empty `getUpdates` waits (a long poll).
    pub hold: Duration,
}

#[derive(Clone)]
pub(crate) struct FakeTg {
    pub data: Arc<Mutex<TgData>>,
    pub base: String,
}

/// Decrements the in-flight count even when the client drops the request.
struct Flight(Arc<Mutex<TgData>>, String);

impl Drop for Flight {
    fn drop(&mut self) {
        if let Ok(mut d) = self.0.lock() {
            *d.in_flight.entry(self.1.clone()).or_default() -= 1;
        }
    }
}

fn ok(result: Value) -> Reply {
    Reply::Json(200, json!({ "ok": true, "result": result }))
}

pub(crate) fn error(code: u16, extra: Value) -> Reply {
    let mut body = json!({ "ok": false, "error_code": code, "description": format!("Error {code}") });
    if let Value::Object(m) = extra {
        for (k, v) in m {
            body[k] = v;
        }
    }
    Reply::Json(code, body)
}

async fn handle(State(tg): State<Arc<Mutex<TgData>>>, Path((bot, method)): Path<(String, String)>, body: Bytes) -> Response {
    let token = bot.strip_prefix("bot").unwrap_or("").to_string();
    let (reply, hold, _flight) = {
        let mut d = tg.lock().unwrap();
        d.requests.push(Req {
            token: token.clone(),
            method: method.clone(),
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
            at: Instant::now(),
        });
        let n = {
            let n = d.in_flight.entry(token.clone()).or_default();
            *n += 1;
            *n
        };
        if n > 1 {
            d.overlapped = true;
        }
        let queued = d.replies.get_mut(&format!("{token}/{method}")).and_then(VecDeque::pop_front);
        let reply = queued.unwrap_or_else(|| match method.as_str() {
            "getMe" => d.me.get(&token).cloned().map_or_else(|| error(401, json!({})), ok),
            "getUpdates" => ok(json!([])),
            _ => error(404, json!({})),
        });
        (reply, d.hold, Flight(tg.clone(), token.clone()))
    };
    let empty_poll = method == "getUpdates" && matches!(&reply, Reply::Json(200, v) if v["result"] == json!([]));
    if empty_poll && !hold.is_zero() {
        tokio::time::sleep(hold).await;
    }
    match reply {
        Reply::Json(status, v) => (axum::http::StatusCode::from_u16(status).unwrap(), axum::Json(v)).into_response(),
        Reply::Redirect => (axum::http::StatusCode::FOUND, [("location", format!("/bot{token}/{method}"))]).into_response(),
        Reply::Big => {
            let mut body = br#"{"ok":true,"result":["#.to_vec();
            body.resize(MAX_BODY_BYTES + 1, b' ');
            body.extend_from_slice(b"]}");
            ([("content-type", "application/json")], body).into_response()
        }
    }
}

impl FakeTg {
    pub async fn start() -> FakeTg {
        let data = Arc::new(Mutex::new(TgData::default()));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let app = Router::new().route("/:bot/:method", post(handle)).with_state(data.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        FakeTg { data, base }
    }

    pub fn cfg(&self) -> BotApiConfig {
        BotApiConfig {
            api_base: self.base.clone(),
            trusted_test_origin: Some(self.base.clone()),
            wait_unit: UNIT,
            request_timeout: Duration::from_secs(30),
            get_me_timeout: Duration::from_secs(5),
            ..Default::default()
        }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut TgData) -> R) -> R {
        f(&mut self.data.lock().unwrap())
    }

    pub fn bot(&self, token: &str, id: i64, username: &str) {
        self.with(|d| d.me.insert(token.into(), json!({ "id": id, "is_bot": true, "first_name": "B", "username": username })));
    }

    pub fn push(&self, token: &str, method: &str, reply: Reply) {
        self.with(|d| d.replies.entry(format!("{token}/{method}")).or_default().push_back(reply));
    }

    pub fn updates(&self, token: &str, updates: Vec<Value>) {
        self.push(token, "getUpdates", ok(Value::Array(updates)));
    }

    pub fn count(&self, token: &str, method: &str) -> usize {
        self.with(|d| d.requests.iter().filter(|r| r.token == token && r.method == method).count())
    }

    pub fn total(&self) -> usize {
        self.with(|d| d.requests.len())
    }

    /// `getUpdates` bodies and start times of `token`.
    pub fn polls(&self, token: &str) -> Vec<(Value, Instant)> {
        self.with(|d| {
            d.requests.iter().filter(|r| r.token == token && r.method == "getUpdates").map(|r| (r.body.clone(), r.at)).collect()
        })
    }
}

/// A group message update (`reply_to` / `topic` optional).
pub(crate) fn group_msg(update_id: i64, id: i64, date: i64, text: &str, reply_to: Option<i64>) -> Value {
    let mut m = json!({ "message_id": id, "date": date, "text": text,
        "chat": { "id": CHAT, "type": "supergroup", "title": "Test group", "username": "test_group" },
        "from": { "id": 42, "first_name": "Ann" } });
    if let Some(r) = reply_to {
        m["reply_to_message"] = json!({ "message_id": r, "date": date, "chat": m["chat"].clone() });
    }
    json!({ "update_id": update_id, "message": m })
}

pub(crate) fn member_update(update_id: i64, status: &str) -> Value {
    json!({ "update_id": update_id, "my_chat_member": {
        "chat": { "id": CHAT, "type": "supergroup", "title": "Test group" },
        "from": { "id": 42, "first_name": "Ann" }, "date": 1,
        "old_chat_member": { "status": "left", "user": { "id": 123456, "is_bot": true, "first_name": "B" } },
        "new_chat_member": { "status": status, "user": { "id": 123456, "is_bot": true, "first_name": "B" } } } })
}

/// Poll `f` every 10 ms for up to 5 s.
pub(crate) async fn eventually(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f()
}

pub(crate) struct PollEnv {
    pub db: Db,
    pub threads: SlackThreadsState,
    pub bots: TelegramBotsState,
    pub tokens: Arc<FakeTokens>,
}

pub(crate) async fn poll_env(tg: &FakeTg) -> PollEnv {
    let db = memory_db().await;
    crate::commands::settings::set_setting(&db, "feature.integrations.telegram", "true").await.unwrap();
    let app_data = std::env::temp_dir().join(format!("puppeteer-tgbot-{}", uuid::Uuid::new_v4()));
    let threads = offline_state(&db, &app_data, &Tokens::default());
    let tokens = Arc::new(FakeTokens::default());
    let bots = TelegramBotsState::new(tg.cfg(), tokens.clone() as Arc<dyn BotTokens>);
    PollEnv { db, threads, bots, tokens }
}

impl PollEnv {
    pub async fn add_row(&self, id: &str, token: &str) {
        bot_store::upsert_bot(&self.db, id, "test_bot", chrono::Utc::now()).await.unwrap();
        self.tokens.map.lock().unwrap().insert(id.into(), token.into());
    }

    pub async fn set_on(&self, on: bool) {
        crate::commands::settings::set_setting(&self.db, "feature.integrations.telegram", &on.to_string()).await.unwrap();
    }

    pub async fn bot_field(&self, sql: &str, id: &str) -> Option<String> {
        sqlx::query_scalar(sql).bind(id).fetch_one(&self.db).await.unwrap()
    }
}

// ---- client -------------------------------------------------------------------

#[tokio::test]
async fn get_me_hits_the_token_path_once() {
    let tg = FakeTg::start().await;
    tg.bot(TOKEN, 123456, "test_bot");
    let me = BotApi::new(&tg.cfg()).get_me(TOKEN).await.unwrap();
    assert_eq!((me.id, me.is_bot, me.username.as_deref()), (123456, true, Some("test_bot")));
    assert_eq!(tg.count(TOKEN, "getMe"), 1);
    assert_eq!(tg.total(), 1);
    assert_eq!(BotApi::new(&tg.cfg()).get_me(TOKEN2).await.unwrap_err(), ApiError::InvalidToken);
}

#[tokio::test]
async fn malformed_tokens_send_nothing() {
    let tg = FakeTg::start().await;
    let api = BotApi::new(&tg.cfg());
    for bad in ["abc", "123:", ":x", "123 :x", "1:a b"] {
        assert_eq!(api.get_me(bad).await.unwrap_err(), ApiError::InvalidToken, "{bad}");
    }
    assert_eq!(tg.total(), 0);
}

#[test]
fn an_untrusted_base_falls_back_to_telegram() {
    // A base that is not the trusted test origin is never used: the token cannot go elsewhere.
    let cfg = BotApiConfig { api_base: "http://127.0.0.1:9".into(), trusted_test_origin: None, ..Default::default() };
    assert_eq!(BotApi::new(&cfg).base(), super::bot_api::API_ORIGIN);
    let cfg = BotApiConfig { api_base: "http://evil.example".into(), trusted_test_origin: Some("http://127.0.0.1:9".into()), ..cfg };
    assert_eq!(BotApi::new(&cfg).base(), super::bot_api::API_ORIGIN);
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let tg = FakeTg::start().await;
    tg.bot(TOKEN, 123456, "test_bot");
    tg.push(TOKEN, "getMe", Reply::Redirect);
    let err = BotApi::new(&tg.cfg()).get_me(TOKEN).await.unwrap_err();
    assert!(matches!(err, ApiError::Network(_)), "{err:?}");
    assert_eq!(tg.total(), 1, "the redirect target was not asked");
}

#[tokio::test]
async fn a_body_over_10_mib_is_a_network_error() {
    let tg = FakeTg::start().await;
    tg.push(TOKEN, "getUpdates", Reply::Big);
    let err = BotApi::new(&tg.cfg()).get_updates(TOKEN, 0).await.unwrap_err();
    assert_eq!(err, ApiError::Network("answer too large"));
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn errors_and_logs_never_hold_the_token() {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();

    let tg = FakeTg::start().await;
    let secret = "TEST-token-one";
    let mut seen: Vec<String> = Vec::new();
    // Connection refused: a trusted origin with nothing listening.
    let closed = BotApiConfig { api_base: "http://127.0.0.1:9".into(), trusted_test_origin: Some("http://127.0.0.1:9".into()), ..tg.cfg() };
    seen.push(format!("{:?} {}", BotApi::new(&closed).get_me(TOKEN).await.unwrap_err(), BotApi::new(&closed).get_me(TOKEN).await.unwrap_err().coded()));
    tg.push(TOKEN, "getUpdates", error(409, json!({})));
    tg.push(TOKEN, "getUpdates", error(429, json!({ "parameters": { "retry_after": 1 } })));
    tg.push(TOKEN, "getUpdates", error(500, json!({})));
    tg.push(TOKEN, "getUpdates", Reply::Big);
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.count(TOKEN, "getUpdates") >= 5).await);
    env.bots.stop(BOT);
    let api = BotApi::new(&tg.cfg());
    for reply in [error(409, json!({})), error(500, json!({}))] {
        tg.push(TOKEN, "getUpdates", reply);
        let e = api.get_updates(TOKEN, 0).await.unwrap_err();
        seen.push(format!("{e:?} {}", e.coded()));
    }
    seen.push(format!("{:?}", env.bot_field("SELECT last_error FROM telegram_bots WHERE id = ?", BOT).await));
    let log = String::from_utf8_lossy(&lines.0.lock().unwrap()).to_string();
    assert!(log.contains("telegram_poll_error"), "the failures are logged: {log}");
    seen.push(log);
    for text in &seen {
        assert!(!text.contains(secret), "{text}");
        assert!(!text.contains("/bot123456"), "{text}");
    }
}

// ---- poll loop ----------------------------------------------------------------

#[tokio::test]
async fn polls_with_offset_timeout_and_allowed_updates() {
    let tg = FakeTg::start().await;
    tg.updates(TOKEN, vec![member_update(40, "member"), group_msg(41, 5, 1_700_000_000, "hi", None)]);
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() >= 2).await);
    let polls = tg.polls(TOKEN);
    assert_eq!(polls[0].0["offset"], 0);
    assert_eq!(polls[1].0["offset"], 42, "last update_id + 1");
    assert_eq!(polls[1].0["timeout"], 50);
    assert_eq!(polls[1].0["allowed_updates"], json!(ALLOWED_UPDATES));
    assert_eq!(bot_store::offset(&env.db, BOT).await.unwrap(), 42);
    env.bots.stop(BOT);
}

#[tokio::test]
async fn offset_survives_a_restart() {
    let tg = FakeTg::start().await;
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    sqlx::query("UPDATE telegram_bots SET next_offset = 77").execute(&env.db).await.unwrap();
    // A new state (an app restart) over the same DB starts from the stored offset.
    let again = TelegramBotsState::new(tg.cfg(), env.tokens.clone() as Arc<dyn BotTokens>);
    again.reconcile(&env.threads).await;
    assert!(eventually(|| !tg.polls(TOKEN).is_empty()).await);
    assert_eq!(tg.polls(TOKEN)[0].0["offset"], 77);
    again.stop(BOT);
}

#[tokio::test]
async fn one_loop_per_bot() {
    let tg = FakeTg::start().await;
    tg.with(|d| d.hold = Duration::from_millis(150));
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.add_row(BOT2, TOKEN2).await;
    tokio::join!(env.bots.reconcile(&env.threads), env.bots.reconcile(&env.threads));
    env.bots.reconcile(&env.threads).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(tg.count(TOKEN, "getUpdates") >= 2 && tg.count(TOKEN2, "getUpdates") >= 2);
    assert!(!tg.with(|d| d.overlapped), "two requests of one token were in flight at once");
    env.bots.stop(BOT);
    env.bots.stop(BOT2);
}

#[tokio::test]
async fn waits_exactly_retry_after_on_429() {
    let tg = FakeTg::start().await;
    tg.push(TOKEN, "getUpdates", error(429, json!({ "parameters": { "retry_after": 3 } })));
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() >= 3).await, "polling continues");
    let p = tg.polls(TOKEN);
    assert!(p[1].1 - p[0].1 >= UNIT * 3, "{:?}", p[1].1 - p[0].1);
    assert!(p[2].1 - p[1].1 >= UNIT, "never more than one request per unit");
    env.bots.stop(BOT);
}

#[tokio::test]
async fn backoff_doubles_between_failures() {
    let tg = FakeTg::start().await;
    for _ in 0..3 {
        tg.push(TOKEN, "getUpdates", error(500, json!({})));
    }
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() >= 5).await);
    let p = tg.polls(TOKEN);
    for (i, units) in [(1, 1u32), (2, 2), (3, 4)] {
        assert!(p[i].1 - p[i - 1].1 >= UNIT * units, "gap {i}: {:?}", p[i].1 - p[i - 1].1);
    }
    assert_eq!(env.bot_field("SELECT last_error FROM telegram_bots WHERE id = ?", BOT).await, None, "reset after a success");
    env.bots.stop(BOT);
}

#[tokio::test]
async fn prop_off_aborts_and_sends_nothing_within_1s() {
    let tg = FakeTg::start().await;
    tg.with(|d| d.hold = Duration::from_secs(10));
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() == 1).await, "a long poll is in flight");
    env.set_on(false).await;
    env.bots.reconcile(&env.threads).await;
    assert!(!env.bots.is_polling(BOT));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(tg.polls(TOKEN).len(), 1);
    env.set_on(true).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() == 2).await, "on again: polls again");
    env.bots.stop(BOT);
}

#[tokio::test]
async fn prop_off_means_no_request() {
    let tg = FakeTg::start().await;
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.set_on(false).await;
    env.bots.reconcile(&env.threads).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(tg.total(), 0);
    assert!(!env.bots.is_polling(BOT));
}

#[tokio::test]
async fn conflict_shows_and_retries() {
    let tg = FakeTg::start().await;
    tg.with(|d| d.hold = Duration::from_secs(10));
    tg.push(TOKEN, "getUpdates", error(409, json!({})));
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() >= 2).await, "retried");
    // The second poll is held open: the conflict is still what the row shows.
    assert_eq!(
        env.bot_field("SELECT last_error FROM telegram_bots WHERE id = ?", BOT).await.as_deref(),
        Some(super::TELEGRAM_BOT_CONFLICT)
    );
    assert_eq!(tg.with(|d| d.requests.iter().filter(|r| r.method != "getUpdates").count()), 0, "no webhook call");
    env.bots.stop(BOT);
}

async fn is_stopped(db: &Db) -> bool {
    sqlx::query_scalar("SELECT stopped FROM telegram_bots WHERE id = ?").bind(BOT).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn revoked_token_stops_the_loop_until_validate() {
    let tg = FakeTg::start().await;
    tg.push(TOKEN, "getUpdates", error(401, json!({})));
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    let end = Instant::now() + Duration::from_secs(5);
    while !is_stopped(&env.db).await && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(is_stopped(&env.db).await);
    assert!(eventually(|| !env.bots.is_polling(BOT)).await);
    tokio::time::sleep(UNIT * 5).await;
    assert_eq!(tg.polls(TOKEN).len(), 1);
    // A reconcile alone does not restart it.
    env.bots.reconcile(&env.threads).await;
    tokio::time::sleep(UNIT * 5).await;
    assert_eq!(tg.polls(TOKEN).len(), 1);
    tg.bot(TOKEN, 123456, "test_bot");
    let team = super::bots::validate(&env.threads, &env.bots, BOT).await.unwrap();
    assert_eq!(team, "@test_bot");
    assert!(eventually(|| tg.polls(TOKEN).len() >= 2).await, "polls again after Validate");
    env.bots.stop(BOT);
}

#[tokio::test]
async fn oversize_body_keeps_the_offset() {
    let tg = FakeTg::start().await;
    tg.push(TOKEN, "getUpdates", Reply::Big);
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    sqlx::query("UPDATE telegram_bots SET next_offset = 5").execute(&env.db).await.unwrap();
    env.bots.reconcile(&env.threads).await;
    assert!(eventually(|| tg.polls(TOKEN).len() >= 2).await);
    let p = tg.polls(TOKEN);
    assert_eq!((p[0].0["offset"].clone(), p[1].0["offset"].clone()), (json!(5), json!(5)));
    env.bots.stop(BOT);
}

#[tokio::test]
async fn a_bot_without_token_never_polls() {
    let tg = FakeTg::start().await;
    let env = poll_env(&tg).await;
    bot_store::upsert_bot(&env.db, BOT, "test_bot", chrono::Utc::now()).await.unwrap();
    env.bots.reconcile(&env.threads).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(tg.total(), 0);
    assert_eq!(
        env.bot_field("SELECT last_error FROM telegram_bots WHERE id = ?", BOT).await.as_deref(),
        Some(super::NO_TOKEN)
    );
}

#[tokio::test]
async fn a_reconcile_during_remove_starts_no_loop() {
    let tg = FakeTg::start().await;
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.bots.reconcile(&env.threads).await;
    assert!(env.bots.is_polling(BOT));
    // A slow store: the remove waits in its token delete while another action reconciles.
    env.tokens.delete_delay_ms.store(300, std::sync::atomic::Ordering::SeqCst);
    let (bots, threads) = (env.bots.clone(), env.threads.clone());
    let removing = tokio::spawn(async move { super::bots::remove(&threads, &bots, BOT).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    env.bots.reconcile(&env.threads).await;
    removing.await.unwrap().unwrap();
    assert!(!env.bots.is_polling(BOT), "the removed bot got a new loop");
    let n = tg.polls(TOKEN).len();
    tokio::time::sleep(UNIT * 10).await;
    assert_eq!(tg.polls(TOKEN).len(), n, "nothing polls a removed bot");
}

// ---- store limits ---------------------------------------------------------------

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn pending_chats_stop_at_the_cap_and_known_chats_still_update() {
    let tg = FakeTg::start().await;
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    let now = chrono::Utc::now();
    let joined = |u: i64, chat: i64| {
        let mut v = member_update(u, "member");
        v["my_chat_member"]["chat"]["id"] = json!(chat);
        v
    };
    let cap = bot_store::MAX_PENDING_CHATS;
    assert_eq!(cap, 100);
    let updates: Vec<Value> = (0..=cap).map(|i| joined(i + 1, -100_000 - i)).collect();
    bot_store::apply_batch(&env.db, BOT, &updates, now).await.unwrap();
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM telegram_bot_chats").await, cap, "the chat past the cap is not recorded");
    assert_eq!(bot_store::offset(&env.db, BOT).await.unwrap(), cap + 2, "its update is still confirmed");
    // A known chat still updates; ignoring one frees a place for a new chat.
    let mut renamed = joined(200, -100_000);
    renamed["my_chat_member"]["chat"]["title"] = json!("Renamed");
    bot_store::apply_batch(&env.db, BOT, &[renamed], now).await.unwrap();
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM telegram_bot_chats WHERE title = 'Renamed'").await, 1);
    assert!(bot_store::list_bots(&env.db).await.unwrap()[0].pending_full, "the cap is shown on the bot row");
    bot_store::set_chat_state(&env.db, BOT, -100_000, bot_store::IGNORED, now).await.unwrap();
    bot_store::apply_batch(&env.db, BOT, &[joined(201, -100_000 - cap)], now).await.unwrap();
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM telegram_bot_chats").await, cap + 1);
    assert!(bot_store::list_bots(&env.db).await.unwrap()[0].pending_full);
}

#[tokio::test]
async fn an_unreadable_store_at_start_is_retried_until_it_reads() {
    let tg = FakeTg::start().await;
    let env = poll_env(&tg).await;
    env.add_row(BOT, TOKEN).await;
    env.tokens.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    env.bots.reconcile(&env.threads).await;
    let unavailable = Some(super::SECRET_STORE_UNAVAILABLE.to_string());
    let end = Instant::now() + Duration::from_secs(5);
    while env.bot_field("SELECT last_error FROM telegram_bots WHERE id = ?", BOT).await != unavailable && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(env.bot_field("SELECT last_error FROM telegram_bots WHERE id = ?", BOT).await, unavailable);
    assert_eq!(tg.total(), 0);
    assert!(env.bots.is_polling(BOT), "the loop waits, it does not end");
    // The store reads again (prompt accepted, keyring unlocked): polling starts by itself.
    env.tokens.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(eventually(|| !tg.polls(TOKEN).is_empty()).await, "no user action needed");
    env.bots.stop(BOT);
}

#[tokio::test]
async fn a_client_that_failed_to_build_sends_nothing() {
    let tg = FakeTg::start().await;
    let api = BotApi::without_client(&tg.cfg());
    assert_eq!(api.get_me(TOKEN).await.unwrap_err(), ApiError::Network("client unavailable"));
    assert_eq!(tg.total(), 0);
}
