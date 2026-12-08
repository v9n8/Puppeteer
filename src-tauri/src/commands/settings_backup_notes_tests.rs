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
    assert_eq!(old.notes[0].work, NoteWork::default());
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
    done.work.status = Some("done".into());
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
    entry.work = NoteWork { due_date: Some("2026-13-01".into()), ..NoteWork::default() };
    assert_eq!(import_note(&db, &entry).await.unwrap_err(), crate::note_work::E_DUE_DATE);
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM notes").fetch_all(&db).await.unwrap();
    assert_eq!(titles, ["T"]);
}
