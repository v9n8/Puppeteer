//! Telegram bots (DV-93) through the DB, the job and the queue: chats and the buffer, add /
//! validate / remove, threads from the buffer, refresh and the reply refusal. The fake Telegram
//! server is `telegram::bot_tests::FakeTg`; the mock Slack server must see no request at all.

use super::*;
use crate::slack_threads::telegram::bot_poll::TelegramBotsState;
use crate::slack_threads::telegram::bot_store::{self, IGNORED, WATCHED};
use crate::slack_threads::telegram::bot_tests::{group_msg, member_update, FakeTg, BOT, CHAT, PEER, TOKEN};
use crate::slack_threads::telegram::bot_threads::{self, Pick, Target};
use crate::slack_threads::telegram::bot_tokens::{BotTokens, FakeTokens};
use crate::slack_threads::telegram::{bots, import};
use chrono::{Duration as Days, Utc};
use sqlx::Row;

pub(super) struct Bot {
    pub(super) env: Env,
    pub(super) tg: FakeTg,
    pub(super) bots: TelegramBotsState,
    pub(super) tokens: Arc<FakeTokens>,
    /// Unix seconds the chat was watched at; message dates count from here.
    pub(super) t0: i64,
}

async fn bot_env(label: &str) -> Bot {
    let env = Env::new(label).await;
    set_prop(&env.db, "telegram", true).await;
    let tg = FakeTg::start().await;
    let tokens = Arc::new(FakeTokens::default());
    let bots = TelegramBotsState::new(tg.cfg(), tokens.clone() as Arc<dyn BotTokens>);
    Bot { env, tg, bots, tokens, t0: 0 }
}

/// A bot row with a token and its group chat, watched since `t0`.
pub(super) async fn watched_env(label: &str) -> Bot {
    let mut b = bot_env(label).await;
    let now = Utc::now();
    bot_store::upsert_bot(&b.env.db, BOT, "test_bot", now).await.unwrap();
    b.tokens.map.lock().unwrap().insert(BOT.into(), TOKEN.into());
    bot_store::apply_batch(&b.env.db, BOT, &[member_update(1, "member")], now).await.unwrap();
    assert!(bot_store::set_chat_state(&b.env.db, BOT, CHAT, WATCHED, now).await.unwrap());
    b.t0 = now.timestamp();
    b
}

impl Bot {
    /// Store updates like the poller does, then queue (and run) the threads they change.
    pub(super) async fn feed(&self, updates: Vec<Value>) {
        let changed = bot_store::apply_batch(&self.env.db, BOT, &updates, Utc::now()).await.unwrap();
        for id in bot_threads::rows_to_refresh(&self.env.db, &changed).await.unwrap() {
            self.env.state.enqueue(&id, false);
        }
        self.run_all().await;
    }

    async fn run_all(&self) {
        while let Some((id, api)) = self.env.state.pop() {
            self.env.state.run_one(&id, api).await;
        }
    }

    pub(super) async fn add_link(&self, link: &str) -> Result<String, CodedError> {
        let r = bot_threads::add(&self.env.state, &Target::Link(link.into()), None).await?;
        self.run_all().await;
        Ok(r.id)
    }

    /// `ts` of the thread's messages, in order.
    pub(super) async fn ts(&self, id: &str) -> Vec<String> {
        sqlx::query_scalar("SELECT ts FROM slack_messages WHERE thread_id = ? ORDER BY seq")
            .bind(id)
            .fetch_all(&self.env.db)
            .await
            .unwrap()
    }

    pub(super) fn at(&self, k: i64) -> i64 {
        self.t0 + k
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.env.db).await.unwrap()
    }
}

pub(super) fn ts(date: i64, id: i64) -> String {
    format!("{date}.{id:010}")
}

/// The default chain: root 10, 11 → 10, 12 alone, 14 → 11.
pub(super) async fn seed_chain(b: &Bot) {
    b.feed(vec![
        group_msg(2, 10, b.at(1), "root <b>", None),
        group_msg(3, 11, b.at(2), "reply 11", Some(10)),
        group_msg(4, 12, b.at(3), "alone", None),
        group_msg(5, 14, b.at(4), "reply 14", Some(11)),
    ])
    .await;
}

// ---- chats and buffer -----------------------------------------------------------

