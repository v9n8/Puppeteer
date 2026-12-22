//! Adding a thread by link and the job's Discord arm, against the fake Discord: resolution,
//! mapping, pages, refresh, errors, request budget. Files: `fetch_files_tests.rs`.

use super::bot_tests::{discord_row, Env};
use super::fake::{channel, msg, Reply, FORUM_CH, GUILD, POST, TEXT_CH, THREAD, USER};
use super::link::canonical;
use super::{snowflake_ts, INTENT_OFF, INVALID_LINK, NOT_A_THREAD, NOT_IN_GUILD, NO_ACCESS, NO_TOKEN, THREAD_NOT_FOUND, TOO_LARGE};
use crate::commands::discord_bot as cmd;
use crate::slack_threads::store::{self, SlackThreadView};
use serde_json::{json, Value};
use std::time::Instant;

fn url() -> String {
    canonical(GUILD, THREAD)
}

async fn add(env: &Env, url: &str) -> Result<String, String> {
    cmd::add_thread(&env.state, url, None).await.map(|r| r.id)
}

async fn view(env: &Env, id: &str) -> SlackThreadView {
    store::get_view(&env.db, &env.dir, id).await.unwrap()
}

fn texts(v: &SlackThreadView) -> Vec<String> {
    v.messages.iter().map(|m| m.text_raw.clone()).collect()
}

async fn rows(env: &Env) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM slack_threads").fetch_one(&env.db).await.unwrap()
}

/// `n` thread messages after the starter, ids `THREAD + 10 …`.
fn many(n: u64) -> Vec<Value> {
    (0..n).map(|i| msg(THREAD + 10 + i, &format!("m{i}"))).collect()
}

fn root_path() -> String {
    format!("channels/{TEXT_CH}/messages/{THREAD}")
}

/// Add the thread link and run its job once.
async fn added(env: &Env) -> String {
    let id = add(env, &url()).await.unwrap();
    env.state.run_one(&id, false).await;
    id
}

async fn rerun(env: &Env, id: &str) {
    env.state.refresh(id).await.unwrap();
    env.state.run_one(id, false).await;
}

#[tokio::test]
async fn thread_link_stores_one_row_in_order() {
    let env = Env::new().await;
    env.fake.fix(&root_path(), Reply::ok(msg(THREAD, "root **bold**")));
    env.fake.set_thread(THREAD, vec![msg(THREAD + 12, "second"), msg(THREAD + 11, "first")]);
    let id = added(&env).await;
    let v = view(&env, &id).await;
    let s = &v.summary;
    assert_eq!((s.source.as_str(), s.fetch_status.as_str()), ("discord", "ready"));
    assert_eq!(s.channel_id.as_deref(), Some(format!("dc:{THREAD}").as_str()));
    assert_eq!(s.thread_ts, Some(snowflake_ts(THREAD)));
    assert_eq!(s.workspace.as_deref(), Some("Test server"));
    assert_eq!(s.channel.as_deref(), Some("general › Release plan"));
    assert_eq!(s.thread_url, Some(url()));
    assert_eq!(texts(&v), ["root *bold*", "first", "second"]);
    assert_eq!(rows(&env).await, 1);
}

#[tokio::test]
async fn message_link_in_the_thread_is_the_same_row_and_keeps_the_title() {
    let env = Env::new().await;
    env.fake.set_thread(THREAD, many(2));
    let id = added(&env).await;
    store::rename(&env.db, &id, "My title").await.unwrap();
    let again = cmd::add_thread(&env.state, &format!("{}/{}", url(), THREAD + 11), None).await.unwrap();
    assert_eq!((again.id.as_str(), again.status), (id.as_str(), "existing"));
    // Through the parent channel and the starter message: the same thread.
    let via_parent = format!("https://ptb.discord.com/channels/{GUILD}/{TEXT_CH}/{THREAD}");
    assert_eq!(add(&env, &via_parent).await.unwrap(), id);
    env.state.run_one(&id, false).await;
    assert_eq!(store::get_summary(&env.db, &id).await.unwrap().title, "My title");
    assert_eq!(rows(&env).await, 1);
}

#[tokio::test]
async fn starter_from_parent_then_thread_messages_without_the_stub() {
    let env = Env::new().await;
    env.fake.fix(&root_path(), Reply::ok(msg(THREAD, "the question")));
    let mut stub = msg(THREAD + 1, "");
    stub["type"] = json!(21);
    let mut joined = msg(THREAD + 2, "");
    joined["type"] = json!(7);
    env.fake.set_thread(THREAD, vec![stub, joined, msg(THREAD + 10, "an answer")]);
    let id = added(&env).await;
    assert_eq!(texts(&view(&env, &id).await), ["the question", "an answer"]);
}

