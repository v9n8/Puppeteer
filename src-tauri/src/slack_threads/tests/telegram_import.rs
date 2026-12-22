//! Telegram export import (DV-92) through the real job and queue: rows, keys,
//! re-import, translation, refresh / re-translate / restart rules. The mock
//! Slack server must see no request at all.

use super::*;
use crate::slack_threads::telegram::import::{self, ImportArgs};
use crate::slack_threads::telegram::{REIMPORT_REQUIRED, TELEGRAM_FILE_CHANGED};

const GROUP: &str = include_str!("../telegram/fixtures/group.json");
const FORUM: &str = include_str!("../telegram/fixtures/forum.json");
const PEER: &str = "1234567890";

async fn tg_env(label: &str) -> Env {
    let env = Env::new(label).await;
    set_prop(&env.db, "telegram", true).await;
    env
}

/// `body` as `<app_data>/<dir>/result.json`.
fn write_export(env: &Env, dir: &str, body: &str) -> PathBuf {
    let d = env.app_data.join(dir);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("result.json");
    std::fs::write(&p, body).unwrap();
    p
}

/// The group fixture with its messages changed by `f`.
fn group_with(f: impl FnOnce(&mut Vec<Value>)) -> String {
    let mut v: Value = serde_json::from_str(GROUP).unwrap();
    f(v["messages"].as_array_mut().unwrap());
    v.to_string()
}

fn chains(roots: &[i64]) -> ImportArgs {
    ImportArgs { peer: PEER.into(), topic_id: None, roots: roots.to_vec(), whole_topic: false }
}

async fn import_ok(env: &Env, path: &Path, args: &ImportArgs) -> Vec<String> {
    let out = import::import(&env.state, path.to_path_buf(), args, None).await.unwrap();
    out.into_iter().map(|r| r.id).collect()
}

async fn run_all(env: &Env) {
    while let Some((id, api)) = env.state.pop() {
        env.state.run_one(&id, api).await;
    }
}

