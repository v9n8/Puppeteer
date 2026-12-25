//! Threads in the Trash (`deleted_at`): the delete moves them there and keeps
//! their data; every read, by-id gate and background job leaves them out; adding
//! the same thread again brings the old row back.

use super::*;
use crate::slack_threads::telegram::bot_store;
use crate::slack_threads::telegram::bot_tests::{group_msg, BOT, PEER};
use crate::slack_threads::telegram::bot_threads;
use crate::slack_threads::telegram::import;
use super::telegram_bot::{seed_chain, watched_env};

async fn deleted_at(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT deleted_at FROM slack_threads WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

async fn stamp(db: &Db, id: &str) {
    sqlx::query("UPDATE slack_threads SET deleted_at = '2026-12-20T00:00:00Z' WHERE id = ?")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

fn trash_events(env: &Env) -> usize {
    *env.events.trash_changed.lock().unwrap()
}

#[tokio::test]
async fn delete_moves_to_the_trash_and_keeps_the_data() {
    let env = Env::new("trash-keep").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    run_links_fixture(&env.db, &id).await;
    let dir = env.app_data.join(format!("slack-threads/{id}"));
    assert!(dir.exists());

    env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    chrono::DateTime::parse_from_rfc3339(&deleted_at(&env.db, &id).await.expect("stamped")).unwrap();
    for table in ["slack_messages", "slack_files", "slack_thread_runs"] {
        let n = count(&env.db, &format!("SELECT COUNT(*) FROM {table}")).await;
        assert!(n > 0, "{table} kept");
    }
    assert!(dir.exists(), "files stay until the purge");
    assert!(env.events.changed.lock().unwrap().contains(&(id.clone(), "deleted".into())));
    assert_eq!(trash_events(&env), 1);

    // A second delete finds nothing to move.
    let before = env.events.changed.lock().unwrap().len();
    env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    assert_eq!(env.events.changed.lock().unwrap().len(), before);
    assert_eq!(trash_events(&env), 1);
}

/// One run `r-trash` of `p1` linked to `id`.
async fn run_links_fixture(db: &Db, id: &str) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) \
         VALUES ('r-trash', 'p1', 'session', 'done', 'claude', '2026-12-01')",
    )
    .execute(db)
    .await
    .unwrap();
    run_links::link(db, id, "r-trash", "manual").await.unwrap();
}

#[tokio::test]
async fn a_trashed_thread_is_hidden_from_every_read() {
    let env = Env::new("trash-hidden").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let other = env.add(&b_url()).await;
    run_links_fixture(&env.db, &id).await;
    let file_id: String = sqlx::query_scalar("SELECT id FROM slack_files WHERE thread_id = ? LIMIT 1")
        .bind(&id)
        .fetch_one(&env.db)
        .await
        .unwrap();
    let on = ["slack"];
    let ids = |v: Vec<store::SlackThreadSummary>| v.into_iter().map(|s| s.id).collect::<Vec<_>>();
    let title = store::get_summary(&env.db, &id).await.unwrap().title;
    assert_eq!(ids(store::list(&env.db, None, Some(title.as_str())).await.unwrap()), [id.clone()]);
    env.state.delete(std::slice::from_ref(&id)).await.unwrap();

    assert_eq!(ids(store::list(&env.db, None, None).await.unwrap()), [other.clone()]);
    assert!(store::list(&env.db, None, Some(title.as_str())).await.unwrap().is_empty(), "search");
    assert_eq!(store::get_summary(&env.db, &id).await.unwrap_err().code, "not_found");
    assert_eq!(sources::require_visible(&env.db, &id, &on).await.unwrap_err().code, "not_found");
    assert_eq!(sources::require_visible_file(&env.db, &file_id, &on).await.unwrap_err().code, "not_found");
    let both = [id.clone(), other.clone()];
    assert_eq!(sources::visible_ids(&env.db, &both, &on).await.unwrap(), [other.clone()]);
    assert_eq!(store::mark_seen(&env.db, &id).await.unwrap_err().code, "not_found");
    assert_eq!(store::rename(&env.db, &id, "New").await.unwrap_err().code, "not_found");
    assert_eq!(store::set_project(&env.db, &id, Some("p2")).await.unwrap_err().code, "not_found");
    assert!(run_links::threads_of_run(&env.db, "r-trash").await.unwrap().is_empty());
    assert_eq!(run_links::link(&env.db, &id, "r-trash", "picker").await.unwrap_err().code, "not_found");
}

#[tokio::test]
async fn telegram_import_list_skips_a_trashed_chat_thread() {
    let db = memory_db().await;
    for id in ["tg-a", "tg-b"] {
        sqlx::query(
            "INSERT INTO slack_threads (id, title, created_at, updated_at, channel_id, thread_ts, \
             workspace, fetch_status, source) \
             VALUES (?, 't', 'c', 'u', ?, '1.0', 'Chat', 'ready', 'telegram')",
        )
        .bind(id)
        .bind(format!("tg:{id}"))
        .execute(&db)
        .await
        .unwrap();
    }
    stamp(&db, "tg-a").await;
    let chats = import::list_chats(&db).await.unwrap();
    assert_eq!(chats.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["tg:tg-b"]);
}