#[tokio::test]
async fn deleted_starter_makes_the_first_message_root() {
    let env = Env::new().await;
    env.fake.fix(&root_path(), Reply::error(404, 10008));
    env.fake.set_thread(THREAD, many(2));
    let id = added(&env).await;
    let v = view(&env, &id).await;
    assert_eq!(v.summary.fetch_status, "ready");
    assert_eq!(texts(&v), ["m0", "m1"]);
}

#[tokio::test]
async fn forum_post_root_is_its_first_message() {
    let env = Env::new().await;
    env.fake.set_thread(POST, vec![msg(POST + 5, "a reply"), msg(POST, "the post")]);
    let id = add(&env, &canonical(GUILD, POST)).await.unwrap();
    env.state.run_one(&id, false).await;
    let v = view(&env, &id).await;
    assert_eq!(texts(&v), ["the post", "a reply"]);
    assert_eq!(v.summary.channel.as_deref(), Some("help › Crash on start"));
    assert_eq!(env.fake.count(&format!("channels/{FORUM_CH}/messages")), 0, "no starter lookup in a forum");
}

#[tokio::test]
async fn channel_or_threadless_message_is_not_a_thread_and_writes_nothing() {
    let env = Env::new().await;
    for link in [
        canonical(GUILD, TEXT_CH),
        canonical(GUILD, FORUM_CH),
        format!("https://discord.com/channels/{GUILD}/{TEXT_CH}/{}", THREAD + 99),
    ] {
        let e = add(&env, &link).await.unwrap_err();
        assert!(e.starts_with(NOT_A_THREAD), "{link}: {e}");
    }
    // A thread whose parent is another channel is not the linked message's thread.
    let other = THREAD + 50;
    env.fake.fix(&format!("channels/{other}"), Reply::ok(channel(other, 11, Some(FORUM_CH), "elsewhere")));
    let e = add(&env, &format!("https://discord.com/channels/{GUILD}/{TEXT_CH}/{other}")).await.unwrap_err();
    assert!(e.starts_with(NOT_A_THREAD), "{e}");
    assert_eq!(rows(&env).await, 0);
}

#[tokio::test]
async fn guild_mismatch_is_invalid_and_writes_nothing() {
    let env = Env::new().await;
    let g2 = GUILD + 7;
    env.fake.fix(&format!("guilds/{g2}"), Reply::ok(json!({ "id": g2.to_string(), "name": "Other" })));
    let e = add(&env, &canonical(g2, THREAD)).await.unwrap_err();
    assert!(e.starts_with(INVALID_LINK), "{e}");
    assert!(add(&env, &canonical(GUILD + 8, THREAD)).await.unwrap_err().starts_with(NOT_IN_GUILD));
    assert_eq!(rows(&env).await, 0);
}

#[tokio::test]
async fn bad_and_dm_links_send_nothing() {
    let env = Env::new().await;
    let dm = add(&env, &format!("https://discord.com/channels/@me/{THREAD}")).await.unwrap_err();
    assert!(dm.starts_with("discord_dm_unsupported"), "{dm}");
    for bad in [format!("https://discord.com.evil.com/channels/{GUILD}/{THREAD}"), format!("https://discord.com/channels//{THREAD}")] {
        assert!(add(&env, &bad).await.unwrap_err().starts_with(INVALID_LINK), "{bad}");
    }
    assert!(env.fake.requests().is_empty());
}

#[tokio::test]
async fn no_token_refuses_add_and_refresh_with_zero_requests() {
    let env = Env::new().await;
    env.tokens.token.lock().unwrap().take();
    assert!(add(&env, &url()).await.unwrap_err().starts_with(NO_TOKEN));
    assert_eq!(rows(&env).await, 0);
    discord_row(&env.db, "d1").await;
    rerun(&env, "d1").await;
    assert_eq!(store::get_summary(&env.db, "d1").await.unwrap().fetch_error_code.as_deref(), Some(NO_TOKEN));
    assert!(env.fake.requests().is_empty());
}

#[tokio::test]
async fn pages_of_100_store_250_once_oldest_first() {
    let env = Env::new().await;
    let mut msgs = many(250);
    msgs.reverse();
    env.fake.set_thread(THREAD, msgs);
    let id = added(&env).await;
    let v = view(&env, &id).await;
    assert_eq!(v.messages.len(), 250);
    let ts: Vec<&str> = v.messages.iter().map(|m| m.ts.as_str()).collect();
    let mut sorted = ts.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(ts, sorted, "oldest first, once each");
    let pages: Vec<String> =
        env.fake.requests().into_iter().map(|r| r.path).filter(|p| p.starts_with(&format!("channels/{THREAD}/messages?"))).collect();
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0], format!("channels/{THREAD}/messages?limit=100&after=0"));
    assert_eq!(pages[1], format!("channels/{THREAD}/messages?limit=100&after={}", THREAD + 109));
}

