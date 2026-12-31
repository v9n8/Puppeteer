//! Meeting notes of Calendar events: migration `*_calendar_event_notes` and the two commands.

use super::*;
use crate::db::test_support::db_before;
use std::path::Path;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

async fn ensure(db: &Db, event_id: &str) -> EnsuredNote {
    ensure_inner(
        db,
        "acc",
        "cal",
        event_id,
        "Sprint planning · 30/12/2026",
        "Time: 10:00",
    )
    .await
    .unwrap()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

async fn linked_note(db: &Db, event_id: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT note_id FROM calendar_event_notes WHERE account_id = 'acc' AND calendar_id = 'cal' AND event_id = ?",
    )
    .bind(event_id)
    .fetch_optional(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn ensure_twice_returns_the_same_note() {
    let db = db().await;
    let first = ensure(&db, "ev1").await;
    assert!(first.created);
    assert_eq!(first.title, "Sprint planning · 30/12/2026");
    let second = ensure(&db, "ev1").await;
    assert_eq!(second.note_id, first.note_id);
    assert!(!second.created, "a live note is reused, nothing written");
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        1
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM notes").await, 1);
    // The note went through the notes creation path: content kept, no project yet.
    let (content, project): (String, Option<String>) =
        sqlx::query_as("SELECT content, project_id FROM notes WHERE id = ?")
            .bind(&first.note_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(content, "Time: 10:00");
    assert_eq!(project, None);
}

#[tokio::test]
async fn concurrent_ensures_leave_one_row_and_one_note() {
    let db = db().await;
    let (a, b) = tokio::join!(ensure(&db, "ev1"), ensure(&db, "ev1"));
    assert_eq!(a.note_id, b.note_id);
    assert_eq!(
        a.created as u8 + b.created as u8,
        1,
        "exactly one call created the note"
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        1
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM notes").await,
        1,
        "the loser's fresh note is dropped"
    );
    assert_eq!(
        linked_note(&db, "ev1").await.as_deref(),
        Some(a.note_id.as_str())
    );
}

#[tokio::test]
async fn get_skips_a_trashed_note_and_ensure_repoints() {
    let db = db().await;
    let old = ensure(&db, "ev1").await;
    assert!(crate::trash_kinds::note::trash(&db, &old.note_id)
        .await
        .unwrap());
    let map = get_inner(&db, "acc", "cal", &["ev1".to_string()])
        .await
        .unwrap();
    assert!(map.is_empty(), "{:?}", map.keys());

    let new = ensure(&db, "ev1").await;
    assert!(new.created);
    assert_ne!(new.note_id, old.note_id);
    assert_eq!(
        linked_note(&db, "ev1").await.as_deref(),
        Some(new.note_id.as_str())
    );
    // The trashed note is left as it was, still restorable.
    let deleted_at: Option<String> =
        sqlx::query_scalar("SELECT deleted_at FROM notes WHERE id = ?")
            .bind(&old.note_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(deleted_at.is_some());
    let map = get_inner(&db, "acc", "cal", &["ev1".to_string()])
        .await
        .unwrap();
    assert_eq!(map["ev1"].note_id, new.note_id);
}

#[tokio::test]
async fn get_returns_titles_for_known_events_only() {
    let db = db().await;
    let one = ensure(&db, "ev1").await;
    let two = ensure_inner(&db, "acc", "cal", "ev2", "Retro", "")
        .await
        .unwrap();
    // Same event id under another calendar and another account: not the same meeting.
    let other_calendar = ensure_inner(&db, "acc", "other", "ev3", "Elsewhere", "")
        .await
        .unwrap();
    let other_account = ensure_inner(&db, "acc2", "cal", "ev3", "Elsewhere", "")
        .await
        .unwrap();
    assert!(other_calendar.created && other_account.created);
    assert_ne!(other_calendar.note_id, other_account.note_id);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        4
    );

    let ids = ["ev1", "ev2", "ev3", "unknown"].map(String::from);
    let map = get_inner(&db, "acc", "cal", &ids).await.unwrap();
    assert_eq!(map.len(), 2, "{:?}", map.keys());
    assert_eq!(map["ev1"].note_id, one.note_id);
    assert_eq!(map["ev1"].title, "Sprint planning · 30/12/2026");
    assert_eq!(map["ev2"].note_id, two.note_id);
    assert_eq!(map["ev2"].title, "Retro");

    assert!(get_inner(&db, "acc", "cal", &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_orphan_row_is_ignored_and_repointed() {
    let db = db().await;
    let old = ensure(&db, "ev1").await;
    // A row left behind without its note (a connection with foreign keys off).
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notes WHERE id = ?")
        .bind(&old.note_id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        linked_note(&db, "ev1").await.as_deref(),
        Some(old.note_id.as_str())
    );

    assert!(get_inner(&db, "acc", "cal", &["ev1".to_string()])
        .await
        .unwrap()
        .is_empty());
    let new = ensure(&db, "ev1").await;
    assert!(new.created);
    assert_eq!(
        linked_note(&db, "ev1").await.as_deref(),
        Some(new.note_id.as_str())
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        1
    );
}

#[tokio::test]
async fn blank_ids_are_refused() {
    let db = db().await;
    let one = ["ev1".to_string()];
    assert!(get_inner(&db, " ", "cal", &one).await.is_err());
    assert!(get_inner(&db, "acc", "", &one).await.is_err());
    assert!(get_inner(&db, "acc", "cal", &["".to_string()])
        .await
        .is_err());
    let too_many: Vec<String> = (0..=MAX_EVENT_IDS).map(|i| format!("ev{i}")).collect();
    assert_eq!(too_many.len(), 201);
    assert!(get_inner(&db, "acc", "cal", &too_many).await.is_err());
    assert!(get_inner(&db, "acc", "cal", &too_many[..200]).await.is_ok());

    assert!(ensure_inner(&db, "", "cal", "ev1", "t", "c").await.is_err());
    assert!(ensure_inner(&db, "acc", " ", "ev1", "t", "c")
        .await
        .is_err());
    assert!(ensure_inner(&db, "acc", "cal", "", "t", "c").await.is_err());
    // An empty note is refused by the notes creation path itself.
    assert!(ensure_inner(&db, "acc", "cal", "ev1", " ", "")
        .await
        .is_err());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM notes").await, 0);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        0
    );
}

#[tokio::test]
async fn quotes_wildcards_and_duplicates_in_ids_are_plain_values() {
    let db = db().await;
    let quoted = ensure(&db, "it's").await;
    let percent = ensure(&db, "50%_off").await;
    ensure(&db, "a|b/ü").await;

    let ids = ["it's", "it's", "50%_off", "%", "_", "' OR '1'='1"].map(String::from);
    let map = get_inner(&db, "acc", "cal", &ids).await.unwrap();
    assert_eq!(map.len(), 2, "{:?}", map.keys());
    assert_eq!(map["it's"].note_id, quoted.note_id);
    assert_eq!(map["50%_off"].note_id, percent.note_id);
    assert!(linked_note(&db, "a|b/ü").await.is_some());
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        3
    );
}

async fn set(db: &Db, key: &str, value: &str) {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_calendar_gate_answers_before_the_notes_gate() {
    let db = db().await;
    set(&db, "feature.integrations.google", "true").await;
    set(&db, "feature.productivity.calendar", "true").await;
    set(&db, "feature.productivity.notes", "false").await;
    // Notes off alone: the calendar gate passes, the notes gate refuses.
    assert_eq!(crate::commands::gcalendar::require(&db).await, Ok(()));
    assert_eq!(
        crate::features::require(&db, crate::commands::notes::FEATURE).await,
        Err("feature_disabled: productivity.notes".into())
    );
    // Google off too: the first line of each command already refuses, with Google's error.
    set(&db, "feature.integrations.google", "false").await;
    assert_eq!(
        crate::commands::gcalendar::require(&db).await,
        Err("feature_disabled: integrations.google".into())
    );
}

/// The migration's file name, whatever number it got at merge (a renumber is then a rename).
fn notes_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_calendar_event_notes.sql"))
        .expect("no *_calendar_event_notes.sql in src-tauri/migrations")
}

#[tokio::test]
async fn migration_runs_on_a_database_with_notes() {
    let db = db_before(&notes_migration()).await;
    for sql in [
        "INSERT INTO notes (id, title, content, position, created_at, updated_at) VALUES ('n1', 'Plan', 'body', 0, 'c', 'u')",
        "INSERT INTO notes (id, title, content, position, created_at, updated_at, deleted_at) \
         VALUES ('n2', 'Old', 'gone', 1, 'c', 'u', 'd')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let notes: Vec<(String, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, title, content, deleted_at FROM notes ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
    let s = String::from;
    assert_eq!(
        notes,
        [
            (s("n1"), s("Plan"), s("body"), None),
            (s("n2"), s("Old"), s("gone"), Some(s("d")))
        ]
    );

    let columns: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT name, \"notnull\", pk FROM pragma_table_info('calendar_event_notes') ORDER BY cid",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        columns,
        [
            (s("account_id"), 1, 1),
            (s("calendar_id"), 1, 2),
            (s("event_id"), 1, 3),
            (s("note_id"), 1, 0),
            (s("created_at"), 1, 0),
        ]
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_calendar_event_notes_note'").await,
        1
    );

    // Hard-deleting a linked note drops its row; a row for a missing note is refused.
    sqlx::query("INSERT INTO calendar_event_notes VALUES ('acc', 'cal', 'ev1', 'n1', 'c')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM notes WHERE id = 'n1'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM calendar_event_notes").await,
        0
    );
    assert!(sqlx::query(
        "INSERT INTO calendar_event_notes VALUES ('acc', 'cal', 'ev1', 'missing', 'c')"
    )
    .execute(&db)
    .await
    .is_err());
}

#[tokio::test]
async fn commands_are_gated_registered_and_desktop_only() {
    let handlers = include_str!("../handlers.rs");
    let src = include_str!("gcalendar_notes.rs").replace("\r\n", "\n");
    for name in ["calendar_event_note_get", "calendar_event_note_ensure"] {
        assert!(
            !crate::remote::command::ALLOW_LIST.contains(&name),
            "{name} must stay desktop-only"
        );
        assert!(
            handlers.contains(&format!("gcalendar_notes::{name},")),
            "{name} not registered"
        );
        // The signature spans several lines; the body starts after the line ending in `{`.
        let body = src.split(&format!("pub async fn {name}(")).nth(1).unwrap();
        let mut lines = body
            .lines()
            .skip_while(|l| !l.ends_with('{'))
            .skip(1)
            .map(str::trim);
        assert_eq!(
            lines.next(),
            Some("crate::commands::gcalendar::require(db.inner()).await?;"),
            "{name}"
        );
        assert_eq!(
            lines.next(),
            Some("crate::features::require(db.inner(), crate::commands::notes::FEATURE).await?;"),
            "{name}"
        );
    }

    let db = db().await;
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('feature.productivity.notes', 'false')")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        crate::features::require(&db, crate::commands::notes::FEATURE).await,
        Err("feature_disabled: productivity.notes".into())
    );
}