#[tokio::test]
async fn resume_queues_live_pending_rows_only() {
    let db = memory_db().await;
    let app_data = temp_dir("trash-resume");
    let state = offline_state(&db, &app_data, &Tokens::default());
    source_row(&db, "live", "slack", "C0000000001", None).await;
    source_row(&db, "gone", "slack", "C0000000002", None).await;
    sqlx::query("UPDATE slack_threads SET fetch_status = 'pending'")
        .execute(&db)
        .await
        .unwrap();
    stamp(&db, "gone").await;
    state.resume().await;
    assert_eq!(state.pop().map(|(id, _)| id).as_deref(), Some("live"));
    assert!(state.pop().is_none());
    let _ = std::fs::remove_dir_all(&app_data);
}

#[tokio::test]
async fn a_job_on_a_trashed_row_stops_and_keeps_its_files() {
    let env = Env::new("trash-job").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let dir = env.app_data.join(format!("slack-threads/{id}"));
    stamp(&env.db, &id).await;
    assert_eq!(job::run_job(env.state.ctx(), &id).await, job::JobEnd::Deleted);
    assert!(dir.exists(), "a row in the Trash keeps its dir");
    assert_eq!(env.status(&id).await.0, "ready", "no write on the trashed row");
    // A row gone for good loses its dir.
    sqlx::query("DELETE FROM slack_threads WHERE id = ?").bind(&id).execute(&env.db).await.unwrap();
    assert_eq!(job::run_job(env.state.ctx(), &id).await, job::JobEnd::Deleted);
    assert!(!dir.exists());
}

#[tokio::test]
async fn the_bot_refresh_skips_a_trashed_thread() {
    let b = watched_env("trash-bot").await;
    seed_chain(&b).await;
    let id = b.add_link(&format!("https://t.me/c/{PEER}/10")).await.unwrap();
    b.env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    let changed = bot_store::apply_batch(
        &b.env.db,
        BOT,
        &[group_msg(6, 15, b.at(5), "reply 15", Some(14))],
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    assert!(!changed.is_empty());
    assert!(bot_threads::rows_to_refresh(&b.env.db, &changed).await.unwrap().is_empty());
    // The same reply reaches the thread once it is back.
    crate::trash_kinds::thread::restore(&b.env.db, &id).await.unwrap();
    assert_eq!(bot_threads::rows_to_refresh(&b.env.db, &changed).await.unwrap(), [id]);
}

#[tokio::test]
async fn adding_a_trashed_thread_again_revives_its_row() {
    let env = Env::new("trash-revive").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    assert_eq!(trash_events(&env), 1);

    let res = env.state.add_thread(LINK, None, None, false).await.unwrap();
    assert_eq!((res.id.as_str(), res.status), (id.as_str(), "existing"));
    assert!(res.revived);
    assert_eq!(deleted_at(&env.db, &id).await, None);
    assert_eq!(env.status(&id).await.0, "pending");
    assert_eq!(count(&env.db, "SELECT COUNT(*) FROM slack_threads").await, 1);
    assert_eq!(trash_events(&env), 2, "the Trash reloads");
    assert_eq!(env.state.pop().map(|(q, _)| q), Some(id.clone()), "queued again");
    assert!(!env.state.add_thread(LINK, None, None, false).await.unwrap().revived);
}

#[tokio::test]
async fn a_live_twin_wins_over_a_trashed_one() {
    let db = memory_db().await;
    source_row(&db, "old", "slack", CH, Some(LINK)).await;
    stamp(&db, "old").await;
    source_row(&db, "live", "slack", CH, Some(LINK)).await;
    let link = link::parse_thread_link_any(LINK).unwrap();
    let idle = |_: &str| false;
    let out = store::add_or_requeue(&db, "slack", &link, None, None, None, &idle).await.unwrap();
    assert_eq!((out.result.id.as_str(), out.result.revived), ("live", false));
    assert!(deleted_at(&db, "old").await.is_some(), "the trashed twin stays");
}

#[tokio::test]
async fn telegram_upsert_revives_a_trashed_row() {
    let db = memory_db().await;
    let chat = format!("tg:{PEER}");
    source_row(&db, "tg-old", "telegram", &chat, None).await;
    stamp(&db, "tg-old").await;
    let idle = |_: &str| false;
    let res = import::upsert_row(&db, &chat, ROOT, Some("p1"), &idle).await.unwrap();
    assert_eq!((res.id.as_str(), res.status, res.revived), ("tg-old", "existing", true));
    assert_eq!(deleted_at(&db, "tg-old").await, None);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM slack_threads").await, 1);
    let again = import::upsert_row(&db, &chat, ROOT, None, &idle).await.unwrap();
    assert_eq!((again.id.as_str(), again.revived), ("tg-old", false));
}

#[tokio::test]
async fn the_key_merge_never_touches_a_trashed_twin() {
    let env = Env::new("trash-merge").await;
    env.seed_thread();
    // A trashed row with the key, newer than the live legacy row that parses to it:
    // the old merge rule would have kept the trashed one and deleted the live one.
    source_row(&env.db, "trashed", "slack", CH, Some(LINK)).await;
    stamp(&env.db, "trashed").await;
    legacy_row(&env, "live-leg", Some(LINK), None, "2026-10-05").await;
    env.state.startup_recover().await;
    env.run("live-leg").await;
    let s = store::get_summary(&env.db, "live-leg").await.unwrap();
    assert_eq!((s.fetch_status.as_str(), s.channel_id.as_deref()), ("ready", Some(CH)));
    assert!(deleted_at(&env.db, "trashed").await.is_some(), "still in the Trash");
    assert!(!env.events.changed.lock().unwrap().iter().any(|(_, a)| a == "deleted"));
}