#[tokio::test]
async fn over_1000_keeps_the_oldest_1000_warns_and_keeps_unseen() {
    let env = Env::new().await;
    env.fake.set_thread(THREAD, vec![msg(THREAD + 5000, "late")]);
    let id = added(&env).await;
    env.fake.set_thread(THREAD, many(1200));
    rerun(&env, &id).await;
    let v = view(&env, &id).await;
    assert!(v.summary.warnings.contains(&"truncated".to_string()), "{:?}", v.summary.warnings);
    assert_eq!(v.messages.len(), 1001, "1,000 fetched + the stored one this fetch did not see");
    assert_eq!(v.messages[0].text_raw, "m0");
    assert_eq!(v.messages[999].text_raw, "m999");
    assert_eq!(v.messages[1000].text_raw, "late");
}

#[tokio::test]
async fn system_messages_do_not_count_toward_the_1000() {
    let env = Env::new().await;
    // 1,060 raw messages, 60 of them joins: 1,000 real ones, which all fit.
    let mut msgs = many(1060);
    for (i, m) in msgs.iter_mut().enumerate() {
        if i % 17 == 0 && i < 1020 {
            m["type"] = json!(7);
        }
    }
    env.fake.set_thread(THREAD, msgs);
    let id = add(&env, &url()).await.unwrap();
    let before = env.fake.requests().len();
    env.state.run_one(&id, false).await;
    let v = view(&env, &id).await;
    assert_eq!(v.messages.len(), 1000);
    assert!(!v.summary.warnings.contains(&"truncated".to_string()), "{:?}", v.summary.warnings);
    assert_eq!(v.messages[999].text_raw, "m1059");
    let api = env.fake.requests()[before..].iter().filter(|r| !r.path.starts_with("/cdn/")).count();
    assert!(api <= 18, "{api} requests");
    assert_eq!(env.fake.count(&format!("channels/{THREAD}/messages?")), 11);
}

#[tokio::test]
async fn refresh_adds_edits_and_deletes() {
    let env = Env::new().await;
    env.fake.set_thread(THREAD, vec![msg(THREAD + 10, "a"), msg(THREAD + 11, "b"), msg(THREAD + 12, "c")]);
    let id = add(&env, &url()).await.unwrap();
    sqlx::query("UPDATE slack_threads SET translate = 1 WHERE id = ?").bind(&id).execute(&env.db).await.unwrap();
    env.state.run_one(&id, false).await;
    let first = env.engine.calls();
    assert!(first > 0);
    let mut edited = msg(THREAD + 11, "b2");
    edited["edited_timestamp"] = json!("2026-12-02T00:00:00+00:00");
    env.fake.set_thread(THREAD, vec![msg(THREAD + 10, "a"), edited, msg(THREAD + 13, "d")]);
    rerun(&env, &id).await;
    let v = view(&env, &id).await;
    assert_eq!(texts(&v), ["a", "b2", "d"]);
    assert!(v.messages[1].edited_ts.is_some());
    assert!(env.engine.calls() > first, "the edit and the new reply are translated again");
}

#[tokio::test]
async fn archived_locked_thread_fetches_with_get_only() {
    let env = Env::new().await;
    let mut t = channel(THREAD, 11, Some(TEXT_CH), "Old thread");
    t["thread_metadata"] = json!({ "archived": true, "locked": true });
    env.fake.fix(&format!("channels/{THREAD}"), Reply::ok(t));
    env.fake.set_thread(THREAD, many(3));
    let id = added(&env).await;
    assert_eq!(view(&env, &id).await.messages.len(), 3);
    assert!(env.fake.requests().iter().all(|r| r.method == "GET"));
}

#[tokio::test]
async fn new_discord_thread_is_not_translated() {
    let env = Env::new().await;
    env.fake.set_thread(THREAD, many(2));
    let id = added(&env).await;
    let s = store::get_summary(&env.db, &id).await.unwrap();
    assert!(!s.translate);
    assert_eq!(env.engine.calls(), 0);
}

#[tokio::test]
async fn intent_off_fails_before_messages_and_keeps_stored_messages() {
    let env = Env::new().await;
    env.fake.set_thread(THREAD, many(2));
    let id = added(&env).await;
    env.fake.app(false);
    let pages = env.fake.count(&format!("channels/{THREAD}/messages"));
    rerun(&env, &id).await;
    let v = view(&env, &id).await;
    assert_eq!(v.summary.fetch_error_code.as_deref(), Some(INTENT_OFF));
    assert_eq!(env.fake.count(&format!("channels/{THREAD}/messages")), pages, "no message request");
    assert_eq!(v.messages.len(), 2, "stored messages stay");
}

