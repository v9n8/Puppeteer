//! Work fields of notes in a settings backup (NT-01).

use super::super::tests::test_db;
use super::super::{Bundle, FORMAT, VERSION};
use super::*;

async fn insert_note(db: &Db, id: &str, position: i64) {
    sqlx::query(
        "INSERT INTO notes (id, title, content, position, created_at, updated_at) \
         VALUES (?, 'T', 'body', ?, 'c', 'u')",
    )
    .bind(id)
    .bind(position)
    .execute(db)
    .await
    .unwrap();
}

async fn work_of(db: &Db, id: &str) -> NoteWork {
    let row = sqlx::query("SELECT due_date, due_time, priority, status FROM notes WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap();
    NoteWork::from_row(&row)
}

fn full() -> NoteWork {
    NoteWork {
        due_date: Some("2026-12-10".into()),
        due_time: Some("17:30".into()),
        priority: Some(2),
        status: Some("in_progress".into()),
    }
}

/// `n-full` with every field and a reminder mark, `n-plain` with none.
async fn source_db() -> Db {
    let db = test_db().await;
    insert_note(&db, "n-full", 0).await;
    insert_note(&db, "n-plain", 1).await;
    sqlx::query(
        "UPDATE notes SET due_date = '2026-12-10', due_time = '17:30', priority = 2, \
         status = 'in_progress', reminded_for = '2026-12-10 17:30' WHERE id = 'n-full'",
    )
    .execute(&db)
    .await
    .unwrap();
    db
}

#[tokio::test]
async fn export_carries_the_fields_and_never_the_reminder_mark() {
    let db = source_db().await;
    let notes = collect(&db).await.unwrap();
    let json = serde_json::to_value(&notes).unwrap();
    let full = &json[0];
    assert_eq!(full["id"], "n-full");
    assert_eq!(full["due_date"], "2026-12-10");
    assert_eq!(full["due_time"], "17:30");
    assert_eq!(full["priority"], 2);
    assert_eq!(full["status"], "in_progress");
    let plain = &json[1];
    for key in ["due_date", "due_time", "priority", "status"] {
        assert!(plain[key].is_null(), "{key}");
    }
    let text = serde_json::to_string(&notes).unwrap();
    assert!(!text.contains("reminded_for") && !text.contains("\"work\""), "{text}");
}

#[tokio::test]
async fn a_backup_from_before_the_fields_imports_with_none() {
    let old: Bundle = serde_json::from_value(serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "exported_at": "now",
        "notes": [{
            "id": "n-old", "title": "Old", "content": "body", "position": 0,
            "created_at": "c", "updated_at": "u",
        }],
    }))
    .unwrap();
    assert!(old.notes[0].work.is_empty());
    let db = test_db().await;
    assert_eq!(import_note(&db, &old.notes[0]).await.unwrap(), Upsert::Created);
    assert_eq!(work_of(&db, "n-old").await, NoteWork::default());
}

#[tokio::test]
async fn fields_round_trip_into_an_empty_database() {
    let source = source_db().await;
    let file = serde_json::to_string(&collect(&source).await.unwrap()).unwrap();
    let entries: Vec<NoteEntry> = serde_json::from_str(&file).unwrap();

    let target = test_db().await;
    for entry in &entries {
        assert_eq!(import_note(&target, entry).await.unwrap(), Upsert::Created);
    }
    assert_eq!(work_of(&target, "n-full").await, full());
    assert_eq!(work_of(&target, "n-plain").await, NoteWork::default());
    let mark: Option<String> = sqlx::query_scalar("SELECT reminded_for FROM notes WHERE id = 'n-full'")
        .fetch_one(&target)
        .await
        .unwrap();
    assert_eq!(mark, None, "the mark stays on the machine that reminded");

    // Again: nothing changed. A changed field alone is an update.
    assert_eq!(import_note(&target, &entries[0]).await.unwrap(), Upsert::Unchanged);
    let mut done = entries.into_iter().next().unwrap();
    done.work.status = Some(Some("done".into()));
    // The local stamp `u` is unreadable, so a readable backup stamp counts as newer.
    done.updated_at = T0.into();
    assert_eq!(import_note(&target, &done).await.unwrap(), Upsert::Updated);
    assert_eq!(work_of(&target, "n-full").await.status.as_deref(), Some("done"));
}