#[tokio::test]
async fn migration_refuses_an_unknown_chat_state() {
    let b = bot_env("tgb-state").await;
    bot_store::upsert_bot(&b.env.db, BOT, "x", Utc::now()).await.unwrap();
    let r = sqlx::query("INSERT INTO telegram_bot_chats (bot_id, chat_id, peer, state) VALUES (?, 1, '1', 'bogus')")
        .bind(BOT)
        .execute(&b.env.db)
        .await;
    assert!(r.is_err());
}

#[tokio::test]
async fn pending_chat_stores_no_message_but_offset_advances() {
    let b = bot_env("tgb-pending").await;
    bot_store::upsert_bot(&b.env.db, BOT, "test_bot", Utc::now()).await.unwrap();
    let now = Utc::now();
    bot_store::apply_batch(&b.env.db, BOT, &[member_update(1, "member"), group_msg(2, 5, now.timestamp(), "hi", None)], now)
        .await
        .unwrap();
    let chats = bot_store::list_chats(&b.env.db, BOT, now).await.unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!((chats[0].state.as_str(), chats[0].title.as_str(), chats[0].peer.as_str()), ("pending", "Test group", PEER));
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_messages").await, 0);
    assert_eq!(bot_store::offset(&b.env.db, BOT).await.unwrap(), 3);
}

#[tokio::test]
async fn private_chats_and_channel_posts_list_nothing() {
    let b = bot_env("tgb-private").await;
    bot_store::upsert_bot(&b.env.db, BOT, "test_bot", Utc::now()).await.unwrap();
    let dm = json!({ "update_id": 1, "message": { "message_id": 1, "date": 1, "text": "hi",
        "chat": { "id": 42, "type": "private", "first_name": "Ann" }, "from": { "id": 42, "first_name": "Ann" } } });
    let post = json!({ "update_id": 2, "channel_post": { "message_id": 1, "date": 1, "text": "news",
        "chat": { "id": -100777, "type": "channel", "title": "News" } } });
    let chan = json!({ "update_id": 3, "message": { "message_id": 2, "date": 1, "text": "x",
        "chat": { "id": -100778, "type": "channel", "title": "News" } } });
    bot_store::apply_batch(&b.env.db, BOT, &[dm, post, chan], Utc::now()).await.unwrap();
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_chats").await, 0);
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_messages").await, 0);
    assert_eq!(bot_store::offset(&b.env.db, BOT).await.unwrap(), 4);
}

#[tokio::test]
async fn offset_and_messages_commit_together() {
    let b = watched_env("tgb-tx").await;
    sqlx::query(
        "CREATE TRIGGER boom BEFORE INSERT ON telegram_bot_messages WHEN NEW.message_id = 6 \
         BEGIN SELECT RAISE(ABORT, 'boom'); END",
    )
    .execute(&b.env.db)
    .await
    .unwrap();
    let before = bot_store::offset(&b.env.db, BOT).await.unwrap();
    let batch = [group_msg(10, 5, b.at(1), "a", None), group_msg(11, 6, b.at(2), "b", None)];
    assert!(bot_store::apply_batch(&b.env.db, BOT, &batch, Utc::now()).await.is_err());
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_messages").await, 0);
    assert_eq!(bot_store::offset(&b.env.db, BOT).await.unwrap(), before);
}

#[tokio::test]
async fn watch_keeps_only_messages_dated_after_it() {
    let b = watched_env("tgb-watch").await;
    b.feed(vec![group_msg(2, 5, b.at(-120), "before", None), group_msg(3, 6, b.at(-30), "clock slack", None), group_msg(4, 7, b.at(5), "after", None)])
        .await;
    let ids: Vec<i64> = sqlx::query_scalar("SELECT message_id FROM telegram_bot_messages ORDER BY message_id")
        .fetch_all(&b.env.db)
        .await
        .unwrap();
    assert_eq!(ids, [6, 7]);
}