#[tokio::test]
async fn not_in_guild_no_access_and_not_found_map_to_their_codes() {
    for (path, reply, code) in [
        (format!("guilds/{GUILD}"), Reply::error(403, 50001), NOT_IN_GUILD),
        (format!("guilds/{GUILD}"), Reply::error(404, 10004), NOT_IN_GUILD),
        (format!("channels/{THREAD}"), Reply::error(403, 50001), NO_ACCESS),
        (format!("channels/{THREAD}/messages?limit=100&after=0"), Reply::error(403, 50013), NO_ACCESS),
        (format!("channels/{THREAD}"), Reply::error(404, 10003), THREAD_NOT_FOUND),
    ] {
        let env = Env::new().await;
        discord_row(&env.db, "d1").await;
        env.fake.fix(&path, reply);
        rerun(&env, "d1").await;
        assert_eq!(store::get_summary(&env.db, "d1").await.unwrap().fetch_error_code.as_deref(), Some(code), "{path}");
        assert_eq!(env.fake.count(&path), 1, "never retried: {path}");
    }
}

#[tokio::test]
async fn oversize_page_fails_and_writes_nothing() {
    let env = Env::new().await;
    env.fake.set_thread(THREAD, many(2));
    let id = added(&env).await;
    assert_eq!(texts(&view(&env, &id).await), ["m0", "m1"]);
    // A refresh whose page is too large changes nothing that is stored.
    env.fake.set_thread(THREAD, vec![msg(THREAD + 10, "edited"), msg(THREAD + 12, "new")]);
    env.fake.fix(&format!("channels/{THREAD}/messages?limit=100&after=0"), Reply::big(200, super::api::MAX_BODY_BYTES + 1));
    rerun(&env, &id).await;
    let v = view(&env, &id).await;
    assert_eq!(v.summary.fetch_error_code.as_deref(), Some(TOO_LARGE));
    assert_eq!(texts(&v), ["m0", "m1"], "the stored messages stay as they were");
}

#[tokio::test]
async fn thousand_messages_use_at_most_18_requests_one_in_flight() {
    let env = Env::new().await;
    let mut msgs = many(1000);
    msgs[0]["content"] = json!("ping <@&500000000000000001> in <#200000000000000099>");
    env.fake.set_thread(THREAD, msgs);
    let id = add(&env, &url()).await.unwrap();
    let before = env.fake.requests().len();
    let started = Instant::now();
    env.state.run_one(&id, false).await;
    let elapsed = started.elapsed();
    let api = env.fake.requests()[before..].iter().filter(|r| !r.path.starts_with("/cdn/")).count();
    assert!(api <= 18, "{api} requests");
    assert_eq!(env.fake.max_in_flight(), 1);
    assert_eq!(view(&env, &id).await.messages.len(), 1000);
    println!("NFR-4: 1,000-message fetch + store against the fake took {elapsed:?} ({api} API requests)");
}

#[tokio::test]
async fn users_stored_under_dc_guild_with_avatars_from_the_cdn_base() {
    let env = Env::new().await;
    env.fake.add_file(&format!("/cdn/avatars/{USER}/abc123.png"), b"\x89PNG\r\n\x1a\nfake");
    let mut m = msg(THREAD + 10, "hi <@400000000000000002>");
    m["mentions"] = json!([{ "id": "400000000000000002", "username": "bob", "global_name": null }]);
    let mut hook = msg(THREAD + 11, "deployed");
    hook["webhook_id"] = json!("700000000000000001");
    hook["author"] = json!({ "id": "700000000000000001", "username": "CI", "bot": true });
    env.fake.set_thread(THREAD, vec![m, hook]);
    let id = added(&env).await;
    let v = view(&env, &id).await;
    assert_eq!(v.summary.team_id, Some(format!("dc-{GUILD}")));
    assert_eq!(texts(&v)[0], "hi @bob");
    let alice = &v.users[&USER.to_string()];
    assert_eq!(alice.display_name, "Alice A");
    assert!(alice.avatar_path.as_deref().is_some_and(|p| env.dir.join(p).is_file()), "{alice:?}");
    // A mention is already text ("@bob"), so the view lists authors only; the mentioned user
    // is stored under the guild's team for later fetches.
    assert!(!v.users.contains_key("400000000000000002"));
    let bob: String = sqlx::query_scalar("SELECT display_name FROM slack_users WHERE team_id = ? AND user_id = '400000000000000002'")
        .bind(format!("dc-{GUILD}"))
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert_eq!(bob, "bob");
    assert_eq!((v.messages[1].user_id.as_deref(), v.messages[1].author_name.as_str()), (None, "CI"));
    assert!(env.fake.requests().iter().filter(|r| r.path.starts_with("/cdn/")).all(|r| r.auth.is_none()));
}
