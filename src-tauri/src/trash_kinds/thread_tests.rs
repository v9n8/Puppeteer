//! `trash_kinds::thread`: the Trash list, restore and purge of threads, through
//! the shared commands (`list_trash_items_inner`, `restore_item_inner`,
//! `purge_item_inner`) so the dispatch arms are covered too.

use super::*;
use crate::slack_threads::tests::memory_db;
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};

const KEY_CH: &str = "C0B83GHDTFG";
const KEY_TS: &str = "1789877283.026359";

/// A thread row; `deleted_at` None = live.
#[allow(clippy::too_many_arguments)]
async fn thread_row(
    db: &Db,
    id: &str,
    title: &str,
    source: &str,
    key: Option<(&str, &str)>,
    channel: Option<&str>,
    workspace: Option<&str>,
    deleted_at: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO slack_threads (id, title, project_id, created_at, updated_at, channel_id, \
         thread_ts, channel, workspace, fetch_status, source, deleted_at) \
         VALUES (?, ?, 'p1', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', ?, ?, ?, ?, 'ready', ?, ?)",
    )
    .bind(id)
    .bind(title)
    .bind(key.map(|k| k.0))
    .bind(key.map(|k| k.1))
    .bind(channel)
    .bind(workspace)
    .bind(source)
    .bind(deleted_at)
    .execute(db)
    .await
    .unwrap();
}