#[tokio::test]
async fn ignore_and_unwatch_delete_the_chat_buffer() {
    let b = watched_env("tgb-ignore").await;
    b.feed(vec![group_msg(2, 5, b.at(1), "kept", None)]).await;
    bot_store::set_chat_state(&b.env.db, BOT, CHAT, IGNORED, Utc::now()).await.unwrap();
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_messages").await, 0);
    b.feed(vec![group_msg(3, 6, b.at(2), "dropped", None)]).await;
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_messages").await, 0);
    // Watch again: from that moment on.
    let again = Utc::now() + Days::seconds(100);
    bot_store::set_chat_state(&b.env.db, BOT, CHAT, WATCHED, again).await.unwrap();
    b.feed(vec![group_msg(4, 7, again.timestamp() - 120, "old", None), group_msg(5, 8, again.timestamp() + 1, "new", None)]).await;
    let ids: Vec<i64> = sqlx::query_scalar("SELECT message_id FROM telegram_bot_messages").fetch_all(&b.env.db).await.unwrap();
    assert_eq!(ids, [8]);
}

#[tokio::test]
async fn left_chat_keeps_state_and_buffer() {
    let b = watched_env("tgb-left").await;
    b.feed(vec![group_msg(2, 5, b.at(1), "kept", None), member_update(3, "kicked")]).await;
    let chats = bot_store::list_chats(&b.env.db, BOT, Utc::now()).await.unwrap();
    assert!(chats[0].left);
    assert_eq!(chats[0].state, WATCHED);
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bot_messages").await, 1);
    b.feed(vec![member_update(4, "administrator")]).await;
    assert!(!bot_store::list_chats(&b.env.db, BOT, Utc::now()).await.unwrap()[0].left);
}

#[tokio::test]
async fn edited_message_replaces_buffer_text() {
    let b = watched_env("tgb-edit").await;
    b.feed(vec![group_msg(2, 5, b.at(1), "first", None)]).await;
    let mut edit = group_msg(3, 5, b.at(1), "second", None);
    edit["edited_message"] = edit["message"].take();
    edit["edited_message"]["edit_date"] = json!(b.at(9));
    edit.as_object_mut().unwrap().remove("message");
    b.feed(vec![edit]).await;
    let (text, edited): (String, Option<i64>) =
        sqlx::query_as("SELECT text_mrkdwn, edit_date FROM telegram_bot_messages").fetch_one(&b.env.db).await.unwrap();
    assert_eq!((text.as_str(), edited), ("second", Some(b.at(9))));
}

#[tokio::test]
async fn purge_drops_rows_older_than_30_days_only() {
    let b = watched_env("tgb-purge").await;
    sqlx::query("UPDATE telegram_bot_chats SET watched_at = 0").execute(&b.env.db).await.unwrap();
    let now = Utc::now();
    let old = (now - Days::days(31)).timestamp();
    let young = (now - Days::days(29)).timestamp();
    b.feed(vec![group_msg(2, 5, old, "old", None), group_msg(3, 6, young, "young", None)]).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/5")).await.unwrap();
    assert_eq!(bot_store::purge(&b.env.db, now).await.unwrap(), 1);
    let left: Vec<i64> = sqlx::query_scalar("SELECT message_id FROM telegram_bot_messages").fetch_all(&b.env.db).await.unwrap();
    assert_eq!(left, [6]);
    assert_eq!(b.ts(&id).await, [ts(old, 5)], "an added thread keeps its messages");
}

#[tokio::test]
async fn gap_over_24h_marks_watched_chats_for_7_days() {
    let b = watched_env("tgb-gap").await;
    let t = Utc::now();
    bot_store::record_ok_poll(&b.env.db, BOT, false, t).await.unwrap();
    let later = t + Days::hours(24) + Days::seconds(1);
    bot_store::record_ok_poll(&b.env.db, BOT, false, later).await.unwrap();
    assert!(bot_store::list_chats(&b.env.db, BOT, later).await.unwrap()[0].gap_warning);
    assert!(bot_store::list_chats(&b.env.db, BOT, later + Days::days(6)).await.unwrap()[0].gap_warning);
    assert!(!bot_store::list_chats(&b.env.db, BOT, later + Days::days(7) + Days::seconds(1)).await.unwrap()[0].gap_warning);
}

#[tokio::test]
async fn gap_of_24h_or_less_marks_nothing() {
    let b = watched_env("tgb-nogap").await;
    let t = Utc::now();
    bot_store::record_ok_poll(&b.env.db, BOT, false, t).await.unwrap();
    bot_store::record_ok_poll(&b.env.db, BOT, false, t + Days::hours(24)).await.unwrap();
    assert!(!bot_store::list_chats(&b.env.db, BOT, t + Days::hours(24)).await.unwrap()[0].gap_warning);
    assert!(!bot_store::has_gap(None, t), "the first poll ever is no gap");
    assert!(!bot_store::has_gap(Some(&t.to_rfc3339()), t + Days::hours(24)));
    assert!(bot_store::has_gap(Some(&t.to_rfc3339()), t + Days::hours(24) + Days::seconds(1)));
}