/// `(ts, text_raw, translate_status)` by `seq`.
async fn msgs(env: &Env, id: &str) -> Vec<(String, String, String)> {
    sqlx::query_as("SELECT ts, text_raw, translate_status FROM slack_messages WHERE thread_id = ? ORDER BY seq")
        .bind(id)
        .fetch_all(&env.db)
        .await
        .unwrap()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

fn ts_list(rows: &[(String, String, String)]) -> Vec<&str> {
    rows.iter().map(|r| r.0.as_str()).collect()
}

#[tokio::test]
async fn import_creates_two_chain_threads_in_order() {
    let env = tg_env("tg-two").await;
    let path = write_export(&env, "a", GROUP);
    let ids = import_ok(&env, &path, &chains(&[10, 12])).await;
    run_all(&env).await;
    assert_eq!(ids.len(), 2);
    let a = msgs(&env, &ids[0]).await;
    assert_eq!(ts_list(&a), ["1700000010.0000000010", "1700000020.0000000011", "1700000050.0000000014", "1700000080.0000000017"]);
    assert_eq!(a[1].1, "Reply *eleven*");
    assert_eq!(a[3].1, "[photo] photo_1@14-11-2023_22-14-40.jpg\na caption");
    assert_eq!(ts_list(&msgs(&env, &ids[1]).await), ["1700000030.0000000012", "1700000040.0000000013"]);
    for id in &ids {
        let s = store::get_summary(&env.db, id).await.unwrap();
        assert_eq!((s.source.as_str(), s.fetch_status.as_str()), ("telegram", "ready"));
        assert_eq!(s.channel_id.as_deref(), Some("tg:1234567890"));
    }
    assert!(env.mock.requests("").is_empty(), "nothing reaches the network");
}

#[tokio::test]
async fn mapping_fills_key_workspace_channel_and_no_url() {
    let env = tg_env("tg-map").await;
    let path = write_export(&env, "a", GROUP);
    let id = import_ok(&env, &path, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    let v = env.view(&id).await;
    let s = &v.summary;
    assert_eq!(s.thread_ts.as_deref(), Some("1700000010.0000000010"));
    assert_eq!(s.workspace.as_deref(), Some("Test Group"));
    assert_eq!(s.channel.as_deref(), Some(""));
    assert_eq!((s.thread_url.as_deref(), s.workspace_domain.as_deref()), (None, None));
    assert_eq!((s.team_id.as_deref(), s.reply_count, s.translate), (Some("telegram"), 3, false));
    assert_eq!(s.title, "Root ten & more");
    assert_eq!(v.users.get("user101").map(|u| u.display_name.as_str()), Some("Alice"));
}

#[tokio::test]
async fn whole_topic_import_uses_the_topic_key() {
    let env = tg_env("tg-topic").await;
    let path = write_export(&env, "f", FORUM);
    let args = ImportArgs { peer: "2222222222".into(), topic_id: Some(3), roots: vec![], whole_topic: true };
    let id = import_ok(&env, &path, &args).await.remove(0);
    run_all(&env).await;
    let s = store::get_summary(&env.db, &id).await.unwrap();
    assert_eq!(s.channel_id.as_deref(), Some("tg:2222222222:3"));
    assert_eq!(s.channel.as_deref(), Some("Design"));
    assert_eq!(s.thread_ts.as_deref(), Some("1700000000.0000000003"));
    assert_eq!(msgs(&env, &id).await.len(), 3);
}

#[tokio::test]
async fn reimport_adds_new_messages_and_keeps_title_and_row() {
    let env = tg_env("tg-reimport").await;
    let old = write_export(&env, "old", &group_with(|m| m.retain(|x| x["id"] != 17)));
    let id = import_ok(&env, &old, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    store::rename(&env.db, &id, "Plan Q1").await.unwrap();
    let newer = write_export(&env, "new", &group_with(|m| {
        m.push(json!({ "id": 19, "type": "message", "date_unixtime": "1700000200", "from": "Bob", "from_id": "user102", "reply_to_message_id": 14, "text": "Reply nineteen" }));
    }));
    let again = import_ok(&env, &newer, &chains(&[10])).await;
    run_all(&env).await;
    assert_eq!(again, [id.clone()]);
    let rows = msgs(&env, &id).await;
    assert_eq!(ts_list(&rows)[3..], ["1700000080.0000000017", "1700000200.0000000019"]);
    assert_eq!(store::get_summary(&env.db, &id).await.unwrap().title, "Plan Q1");
    let n = count(&env.db, "SELECT COUNT(*) FROM slack_threads WHERE channel_id = 'tg:1234567890' AND thread_ts = '1700000010.0000000010'").await;
    assert_eq!(n, 1);
}

#[tokio::test]
async fn reimport_keeps_messages_missing_from_newer_file() {
    let env = tg_env("tg-union").await;
    let full = write_export(&env, "full", GROUP);
    let id = import_ok(&env, &full, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    let partial = write_export(&env, "partial", &group_with(|m| m.retain(|x| x["id"] != 14 && x["id"] != 17)));
    import_ok(&env, &partial, &chains(&[10])).await;
    run_all(&env).await;
    let rows = msgs(&env, &id).await;
    assert_eq!(rows.len(), 4, "14 and 17 are kept");
    let (status, _, warnings) = env.status(&id).await;
    assert_eq!((status.as_str(), warnings), ("ready", Vec::<String>::new()), "no truncated warning");
}

#[tokio::test]
async fn edited_message_is_updated_and_retranslated() {
    let env = tg_env("tg-edit").await;
    crate::commands::settings::set_setting(&env.db, "threads.translate_default.telegram", "true").await.unwrap();
    let path = write_export(&env, "a", GROUP);
    let id = import_ok(&env, &path, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    assert!(msgs(&env, &id).await.iter().all(|m| m.2 == "done"));
    sqlx::query("UPDATE slack_threads SET translate = 0 WHERE id = ?").bind(&id).execute(&env.db).await.unwrap();
    let edited = write_export(&env, "b", &group_with(|m| {
        let x = m.iter_mut().find(|x| x["id"] == 11).unwrap();
        x["text"] = json!("Reply eleven, edited");
        x["edited_unixtime"] = json!("1700000300");
    }));
    import_ok(&env, &edited, &chains(&[10])).await;
    run_all(&env).await;
    let rows = msgs(&env, &id).await;
    assert_eq!((rows[1].1.as_str(), rows[1].2.as_str()), ("Reply eleven, edited", "pending"));
    assert!(rows.iter().filter(|r| r.0 != rows[1].0).all(|r| r.2 == "done"), "{rows:?}");
}

#[tokio::test]
async fn double_import_equals_one_import() {
    let env = tg_env("tg-double").await;
    let path = write_export(&env, "a", GROUP);
    let args = chains(&[10, 12]);
    let (a, b) = tokio::join!(
        import::import(&env.state, path.clone(), &args, None),
        import::import(&env.state, path.clone(), &args, None),
    );
    assert_eq!(a.unwrap().iter().map(|r| &r.id).collect::<Vec<_>>(), b.unwrap().iter().map(|r| &r.id).collect::<Vec<_>>());
    run_all(&env).await;
    import_ok(&env, &path, &args).await;
    run_all(&env).await;
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM slack_threads").await, 2);
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM slack_messages").await, 6);
}

/// The group fixture plus reply 19 ("late reply") to root 10.
fn with_late_reply() -> String {
    group_with(|m| {
        m.push(json!({ "id": 19, "type": "message", "date_unixtime": "1700000200", "from": "Ann",
            "from_id": "user101", "reply_to_message_id": 10, "text": "late reply" }));
    })
}

async fn fetched_at(env: &Env, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT fetched_at FROM slack_threads WHERE id = ?").bind(id).fetch_one(&env.db).await.unwrap()
}

#[tokio::test]
async fn a_restart_while_a_full_job_translates_finishes_ready() {
    let env = tg_env("tg-quit-translating").await;
    crate::commands::settings::set_setting(&env.db, "threads.translate_default.telegram", "true").await.unwrap();
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    // The app quits once the messages are stored, while the job translates.
    sqlx::query("CREATE TRIGGER tg_quit BEFORE UPDATE OF text_vi ON slack_messages BEGIN SELECT RAISE(ABORT, 'quit'); END")
        .execute(&env.db)
        .await
        .unwrap();
    run_all(&env).await;
    sqlx::query("DROP TRIGGER tg_quit").execute(&env.db).await.unwrap();
    assert!(fetched_at(&env, &id).await.is_some(), "marked when the messages were stored");
    sqlx::query("UPDATE slack_threads SET fetch_status = 'translating', fetch_error_code = NULL WHERE id = ?")
        .bind(&id)
        .execute(&env.db)
        .await
        .unwrap();
    restart(&env, std::slice::from_ref(&id));
    env.state.startup_recover().await;
    run_all(&env).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("ready", None));
    assert!(msgs(&env, &id).await.iter().all(|m| m.2 == "done"));
}

#[tokio::test]
async fn a_stored_import_whose_translation_fails_keeps_its_mark() {
    let mut engine = crate::slack_threads::translate::tests::FakeEngine::new();
    engine.unavailable = true;
    let env = Env::with_engine("tg-translate-fails", engine).await;
    set_prop(&env.db, "telegram", true).await;
    crate::commands::settings::set_setting(&env.db, "threads.translate_default.telegram", "true").await.unwrap();
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("translate_failed"));
    assert!(fetched_at(&env, &id).await.is_some());
    // A translate request queued before a restart still finds the import stored.
    crate::slack_threads::store::request_translate_only(&env.db, &id).await.unwrap();
    restart(&env, std::slice::from_ref(&id));
    env.state.startup_recover().await;
    run_all(&env).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("translate_failed"));
}

#[tokio::test]
async fn a_newer_payload_waiting_leaves_the_mark_to_its_rerun() {
    let env = tg_env("tg-newer-waiting").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    // The job has taken P1; a second import hands over P2 before P1 is stored.
    let p1 = env.state.ctx.imports.take(&id).unwrap();
    import_ok(&env, &write_export(&env, "b", &with_late_reply()), &chains(&[10])).await;
    let mut job = crate::slack_threads::job::Job {
        ctx: &env.state.ctx,
        id: id.clone(),
        status: "fetching",
        phase: "messages",
        warnings: std::collections::BTreeSet::new(),
        translate_on: false,
    };
    assert!(job.upsert_messages(&p1, false, true).await.is_ok());
    assert!(!msgs(&env, &id).await.is_empty(), "P1 is stored");
    assert!(fetched_at(&env, &id).await.is_none(), "P2 is not: its re-run sets the mark");
    // P2's run stores it and marks it.
    run_all(&env).await;
    assert!(fetched_at(&env, &id).await.is_some());
    assert!(msgs(&env, &id).await.iter().any(|m| m.1 == "late reply"));
}

#[tokio::test]
async fn a_reimport_lost_to_a_restart_asks_for_reimport() {
    let env = tg_env("tg-restart-lost").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    let before = msgs(&env, &id).await.len();
    import_ok(&env, &write_export(&env, "b", &with_late_reply()), &chains(&[10])).await;
    // The app quits before the job takes the newer thread.
    restart(&env, std::slice::from_ref(&id));
    env.state.startup_recover().await;
    run_all(&env).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some(REIMPORT_REQUIRED));
    assert_eq!(msgs(&env, &id).await.len(), before);
    assert!(env.mock.requests("").is_empty());
}

#[tokio::test]
async fn a_failed_run_then_its_rerun_asks_for_reimport() {
    let env = tg_env("tg-failed-rerun").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    let path = write_export(&env, "b", &with_late_reply());
    import_ok(&env, &path, &chains(&[10])).await;
    let (popped, api) = env.state.pop().unwrap();
    // A second import before the run takes its thread asks for a re-run.
    import_ok(&env, &path, &chains(&[10])).await;
    // The run takes the thread and fails before storing it.
    sqlx::query("CREATE TRIGGER tg_fail BEFORE INSERT ON slack_messages BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .execute(&env.db)
        .await
        .unwrap();
    env.state.run_one(&popped, api).await;
    sqlx::query("DROP TRIGGER tg_fail").execute(&env.db).await.unwrap();
    // The re-run must not clear the failure into a translate-only `ready`.
    run_all(&env).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("error", Some(REIMPORT_REQUIRED)));
    assert!(!msgs(&env, &id).await.iter().any(|m| m.1 == "late reply"));
}

#[tokio::test]
async fn a_second_import_during_a_run_loses_nothing() {
    let env = tg_env("tg-race").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    // The job is popped (running) but has not taken its payload yet.
    let (popped, api) = env.state.pop().unwrap();
    assert_eq!(popped, id);
    import_ok(&env, &write_export(&env, "b", &with_late_reply()), &chains(&[10])).await;
    // The run takes the newer payload; the re-run the second import asked for
    // finds none and must not end `reimport_required`.
    env.state.run_one(&popped, api).await;
    run_all(&env).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("ready", None));
    assert!(msgs(&env, &id).await.iter().any(|m| m.1 == "late reply"));
    assert!(env.mock.requests("").is_empty());
}