async fn deleted_at(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT deleted_at FROM slack_threads WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn count(db: &Db, sql: &str, id: &str) -> i64 {
    sqlx::query_scalar(sql).bind(id).fetch_one(db).await.unwrap()
}

fn temp_app_data(label: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("puppeteer-thread-trash-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn detail_names_the_source_and_the_channel_or_workspace() {
    assert_eq!(detail_of("slack", Some("dev"), Some("Malme")), "Slack · dev");
    assert_eq!(detail_of("telegram", None, Some("Team chat")), "Telegram · Team chat");
    assert_eq!(detail_of("discord", Some("  "), Some("Guild")), "Discord · Guild");
    assert_eq!(detail_of("slack", None, None), "Slack");
    assert_eq!(detail_of("matrix", Some("room"), None), "matrix · room");
}

#[test]
fn an_empty_title_shows_the_default_one() {
    assert_eq!(display_title("  Deploy failed "), "Deploy failed");
    assert_eq!(display_title("   "), store::DEFAULT_TITLE);
}

#[tokio::test]
async fn list_shows_only_trashed_threads_newest_first() {
    let db = memory_db().await;
    let k = Some((KEY_CH, KEY_TS));
    thread_row(&db, "t1", "Deploy failed", "slack", k, Some("dev"), Some("Malme"), Some("2026-12-20T00:00:00Z")).await;
    thread_row(&db, "t2", "Group talk", "telegram", None, None, Some("Team chat"), Some("2026-12-22T00:00:00Z")).await;
    thread_row(&db, "t3", "Live one", "discord", None, Some("general"), None, None).await;
    let items = list_trash_items_inner(&db).await.unwrap();
    let threads: Vec<_> = items.iter().filter(|i| i.kind == TrashKind::Thread).collect();
    assert_eq!(threads.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["t2", "t1"]);
    let t1 = threads[1];
    assert_eq!(t1.name, "Deploy failed");
    assert_eq!(t1.detail.as_deref(), Some("Slack · dev"));
    assert_eq!((t1.project_id.as_deref(), t1.project_name.as_deref()), (Some("p1"), Some("proj")));
    assert_eq!(t1.deleted_at, "2026-12-20T00:00:00Z");
    assert_eq!(t1.created_at, "2026-12-01T00:00:00Z");
    assert_eq!(threads[0].detail.as_deref(), Some("Telegram · Team chat"));
}

#[tokio::test]
async fn trash_moves_a_live_thread_once() {
    let db = memory_db().await;
    thread_row(&db, "t1", "A", "slack", None, None, None, None).await;
    assert!(trash(&db, "t1").await.unwrap());
    assert!(deleted_at(&db, "t1").await.is_some());
    assert!(!trash(&db, "t1").await.unwrap(), "in the Trash already");
    assert!(!trash(&db, "gone").await.unwrap());
}

#[tokio::test]
async fn restore_brings_it_back_and_requeues_a_cut_job() {
    let db = memory_db().await;
    thread_row(&db, "t1", "A", "slack", None, None, None, Some("2026-12-20T00:00:00Z")).await;
    sqlx::query("UPDATE slack_threads SET fetch_status = 'fetching' WHERE id = 't1'")
        .execute(&db)
        .await
        .unwrap();
    restore_item_inner(&db, TrashKind::Thread, "t1").await.unwrap();
    assert_eq!(deleted_at(&db, "t1").await, None);
    assert_eq!(store::get_summary(&db, "t1").await.unwrap().fetch_status, "pending");
    assert_eq!(
        restore_item_inner(&db, TrashKind::Thread, "t1").await,
        Err(shared::NOT_IN_TRASH.to_string()),
        "a live thread is not restored"
    );
}

#[tokio::test]
async fn restore_is_refused_while_a_live_thread_has_the_key() {
    let db = memory_db().await;
    let k = Some((KEY_CH, KEY_TS));
    thread_row(&db, "old", "Bob's thread", "slack", k, None, None, Some("2026-12-20T00:00:00Z")).await;
    thread_row(&db, "new", "Re-added", "slack", k, None, None, None).await;
    let err = restore_item_inner(&db, TrashKind::Thread, "old").await.unwrap_err();
    assert!(err.starts_with("trash_name_taken: 'Bob's thread' "), "{err}");
    assert!(deleted_at(&db, "old").await.is_some(), "stays in the Trash");
    // Once the live one is in the Trash too, the old one may come back.
    assert!(trash(&db, "new").await.unwrap());
    restore_item_inner(&db, TrashKind::Thread, "old").await.unwrap();
}

#[tokio::test]
async fn purge_refuses_a_live_thread() {
    let db = memory_db().await;
    let app_data = temp_app_data("live");
    thread_row(&db, "t1", "A", "slack", None, None, None, None).await;
    let err = purge_item_inner(&db, &app_data, TrashKind::Thread, "t1").await.unwrap_err();
    assert_eq!(err, shared::NOT_IN_TRASH);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM slack_threads WHERE id = ?", "t1").await, 1);
    let _ = std::fs::remove_dir_all(&app_data);
}

#[tokio::test]
async fn purge_deletes_the_rows_and_the_dir() {
    let db = memory_db().await;
    let app_data = temp_app_data("purge");
    thread_row(&db, "t1", "A", "slack", None, None, None, Some("2026-12-20T00:00:00Z")).await;
    thread_row(&db, "t2", "B", "slack", None, None, None, Some("2026-12-20T00:00:00Z")).await;
    for sql in [
        "INSERT INTO slack_messages (thread_id, ts, seq, src_hash) VALUES (?, '1.0', 0, 'h')",
        "INSERT INTO slack_files (id, thread_id, name, created_at) VALUES ('f-' || ?1, ?1, 'a.png', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) \
         VALUES ('r-' || ?1, 'p1', 'session', 'done', 'claude', 'c')",
        "INSERT INTO slack_thread_runs (thread_id, run_id, project_id, source, linked_at) \
         VALUES (?1, 'r-' || ?1, 'p1', 'manual', 'c')",
    ] {
        for id in ["t1", "t2"] {
            sqlx::query(sql).bind(id).execute(&db).await.unwrap();
        }
    }
    let dir = store::thread_dir(&app_data, "t1").join("files");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.png"), b"png").unwrap();

    let out = purge_item_inner(&db, &app_data, TrashKind::Thread, "t1").await.unwrap();
    assert_eq!(out, PurgeOutcome::default());
    for (table, col) in [
        ("slack_threads", "id"),
        ("slack_messages", "thread_id"),
        ("slack_files", "thread_id"),
        ("slack_thread_runs", "thread_id"),
    ] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE {col} = ?");
        assert_eq!(count(&db, &sql, "t1").await, 0, "{table} of t1");
        assert_eq!(count(&db, &sql, "t2").await, 1, "{table} of t2 untouched");
    }
    assert!(!store::thread_dir(&app_data, "t1").exists());
    let _ = std::fs::remove_dir_all(&app_data);
}

#[tokio::test]
async fn a_dir_that_cannot_be_removed_is_a_leftover() {
    let db = memory_db().await;
    let app_data = temp_app_data("leftover");
    thread_row(&db, "t1", "A", "slack", None, None, None, Some("2026-12-20T00:00:00Z")).await;
    // A file where the dir should be: `remove_dir_all` fails on every OS.
    let path = store::thread_dir(&app_data, "t1");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"not a dir").unwrap();
    let out = purge_item_inner(&db, &app_data, TrashKind::Thread, "t1").await.unwrap();
    assert_eq!(out.leftovers, [path.to_string_lossy().into_owned()]);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM slack_threads WHERE id = ?", "t1").await, 0, "the row is gone");
    let _ = std::fs::remove_dir_all(&app_data);
}

/// A Restore landing between the purge's Trash check and its DELETE: the guarded
/// delete keeps the live thread and every child row (the purge then skips the dir).
#[tokio::test]
async fn the_guarded_delete_keeps_a_live_thread_and_its_messages() {
    let db = memory_db().await;
    thread_row(&db, "t1", "A", "slack", None, None, None, None).await;
    for sql in [
        "INSERT INTO slack_messages (thread_id, ts, seq, src_hash) VALUES (?, '1.0', 0, 'h')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) \
         VALUES ('r-' || ?1, 'p1', 'session', 'done', 'claude', 'c')",
        "INSERT INTO slack_thread_runs (thread_id, run_id, project_id, source, linked_at) \
         VALUES (?1, 'r-' || ?1, 'p1', 'manual', 'c')",
    ] {
        sqlx::query(sql).bind("t1").execute(&db).await.unwrap();
    }

    assert!(store::delete_rows(&db, &["t1".to_string()], true).await.unwrap().is_empty());
    for (table, col) in [("slack_threads", "id"), ("slack_messages", "thread_id"), ("slack_thread_runs", "thread_id")] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE {col} = ?");
        assert_eq!(count(&db, &sql, "t1").await, 1, "{table} of the live thread stays");
    }
}