// ---- add / validate / remove ------------------------------------------------------

#[tokio::test]
async fn add_calls_get_me_once_and_returns_no_token() {
    let b = bot_env("tgb-add").await;
    b.tg.bot(TOKEN, 123456, "test_bot");
    let added = bots::add(&b.env.state, &b.bots, &format!("  {TOKEN}\n")).await.unwrap();
    assert_eq!((added.id.as_str(), added.username.as_str()), (BOT, "test_bot"));
    assert_eq!(b.tg.count(TOKEN, "getMe"), 1);
    let json = serde_json::to_value(&added).unwrap();
    let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["id", "username"]);
    assert_eq!(b.tokens.token(BOT).as_deref(), Some(TOKEN));
    b.bots.stop(BOT);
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

/// Every cell of `table` as text.
async fn dump(db: &Db, table: &str) -> String {
    let rows = sqlx::query(&format!("SELECT * FROM {table}")).fetch_all(db).await.unwrap();
    let mut out = String::new();
    for r in rows {
        for i in 0..r.len() {
            if let Ok(Some(v)) = r.try_get::<Option<String>, _>(i) {
                out.push_str(&v);
                out.push('|');
            }
        }
    }
    out
}

#[tokio::test]
async fn token_is_absent_from_db_log_and_response() {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();

    let b = bot_env("tgb-leak").await;
    b.tg.bot(TOKEN, 123456, "test_bot");
    let added = serde_json::to_string(&bots::add(&b.env.state, &b.bots, TOKEN).await.unwrap()).unwrap();
    let failed = bots::add(&b.env.state, &b.bots, "999:TEST-unknown").await.unwrap_err().to_string();
    let validated = bots::validate(&b.env.state, &b.bots, BOT).await.unwrap();
    b.bots.stop(BOT);
    let mut texts = vec![added, failed, validated];
    for table in ["telegram_bots", "telegram_bot_chats", "telegram_bot_messages", "settings", "slack_threads"] {
        texts.push(dump(&b.env.db, table).await);
    }
    texts.push(String::from_utf8_lossy(&lines.0.lock().unwrap()).to_string());
    for t in &texts {
        assert!(!t.contains("TEST-token-one") && !t.contains("TEST-unknown"), "{t}");
    }
}

#[tokio::test]
async fn rejected_or_malformed_token_saves_nothing() {
    let b = bot_env("tgb-reject").await;
    let e = bots::add(&b.env.state, &b.bots, TOKEN).await.unwrap_err();
    assert_eq!(e.code, "telegram_invalid_token", "401");
    assert_eq!(b.tg.total(), 1);
    for bad in ["abc", "123:", "123456 TEST", ":x"] {
        assert_eq!(bots::add(&b.env.state, &b.bots, bad).await.unwrap_err().code, "telegram_invalid_token");
    }
    assert_eq!(b.tg.total(), 1, "a malformed token sends nothing");
    // A token of another bot, or not a bot at all.
    b.tg.bot(TOKEN, 999, "other");
    assert_eq!(bots::add(&b.env.state, &b.bots, TOKEN).await.unwrap_err().code, "telegram_invalid_token");
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bots").await, 0);
    assert!(b.tokens.map.lock().unwrap().is_empty());
}

#[tokio::test]
async fn adding_the_same_bot_twice_keeps_one_row_and_the_new_token() {
    let b = bot_env("tgb-twice").await;
    let newer = "123456:TEST-token-new";
    b.tg.bot(TOKEN, 123456, "test_bot");
    b.tg.bot(newer, 123456, "renamed_bot");
    bots::add(&b.env.state, &b.bots, TOKEN).await.unwrap();
    bots::add(&b.env.state, &b.bots, newer).await.unwrap();
    b.bots.stop(BOT);
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bots").await, 1);
    assert_eq!(b.tokens.token(BOT).as_deref(), Some(newer));
    let rows = bot_store::list_bots(&b.env.db).await.unwrap();
    assert_eq!(rows[0].username, "renamed_bot");
}

