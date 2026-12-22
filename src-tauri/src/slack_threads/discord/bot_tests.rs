//! The bot (set / validate / delete / list), the command gates and the read-only guards, against
//! the fake Discord with an in-memory token store.

use super::fake::{capture, FakeDiscord, Reply, BOT, BOT2, GUILD, THREAD, TOKEN, TOKEN2};
use super::token::FakeToken;
use super::{INTENT_OFF, INVALID_TOKEN, NO_TOKEN, SECRET_STORE_UNAVAILABLE};
use crate::commands::discord_bot as cmd;
use crate::db::Db;
use crate::slack_threads::api::HttpConfig;
use crate::slack_threads::tests::{memory_db, set_slack, RecEvents, Tokens};
use crate::slack_threads::translate::tests::FakeEngine;
use crate::slack_threads::{sources, store, SlackCtx, SlackThreadsState};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) struct Env {
    pub fake: FakeDiscord,
    pub tokens: Arc<FakeToken>,
    pub state: SlackThreadsState,
    pub db: Db,
    pub dir: PathBuf,
    pub engine: Arc<FakeEngine>,
}

impl Env {
    /// Discord on, Slack on (`memory_db`), a bot token stored, the guild and its channels served.
    pub async fn new() -> Env {
        let db = memory_db().await;
        set_discord(&db, true).await;
        let fake = FakeDiscord::start().await;
        fake.guild();
        fake.bot(BOT, "reader", true, 3);
        let tokens = Arc::new(FakeToken::with(TOKEN));
        let dir = std::env::temp_dir().join(format!("puppeteer-discord-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Arc::new(FakeEngine::new());
        let http = HttpConfig {
            api_base: "http://127.0.0.1:9/api/".into(),
            trusted_test_origin: Some(fake.origin.clone()),
            wait_unit: super::fake::UNIT,
            ..Default::default()
        };
        let mut ctx = SlackCtx::new(db.clone(), dir.clone(), Arc::new(RecEvents::default()), Tokens::default().lookup(), http, engine.clone());
        ctx.discord = fake.deps(tokens.clone());
        Env { state: SlackThreadsState::new(ctx), fake, tokens, db, dir, engine }
    }

    pub async fn bot_row(&self) -> Option<(String, String, Option<i64>, Option<bool>, Option<String>)> {
        sqlx::query_as("SELECT id, name, guild_count, intent_on, last_error FROM discord_bots")
            .fetch_optional(&self.db)
            .await
            .unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(super) async fn set_discord(db: &Db, on: bool) {
    crate::commands::settings::set_setting(db, "feature.integrations.discord", &on.to_string()).await.unwrap();
}

/// A stored Discord thread row (`ready`, no messages).
pub(super) async fn discord_row(db: &Db, id: &str) {
    sqlx::query(
        "INSERT INTO slack_threads (id, title, created_at, updated_at, channel_id, thread_ts, thread_url, \
         fetch_status, source, translate) VALUES (?, 'Discord thread', 'c', 'c', ?, ?, ?, 'ready', 'discord', 0)",
    )
    .bind(id)
    .bind(super::channel_key(THREAD))
    .bind(super::snowflake_ts(THREAD))
    .bind(super::link::canonical(GUILD, THREAD))
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn set_calls_three_gets_once_and_returns_no_token() {
    let env = Env::new().await;
    env.tokens.token.lock().unwrap().take();
    let info = cmd::set_token(&env.state, &format!("  Bot {TOKEN}  ")).await.unwrap();
    assert_eq!((info.id.as_str(), info.name.as_str(), info.guild_count, info.intent_on), ("900000000000000001", "reader", 3, true));
    let paths: Vec<String> = env.fake.requests().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths, ["users/@me", "applications/@me", "users/@me/guilds?limit=200"]);
    assert!(env.fake.requests().iter().all(|r| r.auth.as_deref() == Some(&*format!("Bot {TOKEN}"))));
    assert_eq!(env.tokens.stored().as_deref(), Some(TOKEN), "stored without the prefix");
    let answer = serde_json::to_value(&info).unwrap();
    assert_eq!(answer, json!({ "id": "900000000000000001", "name": "reader", "guildCount": 3, "guildsMore": false, "intentOn": true }));
}

#[tokio::test(flavor = "current_thread")]
async fn token_absent_from_db_trace_and_response() {
    let cap = capture();
    let env = Env::new().await;
    let info = cmd::set_token(&env.state, TOKEN).await.unwrap();
    let listed = cmd::list(&env.state).await.unwrap();
    let validated = cmd::validate(&env.state, &info.id).await.unwrap();
    assert!(listed[0].has_token);
    let mut dump = String::new();
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table'").fetch_all(&env.db).await.unwrap();
    for t in tables {
        let cols: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info(?)").bind(&t).fetch_all(&env.db).await.unwrap();
        if cols.is_empty() {
            continue;
        }
        let row = cols.iter().map(|c| format!("quote(\"{c}\")")).collect::<Vec<_>>().join(" || ',' || ");
        let rows: Vec<String> = sqlx::query_scalar(&format!("SELECT {row} FROM \"{t}\"")).fetch_all(&env.db).await.unwrap();
        dump.push_str(&rows.join("\n"));
    }
    let texts = [
        dump,
        cap.lines.text(),
        serde_json::to_string(&info).unwrap(),
        serde_json::to_string(&listed).unwrap(),
        validated.team,
    ];
    for text in texts {
        assert!(!text.contains("token-one"), "{text}");
    }
}

#[tokio::test]
async fn malformed_token_sends_nothing() {
    let env = Env::new().await;
    let long = "a.b.".repeat(60);
    for bad in ["", "TEST TEST", "TESTTEST", "TEST.TÉST.x", long.as_str()] {
        let e = cmd::set_token(&env.state, bad).await.unwrap_err();
        assert!(e.starts_with(INVALID_TOKEN), "{bad}: {e}");
    }
    assert!(env.fake.requests().is_empty());
}

#[tokio::test]
async fn rejected_token_keeps_the_previous_one() {
    let env = Env::new().await;
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    env.fake.fix("users/@me", Reply::error(401, 0));
    let e = cmd::set_token(&env.state, TOKEN2).await.unwrap_err();
    assert!(e.starts_with(INVALID_TOKEN), "{e}");
    assert_eq!(env.tokens.stored().as_deref(), Some(TOKEN));
    assert_eq!(env.bot_row().await.map(|r| r.0), Some(BOT.to_string()));
    // A user account (not a bot) is refused the same way.
    env.fake.fix("users/@me", Reply::ok(json!({ "id": "1", "username": "me", "bot": false })));
    assert!(cmd::set_token(&env.state, TOKEN2).await.unwrap_err().starts_with(INVALID_TOKEN));
    assert_eq!(env.tokens.stored().as_deref(), Some(TOKEN));
}

#[tokio::test]
async fn unavailable_store_fails_naming_it_and_writes_no_row() {
    let env = Env::new().await;
    env.tokens.fail.store(true, Ordering::SeqCst);
    let e = cmd::set_token(&env.state, TOKEN).await.unwrap_err();
    assert_eq!(e, format!("{SECRET_STORE_UNAVAILABLE}: {}", crate::secrets::store_name()));
    assert_eq!(env.bot_row().await, None);
    // Nothing under app data holds the token.
    for entry in walk(&env.dir) {
        let bytes = std::fs::read(&entry).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&bytes).contains("token-one"), "{entry:?}");
    }
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[tokio::test]
async fn db_failure_after_set_restores_the_previous_token() {
    let env = Env::new().await;
    sqlx::query("DROP TABLE discord_bots").execute(&env.db).await.unwrap();
    let e = cmd::set_token(&env.state, TOKEN2).await.unwrap_err();
    assert!(e.starts_with("internal"), "{e}");
    assert_eq!(env.tokens.stored().as_deref(), Some(TOKEN), "the previous token is back");
    env.tokens.token.lock().unwrap().take();
    cmd::set_token(&env.state, TOKEN2).await.unwrap_err();
    assert_eq!(env.tokens.stored(), None, "no previous token: cleared");
}

#[tokio::test]
async fn second_bot_replaces_the_first() {
    let env = Env::new().await;
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    env.fake.bot(BOT2, "second", true, 1);
    cmd::set_token(&env.state, TOKEN2).await.unwrap();
    let listed = cmd::list(&env.state).await.unwrap();
    assert_eq!(listed.iter().map(|b| (b.id.as_str(), b.name.as_str())).collect::<Vec<_>>(), [("900000000000000002", "second")]);
    assert_eq!(env.tokens.stored().as_deref(), Some(TOKEN2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_sets_and_delete_end_in_a_serial_state() {
    let env = Env::new().await;
    for _ in 0..8 {
        let s = env.state.clone();
        let a = tokio::spawn({
            let s = s.clone();
            async move { cmd::set_token(&s, TOKEN).await.map(|_| ()) }
        });
        let b = tokio::spawn({
            let s = s.clone();
            async move { cmd::set_token(&s, TOKEN2).await.map(|_| ()) }
        });
        let d = tokio::spawn(async move { cmd::delete(&s, &BOT.to_string()).await });
        for h in [a, b] {
            h.await.unwrap().unwrap();
        }
        // Delete before any set finds no row: `not_found`, nothing cleared.
        if let Err(e) = d.await.unwrap() {
            assert!(e.starts_with("not_found"), "{e}");
        }
        let row = env.bot_row().await;
        let token = env.tokens.stored();
        assert_eq!(row.is_some(), token.is_some(), "row {row:?} and token {token:?} agree");
    }
}

#[tokio::test]
async fn delete_of_a_replaced_bot_keeps_the_new_bot_and_its_token() {
    let env = Env::new().await;
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    env.fake.bot(BOT2, "second", true, 1);
    cmd::set_token(&env.state, TOKEN2).await.unwrap();
    // A window still showing bot A removes it after B replaced it.
    let e = cmd::delete(&env.state, &BOT.to_string()).await.unwrap_err();
    assert!(e.starts_with("not_found"), "{e}");
    assert_eq!(env.bot_row().await.map(|r| r.0), Some(BOT2.to_string()));
    assert_eq!(env.tokens.stored().as_deref(), Some(TOKEN2));
}

#[tokio::test]
async fn validate_reports_servers_200_plus_and_intent() {
    let env = Env::new().await;
    env.fake.bot(BOT, "reader", true, 250);
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    let v = cmd::validate(&env.state, &BOT.to_string()).await.unwrap();
    assert_eq!(v.team, "reader");
    let row = &cmd::list(&env.state).await.unwrap()[0];
    assert_eq!((row.guild_count, row.guilds_more, row.intent_on, row.last_error.as_deref()), (Some(200), true, Some(true), None));
    assert_eq!(env.fake.count("users/@me"), 4, "2 × (me + guilds)");
    // An unknown id is not found, with no request.
    let before = env.fake.requests().len();
    assert!(cmd::validate(&env.state, "1").await.unwrap_err().starts_with("not_found"));
    assert_eq!(env.fake.requests().len(), before);
}

#[tokio::test]
async fn validate_without_token_sends_nothing() {
    let env = Env::new().await;
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    env.tokens.token.lock().unwrap().take();
    let before = env.fake.requests().len();
    let e = cmd::validate(&env.state, &BOT.to_string()).await.unwrap_err();
    assert!(e.starts_with(NO_TOKEN), "{e}");
    assert_eq!(env.fake.requests().len(), before);
    let row = &cmd::list(&env.state).await.unwrap()[0];
    assert!(!row.has_token && !row.token_unreadable);
}

#[tokio::test]
async fn intent_off_is_saved_on_set_and_an_error_on_validate() {
    let env = Env::new().await;
    env.fake.app(false);
    let info = cmd::set_token(&env.state, TOKEN).await.unwrap();
    assert!(!info.intent_on);
    assert_eq!(env.bot_row().await.unwrap().3, Some(false));
    let e = cmd::validate(&env.state, &info.id).await.unwrap_err();
    assert!(e.starts_with(INTENT_OFF), "{e}");
    assert_eq!(env.bot_row().await.unwrap().4.as_deref(), Some(INTENT_OFF));
    // A reset token: the row says so.
    env.fake.fix("users/@me", Reply::error(401, 0));
    cmd::validate(&env.state, &info.id).await.unwrap_err();
    assert_eq!(env.bot_row().await.unwrap().4.as_deref(), Some(INVALID_TOKEN));
}

#[tokio::test]
async fn delete_keeps_threads() {
    let env = Env::new().await;
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    discord_row(&env.db, "d1").await;
    cmd::delete(&env.state, &BOT.to_string()).await.unwrap();
    assert_eq!(env.tokens.stored(), None);
    assert_eq!(env.bot_row().await, None);
    assert_eq!(store::get_summary(&env.db, "d1").await.unwrap().source, "discord");
    let before = env.fake.requests().len();
    env.state.refresh("d1").await.unwrap();
    env.state.run_one("d1", false).await;
    assert_eq!(store::get_summary(&env.db, "d1").await.unwrap().fetch_error_code.as_deref(), Some(NO_TOKEN));
    assert_eq!(env.fake.requests().len(), before, "no request without a token");
}

#[tokio::test]
async fn every_discord_command_refuses_while_off() {
    let env = Env::new().await;
    set_discord(&env.db, false).await;
    let off = "feature_disabled: integrations.discord";
    assert_eq!(cmd::list(&env.state).await.unwrap_err(), off);
    assert_eq!(cmd::set_token(&env.state, TOKEN).await.unwrap_err(), off);
    assert_eq!(cmd::validate(&env.state, "1").await.unwrap_err(), off);
    assert_eq!(cmd::delete(&env.state, "1").await.unwrap_err(), off);
    let url = super::link::canonical(GUILD, THREAD);
    assert_eq!(cmd::add_thread(&env.state, &url, None).await.unwrap_err(), off);
    assert!(env.fake.requests().is_empty());
    assert_eq!(env.tokens.gets.load(Ordering::SeqCst), 0);
    // Slack on does not open them.
    set_slack(&env.db, true).await;
    assert_eq!(cmd::add_thread(&env.state, &url, None).await.unwrap_err(), off);
}

#[tokio::test]
async fn reply_on_a_discord_row_is_refused_before_any_request() {
    let env = Env::new().await;
    discord_row(&env.db, "d1").await;
    let e = env.state.post_reply("d1", "hello").await.unwrap_err();
    assert_eq!(e.code, "reply_unsupported");
    assert!(env.fake.requests().is_empty());
    assert_eq!(env.tokens.gets.load(Ordering::SeqCst), 0, "no token lookup");
    // Slack off: the reply command's own gate refuses first.
    set_slack(&env.db, false).await;
    assert_eq!(sources::require_slack(&env.db).await.unwrap_err(), "feature_disabled: integrations.slack");
}

#[tokio::test]
async fn discord_rows_hidden_while_off() {
    let env = Env::new().await;
    discord_row(&env.db, "d1").await;
    let on = sources::require_shared(&env.db).await.unwrap();
    sources::require_visible(&env.db, "d1", &on).await.unwrap();
    set_discord(&env.db, false).await;
    let on = sources::require_shared(&env.db).await.unwrap();
    assert_eq!(sources::require_visible(&env.db, "d1", &on).await.unwrap_err().code, "not_found");
}

#[tokio::test]
async fn store_failure_on_list_is_not_no_token() {
    let env = Env::new().await;
    cmd::set_token(&env.state, TOKEN).await.unwrap();
    env.tokens.fail.store(true, Ordering::SeqCst);
    let row = &cmd::list(&env.state).await.unwrap()[0];
    assert!(row.token_unreadable && !row.has_token);
    assert_eq!(row.store_name, crate::secrets::store_name());
}