#[tokio::test]
async fn an_entry_with_a_bad_field_is_refused_and_nothing_is_written() {
    let db = test_db().await;
    insert_note(&db, "n1", 0).await;
    let mut entry: NoteEntry = serde_json::from_value(serde_json::json!({
        "id": "n1", "title": "Changed", "content": "x", "position": 0,
        "created_at": "c", "updated_at": "u", "due_time": "09:00",
    }))
    .unwrap();
    assert_eq!(import_note(&db, &entry).await.unwrap_err(), crate::note_work::E_TIME_NEEDS_DATE);
    entry.id = "n2".into();
    entry.work = NoteWorkPatch { due_date: Some(Some("2026-13-01".into())), ..Default::default() };
    assert_eq!(import_note(&db, &entry).await.unwrap_err(), crate::note_work::E_DUE_DATE);
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM notes").fetch_all(&db).await.unwrap();
    assert_eq!(titles, ["T"]);
}

const T0: &str = "2026-12-01T10:00:00+00:00";

/// A local note `n1` with every work field and a reminder mark, last saved at `T0`.
async fn local_full_note() -> Db {
    let db = test_db().await;
    sqlx::query(
        "INSERT INTO notes (id, title, content, position, created_at, updated_at, due_date, due_time, \
         priority, status, reminded_for) VALUES ('n1', 'T', 'body', 0, 'c', ?, '2026-12-10', '17:30', 2, \
         'in_progress', '2026-12-10 17:30')",
    )
    .bind(T0)
    .execute(&db)
    .await
    .unwrap();
    db
}

/// An entry for `n1` titled `title`, stamped `updated_at`, plus the given work keys.
fn entry_for_n1(title: &str, updated_at: &str, work: serde_json::Value) -> NoteEntry {
    let mut json = serde_json::json!({
        "id": "n1", "title": title, "content": "body", "position": 0,
        "created_at": "c", "updated_at": updated_at,
    });
    json.as_object_mut().unwrap().extend(work.as_object().unwrap().clone());
    serde_json::from_value(json).unwrap()
}

async fn title_of(db: &Db, id: &str) -> String {
    sqlx::query_scalar("SELECT title FROM notes WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_newer_entry_without_work_keys_keeps_local_fields() {
    let db = local_full_note().await;
    let entry = entry_for_n1("New", "2026-12-01T11:00:00+00:00", serde_json::json!({}));
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Updated);
    assert_eq!(title_of(&db, "n1").await, "New");
    assert_eq!(work_of(&db, "n1").await, full());
}

#[tokio::test]
async fn a_newer_entry_with_null_clears_only_that_field() {
    let db = local_full_note().await;
    let work = serde_json::json!({ "priority": null, "status": "done" });
    let entry = entry_for_n1("T", "2026-12-01T11:00:00+00:00", work);
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Updated);
    let expected = NoteWork { priority: None, status: Some("done".into()), ..full() };
    assert_eq!(work_of(&db, "n1").await, expected);
}

#[tokio::test]
async fn an_older_entry_changes_nothing() {
    let db = local_full_note().await;
    let work = serde_json::json!({ "due_date": null, "priority": 1, "status": "done" });
    let entry = entry_for_n1("Old", "2026-12-01T09:00:00+00:00", work);
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Unchanged);
    assert_eq!(title_of(&db, "n1").await, "T");
    assert_eq!(work_of(&db, "n1").await, full());
}

#[tokio::test]
async fn an_equal_stamp_changes_nothing() {
    let db = local_full_note().await;
    // The same instant as T0, written in another offset.
    let entry = entry_for_n1("Other", "2026-12-01T19:00:00+09:00", serde_json::json!({ "status": "done" }));
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Unchanged);
    assert_eq!(title_of(&db, "n1").await, "T");
    assert_eq!(work_of(&db, "n1").await, full());
}

#[tokio::test]
async fn an_entry_without_a_readable_stamp_changes_nothing() {
    let db = local_full_note().await;
    let entry = entry_for_n1("Other", "u", serde_json::json!({ "status": "done" }));
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Unchanged);
    assert_eq!(title_of(&db, "n1").await, "T");
    assert_eq!(work_of(&db, "n1").await, full());
}