#[tokio::test]
async fn unavailable_store_fails_naming_it_and_writes_no_row() {
    let b = bot_env("tgb-store").await;
    b.tg.bot(TOKEN, 123456, "test_bot");
    b.tokens.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let files = |dir: &Path| std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0);
    let before = files(&b.env.app_data);
    let e = bots::add(&b.env.state, &b.bots, TOKEN).await.unwrap_err();
    assert_eq!((e.code.as_str(), e.detail.as_str()), ("secret_store_unavailable", crate::secrets::store_name()));
    assert_eq!(b.count("SELECT COUNT(*) FROM telegram_bots").await, 0);
    assert_eq!(files(&b.env.app_data), before, "no file holds the token");
}

#[tokio::test]
async fn db_failure_after_get_me_removes_the_token() {
    let b = bot_env("tgb-dbfail").await;
    b.tg.bot(TOKEN, 123456, "test_bot");
    for t in ["telegram_bot_messages", "telegram_bot_chats", "telegram_bots"] {
        sqlx::query(&format!("DROP TABLE {t}")).execute(&b.env.db).await.unwrap();
    }
    assert!(bots::add(&b.env.state, &b.bots, TOKEN).await.is_err());
    assert_eq!(b.tokens.token(BOT), None, "the new token is deleted again");
    // With an earlier token, that one is put back.
    b.tokens.map.lock().unwrap().insert(BOT.into(), "123456:TEST-older".into());
    assert!(bots::add(&b.env.state, &b.bots, TOKEN).await.is_err());
    assert_eq!(b.tokens.token(BOT).as_deref(), Some("123456:TEST-older"));
}

#[tokio::test]
async fn validate_without_token_sends_nothing() {
    let b = bot_env("tgb-notoken").await;
    bot_store::upsert_bot(&b.env.db, BOT, "test_bot", Utc::now()).await.unwrap();
    let e = bots::validate(&b.env.state, &b.bots, BOT).await.unwrap_err();
    assert_eq!(e.code, "telegram_no_token");
    assert_eq!(b.tg.total(), 0);
    let listed = bot_store::list_bots(&b.env.db).await.unwrap();
    assert_eq!(listed.len(), 1);
}

#[tokio::test]
async fn remove_stops_polling_and_keeps_threads() {
    let b = watched_env("tgb-remove").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    b.bots.reconcile(&b.env.state).await;
    assert!(b.bots.is_polling(BOT));
    bots::remove(&b.env.state, &b.bots, BOT).await.unwrap();
    assert!(!b.bots.is_polling(BOT));
    assert_eq!(b.tokens.token(BOT), None);
    for t in ["telegram_bots", "telegram_bot_chats", "telegram_bot_messages"] {
        assert_eq!(b.count(&format!("SELECT COUNT(*) FROM {t}")).await, 0, "{t}");
    }
    assert_eq!(b.ts(&id).await.len(), 3, "the added thread stays readable");
}

#[tokio::test]
async fn every_telegram_command_refuses_while_off() {
    let src = include_str!("../../commands/telegram_bots.rs");
    let names = [
        "list_telegram_bots",
        "add_telegram_bot",
        "validate_telegram_bot",
        "remove_telegram_bot",
        "list_telegram_bot_chats",
        "set_telegram_chat_state",
        "list_telegram_recent_chains",
        "add_telegram_bot_thread",
    ];
    for name in names {
        let start = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("{name}"));
        let body = &src[start..];
        let body = &body[body.find(") -> ").unwrap()..];
        let body = &body[body.find('{').unwrap()..];
        assert_eq!(body.lines().nth(1).unwrap_or("").trim(), "telegram_only(&state).await?;", "{name}: the gate comes first");
    }
    assert_eq!(src.matches("#[tauri::command]").count(), names.len());
    assert!(src.contains("features::require(&state.ctx().db, FEATURE)"));
    let db = memory_db().await;
    assert_eq!(
        crate::features::require(&db, crate::slack_threads::telegram::bot_poll::FEATURE).await.unwrap_err(),
        "feature_disabled: integrations.telegram"
    );
}

// ---- threads from the buffer ------------------------------------------------------

