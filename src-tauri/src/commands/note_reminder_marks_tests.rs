use super::*;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

#[test]
fn a_mark_is_an_opaque_hash_of_the_note_and_its_deadline() {
    let key = mark_key("s1", "2026-12-10 17:00");
    assert_eq!(key.len(), 64);
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()), "{key}");
    assert!(!key.contains("s1") && !key.contains("2026"));
    assert_eq!(key, mark_key("s1", "2026-12-10 17:00"));
    assert_ne!(key, mark_key("s1", "2026-12-10 18:00"), "a new deadline has a new mark");
    assert_ne!(key, mark_key("s2", "2026-12-10 17:00"));
}

#[tokio::test]
async fn marks_are_stored_once_and_pruned_to_the_open_deadlines() {
    let db = db().await;
    let (a, b) = (mark_key("s1", "2026-12-10"), mark_key("s2", "2026-12-11"));
    assert!(!is_marked(&db, &a).await.unwrap());
    insert_mark(&db, &a).await.unwrap();
    insert_mark(&db, &a).await.unwrap();
    insert_mark(&db, &b).await.unwrap();
    assert_eq!(marked_keys(&db).await.unwrap(), HashSet::from([a.clone(), b.clone()]));

    prune(&db, &HashSet::from([b.clone(), mark_key("s3", "2026-12-12")])).await.unwrap();
    assert_eq!(marked_keys(&db).await.unwrap(), HashSet::from([b]));
    assert!(!is_marked(&db, &a).await.unwrap());
}

#[tokio::test]
async fn waiting_until_is_one_row_that_can_be_cleared() {
    let db = db().await;
    assert_eq!(waiting_until(&db).await.unwrap(), None);
    set_waiting_until(&db, Some("2026-12-10")).await.unwrap();
    set_waiting_until(&db, Some("2026-12-12")).await.unwrap();
    assert_eq!(waiting_until(&db).await.unwrap().as_deref(), Some("2026-12-12"));
    set_waiting_until(&db, None).await.unwrap();
    assert_eq!(waiting_until(&db).await.unwrap(), None);
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM secret_note_reminder_state").fetch_one(&db).await.unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn the_latest_unmarked_deadline_from_today_is_waiting() {
    let marked = HashSet::from(["m3".to_string()]);
    let dues = || vec![("m1".to_string(), "2026-12-09"), ("m2".to_string(), "2026-12-11"), ("m3".to_string(), "2026-12-20")];
    assert_eq!(latest_waiting(dues(), &marked, "2026-12-10").as_deref(), Some("2026-12-11"));
    assert_eq!(latest_waiting(dues(), &marked, "2026-12-12"), None, "past and marked ones do not wait");
    assert_eq!(latest_waiting(dues(), &HashSet::new(), "2026-12-12").as_deref(), Some("2026-12-20"));
}

#[test]
fn nothing_here_is_logged() {
    let src = include_str!("note_reminder_marks.rs");
    for word in ["tracing", "println!", "eprintln!", "dbg!", "log::"] {
        assert!(!src.contains(word), "{word}");
    }
}

/// A vault read prunes the marks while another connection holds the write lock: it waits
/// for that writer instead of failing the whole reminder list.
#[tokio::test]
async fn pruning_the_marks_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    let (a, b) = (mark_key("s1", "2026-12-10"), mark_key("s2", "2026-12-11"));
    insert_mark(&app.db, &a).await.unwrap();
    insert_mark(&app.db, &b).await.unwrap();
    // One stale key, so the prune has a row to delete.
    app.under_concurrent_writer(prune(&app.db, &HashSet::from([b.clone()]))).await.unwrap();
    assert_eq!(marked_keys(&app.db).await.unwrap(), HashSet::from([b]));
    app.close().await;
}
