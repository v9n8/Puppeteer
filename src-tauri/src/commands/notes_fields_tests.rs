//! Work fields of regular notes (NT-01): migration 0048 and `set_note_fields`.

use super::*;

const MIGRATION_0048: i64 = 48;

async fn memory_db() -> Db {
    sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap()
}

async fn db() -> Db {
    let db = memory_db().await;
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

fn patch(json: &str) -> NoteWorkPatch {
    serde_json::from_str(json).unwrap()
}

/// A note with all four fields set (deadline 2026-12-10 17:30, P1, todo).
async fn full_note(db: &Db) -> Note {
    let n = add_note_inner(db, "Ship", "release notes", None, None).await.unwrap();
    let p = patch(r#"{"due_date": "2026-12-10", "due_time": "17:30", "priority": 1, "status": "todo"}"#);
    set_note_fields_inner(db, &n.id, &p).await.unwrap()
}

async fn stored(db: &Db, id: &str) -> NoteWork {
    get_note(db, id).await.unwrap().work
}

async fn reminded_for(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT reminded_for FROM notes WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn mark_reminded(db: &Db, id: &str, key: &str) {
    sqlx::query("UPDATE notes SET reminded_for = ? WHERE id = ?")
        .bind(key)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn migration_0048_keeps_old_notes_and_adds_empty_fields() {
    let db = memory_db().await;
    let migrator = sqlx::migrate!("./migrations");
    // A user's DB right before this change: every migration up to 0045.
    for m in migrator.iter().filter(|m| m.version < MIGRATION_0048) {
        sqlx::raw_sql(&m.sql).execute(&db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at) \
         VALUES ('n1', 'Old', 'body', 'p1', 3, 'c', 'u')",
    )
    .execute(&db)
    .await
    .unwrap();
    let m = migrator.iter().find(|m| m.version == MIGRATION_0048).unwrap();
    sqlx::raw_sql(&m.sql).execute(&db).await.unwrap();

    let row = sqlx::query("SELECT * FROM notes WHERE id = 'n1'").fetch_one(&db).await.unwrap();
    let old: (String, String, String, Option<String>, i64, String, String) = (
        row.get("id"),
        row.get("title"),
        row.get("content"),
        row.get("project_id"),
        row.get("position"),
        row.get("created_at"),
        row.get("updated_at"),
    );
    assert_eq!(old, ("n1".into(), "Old".into(), "body".into(), Some("p1".into()), 3, "c".into(), "u".into()));
    assert_eq!(NoteWork::from_row(&row), NoteWork::default());
    assert_eq!(row.get::<Option<String>, _>("reminded_for"), None);
}

#[tokio::test]
async fn checks_refuse_a_bad_priority_or_status() {
    let db = db().await;
    let n = full_note(&db).await;
    for sql in [
        "UPDATE notes SET priority = 0 WHERE id = ?",
        "UPDATE notes SET priority = 4 WHERE id = ?",
        "UPDATE notes SET status = 'blocked' WHERE id = ?",
    ] {
        assert!(sqlx::query(sql).bind(&n.id).execute(&db).await.is_err(), "{sql}");
    }
    assert_eq!(stored(&db, &n.id).await, n.work, "the row is unchanged");
    for (priority, status) in [(4, "todo"), (1, "blocked")] {
        let insert = sqlx::query(
            "INSERT INTO notes (id, title, content, position, created_at, updated_at, priority, status) \
             VALUES ('bad', 't', '', 0, 'c', 'u', ?, ?)",
        )
        .bind(priority)
        .bind(status)
        .execute(&db)
        .await;
        assert!(insert.is_err(), "priority {priority}, status {status}");
    }
}

#[tokio::test]
async fn only_the_given_field_changes() {
    let db = db().await;
    let n = full_note(&db).await;
    let out = set_note_fields_inner(&db, &n.id, &patch(r#"{"priority": 3}"#)).await.unwrap();
    assert_eq!(out.work, NoteWork { priority: Some(3), ..n.work.clone() });
    assert_eq!(stored(&db, &n.id).await, out.work);
    assert_eq!((out.title.as_str(), out.content.as_str()), ("Ship", "release notes"));
}

#[tokio::test]
async fn null_clears_the_status_only() {
    let db = db().await;
    let n = full_note(&db).await;
    let out = set_note_fields_inner(&db, &n.id, &patch(r#"{"status": null}"#)).await.unwrap();
    assert_eq!(out.work, NoteWork { status: None, ..n.work });
}

#[tokio::test]
async fn a_time_without_a_date_is_refused_and_nothing_changes() {
    let db = db().await;
    let n = add_note_inner(&db, "t", "", None, None).await.unwrap();
    let before = get_note(&db, &n.id).await.unwrap();
    let err = set_note_fields_inner(&db, &n.id, &patch(r#"{"due_time": "09:00"}"#)).await;
    assert_eq!(err.unwrap_err(), crate::note_work::E_TIME_NEEDS_DATE);
    let after = get_note(&db, &n.id).await.unwrap();
    assert_eq!((after.work, after.updated_at), (before.work, before.updated_at));
}

#[tokio::test]
async fn clearing_the_date_clears_the_time() {
    let db = db().await;
    let n = full_note(&db).await;
    let out = set_note_fields_inner(&db, &n.id, &patch(r#"{"due_date": null}"#)).await.unwrap();
    assert_eq!((out.work.due_date, out.work.due_time), (None, None));
    assert_eq!(stored(&db, &n.id).await.due_time, None);
}

#[tokio::test]
async fn an_impossible_date_or_time_is_refused_and_nothing_changes() {
    let db = db().await;
    let n = full_note(&db).await;
    for (json, err) in [
        (r#"{"due_date": "2026-02-30"}"#, crate::note_work::E_DUE_DATE),
        (r#"{"due_time": "24:00"}"#, crate::note_work::E_DUE_TIME),
    ] {
        assert_eq!(set_note_fields_inner(&db, &n.id, &patch(json)).await.unwrap_err(), err, "{json}");
        assert_eq!(get_note(&db, &n.id).await.unwrap().updated_at, n.updated_at, "{json}");
    }
    assert_eq!(stored(&db, &n.id).await, n.work);
}

#[tokio::test]
async fn deadline_and_status_never_change_each_other() {
    let db = db().await;
    let n = full_note(&db).await;
    let moved = set_note_fields_inner(&db, &n.id, &patch(r#"{"due_date": "2026-12-11"}"#)).await.unwrap();
    assert_eq!(moved.work.status.as_deref(), Some("todo"));
    let cleared = set_note_fields_inner(&db, &n.id, &patch(r#"{"due_date": null}"#)).await.unwrap();
    assert_eq!(cleared.work.status.as_deref(), Some("todo"));
    set_note_fields_inner(&db, &n.id, &patch(r#"{"due_date": "2026-12-12", "due_time": "08:00"}"#))
        .await
        .unwrap();
    let done = set_note_fields_inner(&db, &n.id, &patch(r#"{"status": "done"}"#)).await.unwrap();
    assert_eq!(
        (done.work.due_date.as_deref(), done.work.due_time.as_deref()),
        (Some("2026-12-12"), Some("08:00"))
    );
}

#[tokio::test]
async fn list_and_get_carry_the_fields_as_top_level_keys() {
    let db = db().await;
    let n = full_note(&db).await;
    add_note_inner(&db, "plain", "", None, None).await.unwrap();
    mark_reminded(&db, &n.id, "2026-12-10 17:30").await;

    let list = list_notes_inner(&db, None, None).await.unwrap();
    let with = list.iter().find(|x| x.id == n.id).unwrap();
    assert_eq!(with.work, n.work);
    let plain = list.iter().find(|x| x.id != n.id).unwrap();
    assert_eq!(plain.work, NoteWork::default());

    let v = serde_json::to_value(with).unwrap();
    assert_eq!(v["due_date"], "2026-12-10");
    assert_eq!(v["due_time"], "17:30");
    assert_eq!(v["priority"], 1);
    assert_eq!(v["status"], "todo");
    assert!(v.get("work").is_none() && v.get("reminded_for").is_none());
    let v = serde_json::to_value(plain).unwrap();
    assert!(v["status"].is_null() && v["due_date"].is_null(), "unset fields are null, not missing");
    // A freshly added note answers with empty fields too.
    let added = serde_json::to_value(add_note_inner(&db, "new", "", None, None).await.unwrap()).unwrap();
    assert!(added["priority"].is_null());
}

#[tokio::test]
async fn the_command_is_refused_while_notes_are_off() {
    let db = db().await;
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('feature.productivity.notes', 'false')")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        crate::features::require(&db, FEATURE).await,
        Err("feature_disabled: productivity.notes".into())
    );
    // The command checks that gate before anything else, like every notes command.
    let src = include_str!("notes.rs").replace("\r\n", "\n");
    let body = src.split("pub async fn set_note_fields(").nth(1).unwrap();
    let first = body.lines().nth(1).unwrap().trim();
    assert_eq!(first, "crate::features::require(db.inner(), FEATURE).await?;");
}

#[tokio::test]
async fn a_change_bumps_updated_at_and_an_empty_patch_does_not() {
    let db = db().await;
    let n = add_note_inner(&db, "t", "", None, None).await.unwrap();
    sqlx::query("UPDATE notes SET updated_at = '2000-01-01T00:00:00+00:00' WHERE id = ?")
        .bind(&n.id)
        .execute(&db)
        .await
        .unwrap();
    let same = set_note_fields_inner(&db, &n.id, &patch("{}")).await.unwrap();
    assert_eq!(same.updated_at, "2000-01-01T00:00:00+00:00");
    let out = set_note_fields_inner(&db, &n.id, &patch(r#"{"priority": 2}"#)).await.unwrap();
    assert!(out.updated_at.as_str() > "2000-01-01T00:00:00+00:00", "{}", out.updated_at);
}

#[tokio::test]
async fn a_new_deadline_drops_the_reminder_mark() {
    let db = db().await;
    let n = full_note(&db).await;
    mark_reminded(&db, &n.id, "2026-12-10 17:30").await;

    // Status, priority, or the same deadline written again keep the mark.
    for json in [
        r#"{"status": "in_progress"}"#,
        r#"{"priority": 2}"#,
        r#"{"due_date": "2026-12-10", "due_time": "17:30"}"#,
    ] {
        set_note_fields_inner(&db, &n.id, &patch(json)).await.unwrap();
        assert_eq!(reminded_for(&db, &n.id).await.as_deref(), Some("2026-12-10 17:30"), "{json}");
    }
    // A new time, a new date, or no deadline at all drop it.
    for json in [r#"{"due_time": "18:00"}"#, r#"{"due_date": "2026-12-11"}"#, r#"{"due_date": null}"#] {
        mark_reminded(&db, &n.id, "old").await;
        set_note_fields_inner(&db, &n.id, &patch(json)).await.unwrap();
        assert_eq!(reminded_for(&db, &n.id).await, None, "{json}");
    }
}

#[tokio::test]
async fn an_unknown_note_is_an_error() {
    let db = db().await;
    let err = set_note_fields_inner(&db, "missing", &patch(r#"{"status": "done"}"#)).await;
    assert_eq!(err.unwrap_err(), "note not found: missing");
}

/// Remote mode: open like `update_note` (a Controller may call it, not audited).
#[test]
fn set_note_fields_is_open_to_a_controller_and_not_audited() {
    use crate::remote::guard::{audited_command, is_local_only_command};
    assert!(!is_local_only_command("set_note_fields"));
    assert!(!audited_command("set_note_fields"));
}

/// A temp-file WAL database (2 connections, 5 s busy timeout) and a second
/// connection that holds its write lock, like `sidecar-mcp` mid-write.
/// `runs::busy_db_tests` is private to `runs`, so the few lines are repeated here.
async fn wal_db() -> (Db, sqlx::sqlite::SqliteConnectOptions, std::path::PathBuf) {
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
    let dir = std::env::temp_dir().join(format!("puppeteer-notes-tx-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let opts = SqliteConnectOptions::new()
        .filename(dir.join("data.db"))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    let db = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(opts.clone().busy_timeout(std::time::Duration::from_secs(5)))
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    (db, opts, dir)
}

#[tokio::test]
async fn a_concurrent_write_is_not_undone() {
    use sqlx::Connection;
    let (db, opts, dir) = wal_db().await;
    let id = add_note_inner(&db, "Ship", "", None, None).await.unwrap().id;

    // The other writer has changed the priority but not committed yet.
    let mut holder = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
    sqlx::query("BEGIN IMMEDIATE").execute(&mut holder).await.unwrap();
    sqlx::query("UPDATE notes SET priority = 1 WHERE id = ?").bind(&id).execute(&mut holder).await.unwrap();

    let ours = {
        let (db, id) = (db.clone(), id.clone());
        tokio::spawn(async move { set_note_fields_inner(&db, &id, &patch(r#"{"status": "in_progress"}"#)).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    sqlx::query("COMMIT").execute(&mut holder).await.unwrap();
    holder.close().await.unwrap();

    let saved = tokio::time::timeout(std::time::Duration::from_secs(10), ours).await.expect("the save waits forever").unwrap().unwrap();
    assert_eq!((saved.work.priority, saved.work.status.as_deref()), (Some(1), Some("in_progress")));
    assert_eq!(stored(&db, &id).await.priority, Some(1), "the other write survives");

    // A refused patch rolls back and leaves the lock free for the next write.
    assert!(set_note_fields_inner(&db, &id, &patch(r#"{"priority": 9}"#)).await.is_err());
    set_note_fields_inner(&db, &id, &patch(r#"{"status": "done"}"#)).await.unwrap();
    assert_eq!(stored(&db, &id).await.priority, Some(1));
    db.close().await;
    let _ = std::fs::remove_dir_all(dir);
}
