//! Telegram bots (DV-93), CR round 1: routing a reply whose parent the thread has not written
//! yet, and the watch start of a chat restored without one. Helpers: `telegram_bot.rs`.

use super::telegram_bot::{seed_chain, ts, watched_env};
use crate::slack_threads::telegram::bot_store::{self, WATCHED};
use crate::slack_threads::telegram::bot_tests::{group_msg, BOT, CHAT, PEER};
use chrono::Utc;

#[tokio::test]
async fn a_reply_to_a_message_the_thread_has_not_written_yet_still_routes() {
    let b = watched_env("tgb-race").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    // 15 (→ 14) reaches the buffer while the thread's job is between reading the buffer and
    // committing: the thread has no row for 15 yet.
    bot_store::apply_batch(&b.env.db, BOT, &[group_msg(6, 15, b.at(5), "reply 15", Some(14))], Utc::now()).await.unwrap();
    b.feed(vec![group_msg(7, 16, b.at(6), "reply 16", Some(15))]).await;
    assert_eq!(b.ts(&id).await.last().cloned(), Some(ts(b.at(6), 16)), "16 routed through its buffered parent 15");
    assert_eq!(b.ts(&id).await.len(), 5);
}

#[tokio::test]
async fn a_reply_at_the_end_of_a_deep_buffered_chain_still_routes() {
    let b = watched_env("tgb-deep").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    // 100 → 14, 101 → 100 … 129 → 128: in the buffer only, none of them in the thread yet.
    let chain: Vec<_> = (100..130).map(|m| group_msg(m, m, b.at(m), "deep", Some(if m == 100 { 14 } else { m - 1 }))).collect();
    bot_store::apply_batch(&b.env.db, BOT, &chain, Utc::now()).await.unwrap();
    // Two changed messages in one batch: the deep reply and an unrelated root.
    b.feed(vec![group_msg(130, 130, b.at(130), "end", Some(129)), group_msg(131, 131, b.at(131), "other", None)]).await;
    let got = b.ts(&id).await;
    assert_eq!(got.last().cloned(), Some(ts(b.at(130), 130)));
    assert_eq!(got.len(), 3 + 31, "10, 11, 14 and 100..=130; 12 and 131 stay out");
}

#[tokio::test]
async fn watch_on_a_chat_without_a_start_starts_now() {
    let b = watched_env("tgb-nostart").await;
    // A `watched` row with no start (an older backup): Watch again gives it one.
    sqlx::query("UPDATE telegram_bot_chats SET watched_at = NULL").execute(&b.env.db).await.unwrap();
    let now = Utc::now();
    bot_store::set_chat_state(&b.env.db, BOT, CHAT, WATCHED, now).await.unwrap();
    let start: Option<i64> = sqlx::query_scalar("SELECT watched_at FROM telegram_bot_chats").fetch_one(&b.env.db).await.unwrap();
    assert_eq!(start, Some(now.timestamp()));
    // A chat already watched keeps its start.
    bot_store::set_chat_state(&b.env.db, BOT, CHAT, WATCHED, now + chrono::Duration::hours(1)).await.unwrap();
    let again: Option<i64> = sqlx::query_scalar("SELECT watched_at FROM telegram_bot_chats").fetch_one(&b.env.db).await.unwrap();
    assert_eq!(again, start);
}