#[tokio::test]
async fn changed_file_fails_whole_import_and_writes_nothing() {
    let env = tg_env("tg-changed").await;
    let path = write_export(&env, "a", GROUP);
    for args in [chains(&[10, 99]), ImportArgs { peer: "777".into(), ..chains(&[10]) }] {
        let e = import::import(&env.state, path.clone(), &args, None).await.unwrap_err();
        assert_eq!(e.code, TELEGRAM_FILE_CHANGED);
    }
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM slack_threads").await, 0);
    assert!(env.state.pop().is_none());
    let e = import::import(&env.state, path, &chains(&[10]), Some("nope")).await.unwrap_err();
    assert_eq!(e.code, "invalid_project");
}

#[tokio::test]
async fn translate_default_off_makes_no_engine_call() {
    let env = tg_env("tg-off").await;
    let path = write_export(&env, "a", GROUP);
    let id = import_ok(&env, &path, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    assert_eq!(env.engine.calls(), 0);
    assert!(!store::get_summary(&env.db, &id).await.unwrap().translate);
    assert_eq!(env.status(&id).await.0, "ready");
}

#[tokio::test]
async fn translate_default_on_translates_through_the_engine() {
    let env = tg_env("tg-on").await;
    crate::commands::settings::set_setting(&env.db, "threads.translate_default.telegram", "true").await.unwrap();
    let path = write_export(&env, "a", GROUP);
    let id = import_ok(&env, &path, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    assert!(env.engine.calls() > 0);
    assert!(store::get_summary(&env.db, &id).await.unwrap().translate);
    assert!(msgs(&env, &id).await.iter().all(|m| m.2 == "done"));
}

#[tokio::test]
async fn slack_full_fetch_still_deletes_missing_messages() {
    let env = tg_env("tg-slack-delete").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    assert_eq!(msgs(&env, &id).await.len(), 3);
    env.mock.with(|d| {
        d.replies.get_mut(ROOT).unwrap()[0].pop();
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(msgs(&env, &id).await.len(), 2, "a full Slack fetch drops what is gone");
}

#[tokio::test]
async fn inspect_leaves_the_db_unchanged() {
    let env = tg_env("tg-inspect").await;
    let path = write_export(&env, "a", GROUP);
    let before = (count(&env.db, "SELECT COUNT(*) FROM slack_threads").await, count(&env.db, "SELECT COUNT(*) FROM slack_messages").await);
    let view = import::inspect(&import::read(path).await.unwrap());
    assert_eq!(view.chats[0].chains.len(), 3);
    let after = (count(&env.db, "SELECT COUNT(*) FROM slack_threads").await, count(&env.db, "SELECT COUNT(*) FROM slack_messages").await);
    assert_eq!(before, after);
    assert!(env.state.pop().is_none());
}

#[tokio::test]
async fn skipped_count_reaches_the_inspect_result() {
    let env = tg_env("tg-skipped").await;
    let view = import::inspect(&import::read(write_export(&env, "a", GROUP)).await.unwrap());
    assert_eq!((view.skipped, view.chats[0].skipped), (2, 2));
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["chats"][0]["chains"][0]["rootId"], 10);
    assert_eq!(json["chats"][0]["key"], "tg:1234567890");
}

#[tokio::test]
async fn telegram_commands_refuse_while_telegram_is_off() {
    let src = include_str!("../../commands/telegram_import.rs");
    for name in ["telegram_export_inspect", "telegram_export_import", "list_telegram_import_chats"] {
        let start = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("{name}"));
        let body = &src[start..];
        let body = &body[body.find('{').unwrap()..];
        let first = body.lines().nth(1).unwrap_or("").trim();
        assert_eq!(first, "telegram_only(&state).await?;", "{name}: the gate comes first");
    }
    assert!(src.contains("features::require(&state.ctx().db, FEATURE)"));
    assert!(src.contains("pub const FEATURE: &str = \"integrations.telegram\";"));
    let db = memory_db().await;
    assert_eq!(
        crate::features::require(&db, "integrations.telegram").await.unwrap_err(),
        "feature_disabled: integrations.telegram"
    );
}

#[tokio::test]
async fn import_chats_list_groups_by_peer() {
    let db = memory_db().await;
    for (id, ch, ws, at) in [
        ("a1", "tg:1", "Chat A", Some("2026-12-01T00:00:00Z")),
        ("a2", "tg:1", "Chat A", Some("2026-12-03T00:00:00Z")),
        ("a3", "tg:1:5", "Chat A", None),
        ("b1", "tg:2", "Chat B", Some("2026-12-02T00:00:00Z")),
    ] {
        sqlx::query(
            "INSERT INTO slack_threads (id, title, created_at, updated_at, channel_id, thread_ts, \
             fetch_status, source, workspace, fetched_at) \
             VALUES (?, 'T', 'c', 'u', ?, ?, 'ready', 'telegram', ?, ?)",
        )
        .bind(id).bind(ch).bind(format!("1700000000.{id}")).bind(ws).bind(at)
        .execute(&db)
        .await
        .unwrap();
    }
    source_row(&db, "s1", "slack", "C1", Some(LINK)).await;
    let got: Vec<(String, String, u32, Option<String>)> = import::list_chats(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|c| (c.key, c.name, c.thread_count, c.last_import_at))
        .collect();
    assert_eq!(
        got,
        vec![
            ("tg:1".into(), "Chat A".into(), 3, Some("2026-12-03T00:00:00Z".into())),
            ("tg:2".into(), "Chat B".into(), 1, Some("2026-12-02T00:00:00Z".into())),
        ]
    );
}

// ---- refresh, re-translate, restart ----------------------------------------

#[tokio::test]
async fn refresh_of_a_telegram_thread_asks_for_reimport_without_network() {
    let env = tg_env("tg-refresh").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    let e = env.state.refresh(&id).await.unwrap_err();
    assert_eq!(e.code, REIMPORT_REQUIRED);
    assert_eq!(env.status(&id).await.0, "ready", "status unchanged");
    assert!(env.state.pop().is_none(), "nothing queued");
    assert!(env.mock.requests("").is_empty());
}

#[tokio::test]
async fn a_telegram_job_without_a_payload_ends_reimport_required() {
    let env = tg_env("tg-no-payload").await;
    source_row(&env.db, "t-row", "telegram", "tg:1", None).await;
    env.state.run_one("t-row", false).await;
    assert_eq!(env.status("t-row").await.1.as_deref(), Some(REIMPORT_REQUIRED));
    assert!(env.mock.requests("").is_empty());
}

#[tokio::test]
async fn retranslate_on_a_telegram_thread_translates_without_reimport() {
    let env = tg_env("tg-retranslate").await;
    crate::commands::settings::set_setting(&env.db, "threads.translate_default.telegram", "true").await.unwrap();
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    let calls = env.engine.calls();
    env.state.retranslate(&id).await.unwrap();
    run_all(&env).await;
    assert!(env.engine.calls() > calls);
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code), ("ready", None));
    assert!(msgs(&env, &id).await.iter().all(|m| m.2 == "done"));
}