#[tokio::test]
async fn a_newer_entry_keeps_the_reminder_mark() {
    let db = local_full_note().await;
    let entry = entry_for_n1("New", "2026-12-01T11:00:00+00:00", serde_json::json!({ "status": "done" }));
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Updated);
    let mark: Option<String> = sqlx::query_scalar("SELECT reminded_for FROM notes WHERE id = 'n1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(mark.as_deref(), Some("2026-12-10 17:30"));
    // The same newer entry again finds nothing to change.
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Unchanged);
}

#[test]
fn is_newer_rules() {
    assert!(is_newer("2026-12-01T10:00:01Z", T0));
    assert!(!is_newer("2026-12-01T10:00:00Z", T0), "equal in another form");
    assert!(!is_newer("2026-12-01T10:00:00.000+00:00", "2026-12-01T10:00:00.000000Z"));
    assert!(is_newer("2026-12-01T10:00:00.5+00:00", T0), "fractional seconds count");
    assert!(!is_newer("2026-12-01T09:59:59Z", T0));
    assert!(!is_newer("u", T0), "unreadable backup stamp keeps the local note");
    assert!(!is_newer("", "u"));
    assert!(is_newer(T0, "u"), "unreadable local stamp loses");
}

#[test]
fn a_stamp_far_in_the_future_is_unreadable() {
    assert!(!is_newer("9999-12-31T00:00:00Z", T0), "would block every later backup");
    let soon = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    assert!(is_newer(&soon, T0), "a little clock skew is tolerated");
}

#[tokio::test]
async fn notes_in_the_trash_are_not_exported_and_a_backup_brings_them_back() {
    let db = local_full_note().await;
    insert_note(&db, "n2", 1).await;
    sqlx::query("UPDATE notes SET deleted_at = '2026-12-02T00:00:00+00:00' WHERE id = 'n1'")
        .execute(&db)
        .await
        .unwrap();
    let ids: Vec<String> = collect(&db).await.unwrap().into_iter().map(|n| n.id).collect();
    assert_eq!(ids, ["n2"]);

    // Even an older backup of it wins: the trashed note was not in the export.
    let entry = entry_for_n1("From backup", "2026-11-01T00:00:00+00:00", serde_json::json!({}));
    assert_eq!(import_note(&db, &entry).await.unwrap(), Upsert::Updated);
    assert_eq!(title_of(&db, "n1").await, "From backup");
    let deleted_at: Option<String> = sqlx::query_scalar("SELECT deleted_at FROM notes WHERE id = 'n1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(deleted_at, None, "out of the Trash");
}

#[tokio::test]
async fn importing_a_trashed_note_reports_it_left_the_trash() {
    let db = local_full_note().await;
    let entry = entry_for_n1("From backup", "2026-11-01T00:00:00+00:00", serde_json::json!({}));
    let mut report = ImportReport::default();
    assert!(!import_notes(&db, std::slice::from_ref(&entry), &mut report).await, "nothing in the Trash");
    sqlx::query("UPDATE notes SET deleted_at = '2026-12-02T00:00:00+00:00' WHERE id = 'n1'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(trashed_note_count(&db).await, 1);
    assert!(import_notes(&db, std::slice::from_ref(&entry), &mut report).await);
    assert_eq!(trashed_note_count(&db).await, 0);
    let counts = &report.counts["notes"];
    assert_eq!((counts.unchanged, counts.updated), (1, 1));
}

/// No AppHandle mock: the source shows the restore refetch runs after the notes import.
#[test]
fn the_backup_import_announces_a_note_back_from_the_trash() {
    let backup = include_str!("settings_backup.rs");
    assert!(backup.contains("notes_backup::import_all(app, db, &bundle.notes, &mut report).await;"));
    assert!(!backup.contains("import_note(db, entry)"), "notes import only through import_all");
    let notes = include_str!("settings_backup_notes.rs");
    let body = &notes[notes.find("async fn import_all(").unwrap()..];
    let body = &body[..body.find("\n}").unwrap()];
    assert!(body.contains("if import_notes(db, entries, report).await {"));
    assert!(body.contains("crate::trash_kinds::note::changed(app);"));
    assert!(body.contains("crate::commands::runs::notify_trash_changed(app);"));
}