#[tokio::test]
async fn link_to_a_reply_adds_the_whole_chain_in_order() {
    let b = watched_env("tgb-chain").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/11")).await.unwrap();
    assert_eq!(b.ts(&id).await, [ts(b.at(1), 10), ts(b.at(2), 11), ts(b.at(4), 14)]);
    let s = store::get_summary(&b.env.db, &id).await.unwrap();
    assert_eq!(s.source, "telegram");
    assert_eq!(s.channel_id.as_deref(), Some(format!("tg:{PEER}").as_str()));
    assert_eq!(s.thread_ts.as_deref(), Some(ts(b.at(1), 10).as_str()));
    assert_eq!(s.thread_url.as_deref(), Some(format!("https://t.me/c/{PEER}/10").as_str()));
    assert_eq!(b.env.status(&id).await.0, "ready");
    let text: String = sqlx::query_scalar("SELECT text_raw FROM slack_messages WHERE thread_id = ? AND seq = 0")
        .bind(&id)
        .fetch_one(&b.env.db)
        .await
        .unwrap();
    assert_eq!(text, "root &lt;b&gt;");
    assert!(b.env.mock.requests("/").is_empty());
}

#[tokio::test]
async fn a_new_reply_updates_the_added_thread() {
    let b = watched_env("tgb-live").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    b.feed(vec![group_msg(6, 15, b.at(5), "reply 15", Some(14))]).await;
    assert_eq!(b.ts(&id).await.last().cloned(), Some(ts(b.at(5), 15)));
}