/// A restart: the queue and the handed-over threads are gone, the DB stays.
fn restart(env: &Env, ids: &[String]) {
    *env.state.queue.lock().unwrap() = Queue::default();
    env.state.ctx.imports.drop_ids(ids);
}

#[tokio::test]
async fn restart_mid_translate_only_pass_finishes_a_telegram_thread() {
    use crate::commands::thread_translate::set_translate;
    let env = tg_env("tg-restart").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    set_translate(&env.state, &id, true).await.unwrap();
    restart(&env, std::slice::from_ref(&id));
    sqlx::query("UPDATE slack_threads SET fetch_status = 'translating' WHERE id = ?").bind(&id).execute(&env.db).await.unwrap();
    env.state.startup_recover().await;
    run_all(&env).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code), ("ready", None));
    assert!(msgs(&env, &id).await.iter().all(|m| m.2 == "done"));
}

#[tokio::test]
async fn a_restarted_telegram_row_without_messages_asks_for_reimport() {
    let env = tg_env("tg-restart-empty").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    restart(&env, std::slice::from_ref(&id));
    env.state.startup_recover().await;
    run_all(&env).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some(REIMPORT_REQUIRED));
}

#[tokio::test]
async fn refresh_works_with_slack_off_and_telegram_on() {
    let env = tg_env("tg-slack-off").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    run_all(&env).await;
    set_slack(&env.db, false).await;
    let on = sources::require_shared(&env.db).await.unwrap();
    assert!(sources::require_visible(&env.db, &id, &on).await.is_ok(), "the row's own source opens it");
    assert_eq!(env.state.refresh(&id).await.unwrap_err().code, REIMPORT_REQUIRED);
    env.state.retranslate(&id).await.unwrap();
    run_all(&env).await;
    assert_eq!(env.status(&id).await.0, "ready");
}