#[tokio::test]
async fn a_new_reply_reaches_the_thread_through_the_poller() {
    let b = watched_env("tgb-poller").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    let offset = bot_store::offset(&b.env.db, BOT).await.unwrap();
    b.tg.updates(TOKEN, vec![group_msg(offset, 15, b.at(5), "reply 15", Some(14))]);
    b.bots.reconcile(&b.env.state).await;
    let mut queued = false;
    for _ in 0..200 {
        if let Some((pid, api)) = b.env.state.pop() {
            b.env.state.run_one(&pid, api).await;
            queued = pid == id;
            if queued {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    b.bots.stop(BOT);
    assert!(queued, "the poller queued the thread");
    assert_eq!(b.ts(&id).await.len(), 4);
}

/// Forum chat: topic 7 ("Plans"), 20 → topic root, 21 → 20, 22 → topic root.
async fn seed_forum(b: &Bot) {
    let topic = |u: i64, id: i64, d: i64, text: &str, reply: Option<i64>| {
        let mut v = group_msg(u, id, d, text, reply.or(Some(7)));
        v["message"]["message_thread_id"] = json!(7);
        v["message"]["is_topic_message"] = json!(true);
        v["message"]["chat"]["is_forum"] = json!(true);
        v
    };
    let mut created = group_msg(2, 7, b.at(1), "", None);
    created["message"]["forum_topic_created"] = json!({ "name": "Plans", "icon_color": 1 });
    created["message"]["message_thread_id"] = json!(7);
    created["message"]["is_topic_message"] = json!(true);
    created["message"].as_object_mut().unwrap().remove("text");
    b.feed(vec![
        created,
        topic(3, 20, b.at(2), "t20", None),
        topic(4, 21, b.at(3), "t21", Some(20)),
        topic(5, 22, b.at(4), "t22", None),
    ])
    .await;
}

#[tokio::test]
async fn forum_chain_and_whole_topic_use_the_topic_key() {
    let b = watched_env("tgb-forum").await;
    seed_forum(&b).await;
    let chain = b.add_link(&format!("https://t.me/c/{PEER}/7/21")).await.unwrap();
    let s = store::get_summary(&b.env.db, &chain).await.unwrap();
    assert_eq!(s.channel_id.as_deref(), Some(format!("tg:{PEER}:7").as_str()));
    assert_eq!(b.ts(&chain).await, [ts(b.at(2), 20), ts(b.at(3), 21)]);
    assert_eq!(s.channel.as_deref(), Some("Plans"));
    let whole = b.add_link(&format!("https://t.me/c/{PEER}/7")).await.unwrap();
    let s = store::get_summary(&b.env.db, &whole).await.unwrap();
    assert_eq!(s.thread_ts.as_deref(), Some(ts(b.at(1), 7).as_str()));
    assert_eq!(b.ts(&whole).await, [ts(b.at(2), 20), ts(b.at(3), 21), ts(b.at(4), 22)]);
    // The same topic picked as "whole topic" is the same row.
    let pick = Pick { bot_id: BOT.into(), chat_id: CHAT, root_id: 22, topic_id: Some(7), whole_topic: true };
    let again = bot_threads::add(&b.env.state, &Target::Pick(pick), None).await.unwrap();
    assert_eq!((again.id.as_str(), again.status), (whole.as_str(), "existing"));
}

#[tokio::test]
async fn orphan_reply_roots_at_the_earliest_known_ancestor() {
    let b = watched_env("tgb-orphan").await;
    b.feed(vec![group_msg(2, 31, b.at(1), "parent missing", Some(30)), group_msg(3, 32, b.at(2), "child", Some(31))]).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/32")).await.unwrap();
    assert_eq!(b.ts(&id).await, [ts(b.at(1), 31), ts(b.at(2), 32)]);
}

#[tokio::test]
async fn recent_chains_match_dv92_summaries() {
    let b = watched_env("tgb-recent").await;
    seed_chain(&b).await;
    let r = bot_threads::recent(&b.env.db, BOT, CHAT).await.unwrap();
    assert_eq!(r.chains.len(), 1, "only chains with a reply");
    let c = &r.chains[0];
    assert_eq!((c.root_id, c.replies, c.root_date, c.last_date), (10, 2, b.at(1), b.at(4)));
    assert_eq!(c.root_text, "root <b>", "plain text for the dialog");
    let e = bot_threads::recent(&b.env.db, BOT, 999).await.unwrap_err();
    assert_eq!(e.code, "telegram_chat_not_watched");
}

#[tokio::test]
async fn imported_chain_added_by_bot_is_one_row_union_title_kept() {
    let b = watched_env("tgb-union").await;
    seed_chain(&b).await;
    // A DV-92 import of the same chain: its key, a custom title, a message the bot never saw.
    let key = ts(b.at(1), 10);
    let is_running = |_: &str| false;
    let imported = import::upsert_row(&b.env.db, &format!("tg:{PEER}"), &key, None, &is_running).await.unwrap();
    sqlx::query("UPDATE slack_threads SET title = 'My title', title_custom = 1 WHERE id = ?")
        .bind(&imported.id)
        .execute(&b.env.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO slack_messages (thread_id, ts, seq, text_raw, src_hash, translate_status) VALUES (?, ?, 0, 'from file', 'h', 'skipped')",
    )
    .bind(&imported.id)
    .bind(ts(b.at(3), 13))
    .execute(&b.env.db)
    .await
    .unwrap();
    let id = b.add_link(&format!("https://t.me/c/{PEER}/14")).await.unwrap();
    assert_eq!(id, imported.id, "no second row");
    assert_eq!(b.ts(&id).await, [ts(b.at(1), 10), ts(b.at(2), 11), ts(b.at(3), 13), ts(b.at(4), 14)]);
    let s = store::get_summary(&b.env.db, &id).await.unwrap();
    assert_eq!(s.title, "My title");
    assert!(s.thread_url.is_some(), "now fed by the bot");
}

#[tokio::test]
async fn refresh_keeps_messages_missing_from_the_buffer() {
    let b = watched_env("tgb-keep").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    sqlx::query("DELETE FROM telegram_bot_messages WHERE message_id = 11").execute(&b.env.db).await.unwrap();
    b.env.state.refresh(&id).await.unwrap();
    b.run_all().await;
    assert_eq!(b.ts(&id).await.len(), 3);
}

#[tokio::test]
async fn purged_root_still_routes_new_replies() {
    let b = watched_env("tgb-purged-root").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    sqlx::query("DELETE FROM telegram_bot_messages WHERE message_id IN (10, 11)").execute(&b.env.db).await.unwrap();
    b.feed(vec![group_msg(6, 15, b.at(5), "reply 15", Some(14))]).await;
    assert_eq!(b.ts(&id).await, [ts(b.at(1), 10), ts(b.at(2), 11), ts(b.at(4), 14), ts(b.at(5), 15)]);
}

#[tokio::test]
async fn unknown_chat_or_message_writes_nothing() {
    let b = watched_env("tgb-unknown").await;
    seed_chain(&b).await;
    let e = b.add_link("https://t.me/c/555/10").await.unwrap_err();
    assert_eq!(e.code, "telegram_chat_not_watched");
    let e = b.add_link("https://t.me/someone_else/10").await.unwrap_err();
    assert_eq!(e.code, "telegram_chat_not_watched");
    let e = b.add_link(&format!("https://t.me/c/{PEER}/99")).await.unwrap_err();
    assert_eq!(e.code, "telegram_message_not_found");
    let e = b.add_link("https://t.me.evil.com/c/1/2").await.unwrap_err();
    assert_eq!(e.code, "telegram_invalid_link");
    assert_eq!(b.count("SELECT COUNT(*) FROM slack_threads").await, 0);
    // By the group's public username, case-insensitive.
    let id = b.add_link("https://t.me/Test_Group/11").await.unwrap();
    assert_eq!(b.ts(&id).await.len(), 3);
}

#[tokio::test]
async fn unwatched_thread_refresh_makes_no_request_and_warns() {
    let b = watched_env("tgb-unwatched").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    bot_store::set_chat_state(&b.env.db, BOT, CHAT, IGNORED, Utc::now()).await.unwrap();
    b.env.state.refresh(&id).await.unwrap();
    b.run_all().await;
    let (status, code, warnings) = b.env.status(&id).await;
    assert_eq!((status.as_str(), code), ("ready", None));
    assert!(warnings.contains(&"telegram_not_watched".to_string()), "{warnings:?}");
    assert_eq!(b.ts(&id).await.len(), 3);
    assert_eq!(b.tg.total(), 0);
    assert!(b.env.mock.requests("/").is_empty());
    // Watched again: the warning goes away with the next refresh.
    bot_store::set_chat_state(&b.env.db, BOT, CHAT, WATCHED, Utc::now()).await.unwrap();
    b.env.state.refresh(&id).await.unwrap();
    b.run_all().await;
    assert!(b.env.status(&id).await.2.is_empty());
}

#[tokio::test]
async fn adding_works_with_slack_off() {
    let b = watched_env("tgb-noslack").await;
    set_slack(&b.env.db, false).await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    assert_eq!(b.ts(&id).await.len(), 3);
}

#[tokio::test]
async fn bot_thread_is_not_translated_by_default() {
    let b = watched_env("tgb-translate").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    let on: i64 = sqlx::query_scalar("SELECT translate FROM slack_threads WHERE id = ?").bind(&id).fetch_one(&b.env.db).await.unwrap();
    assert_eq!(on, 0);
    assert!(b.env.engine.prompts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn edit_in_an_added_thread_resets_translation() {
    let b = watched_env("tgb-edit-thread").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    sqlx::query("UPDATE slack_threads SET translate = 1 WHERE id = ?").bind(&id).execute(&b.env.db).await.unwrap();
    b.env.state.refresh(&id).await.unwrap();
    b.run_all().await;
    let prompts = b.env.engine.prompts.lock().unwrap().len();
    assert!(prompts > 0);
    let mut edit = group_msg(9, 11, b.at(2), "reply 11 edited", Some(10));
    edit["edited_message"] = edit["message"].take();
    edit.as_object_mut().unwrap().remove("message");
    b.feed(vec![edit]).await;
    let text: String = sqlx::query_scalar("SELECT text_raw FROM slack_messages WHERE thread_id = ? AND ts = ?")
        .bind(&id)
        .bind(ts(b.at(2), 11))
        .fetch_one(&b.env.db)
        .await
        .unwrap();
    assert_eq!(text, "reply 11 edited");
    assert!(b.env.engine.prompts.lock().unwrap().len() > prompts, "the edited message is translated again");
}

#[tokio::test]
async fn reply_on_a_bot_thread_is_refused_before_any_request() {
    let b = watched_env("tgb-reply").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    let gets = b.tokens.gets.load(std::sync::atomic::Ordering::SeqCst);
    let e = b.env.state.post_reply(&id, "hello").await.unwrap_err();
    assert_eq!(e.code, "reply_unsupported");
    assert!(b.env.mock.requests("/").is_empty(), "no Slack request");
    assert_eq!(b.tg.total(), 0, "no Telegram request");
    assert_eq!(b.tokens.gets.load(std::sync::atomic::Ordering::SeqCst), gets, "no token lookup");
    set_slack(&b.env.db, false).await;
    assert!(sources::require_slack(&b.env.db).await.unwrap_err().starts_with("feature_disabled"));
}

#[tokio::test]
async fn import_list_hides_bot_fed_chats() {
    let b = watched_env("tgb-importlist").await;
    seed_chain(&b).await;
    b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    assert!(import::list_chats(&b.env.db).await.unwrap().is_empty());
}