#[tokio::test]
async fn switching_translation_on_does_not_ask_for_reimport() {
    use crate::commands::thread_translate::set_translate;
    let env = tg_env("tg-switch-on").await;
    let path = write_export(&env, "a", GROUP);
    let id = import_ok(&env, &path, &chains(&[10])).await.remove(0);
    run_all(&env).await;
    set_translate(&env.state, &id, true).await.unwrap();
    run_all(&env).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code), ("ready", None));
    let calls = env.engine.calls();
    assert!(calls > 0);
    // A later re-import of the same file does not translate unchanged text again.
    import_ok(&env, &path, &chains(&[10])).await;
    run_all(&env).await;
    assert_eq!(env.engine.calls(), calls);
    assert!(msgs(&env, &id).await.iter().all(|m| m.2 == "done"));
}

#[tokio::test]
async fn deleting_a_row_drops_its_payload() {
    let env = tg_env("tg-delete").await;
    let id = import_ok(&env, &write_export(&env, "a", GROUP), &chains(&[10])).await.remove(0);
    let inbox = &env.state.ctx.imports;
    let waiting = inbox.take(&id).expect("the import hands its thread to the job");
    inbox.put(&id, waiting);
    env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    assert!(inbox.take(&id).is_none());
    assert!(env.state.pop().is_none());
}
