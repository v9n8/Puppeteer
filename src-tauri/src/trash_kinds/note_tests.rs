//! Notes in the Trash: the kind file, and the Notes list, search and detail
//! that must not see them.

use super::*;
use crate::commands::notes::{add_note_inner, get_note, list_notes_inner};
use crate::slack_threads::tests::memory_db;
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};

async fn insert_run(db: &Db, id: &str) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) \
         VALUES (?, 'p1', 'session', 'done', 'claude', '2026-01-01')",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
}

async fn note(db: &Db, title: &str) -> String {
    add_note_inner(db, title, "body", None, None).await.unwrap().id
}

async fn link(db: &Db, note_id: &str, run_id: &str) {
    item_links::link(db, ItemKind::Note, note_id, run_id, "manual").await.unwrap();
}

async fn listed(db: &Db, query: Option<&str>) -> Vec<String> {
    list_notes_inner(db, None, query).await.unwrap().into_iter().map(|n| n.id).collect()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_trashed_note_is_hidden_and_keeps_its_links() {
    let db = memory_db().await;
    insert_run(&db, "r1").await;
    let a = note(&db, "Release plan").await;
    let b = note(&db, "Release notes").await;
    link(&db, &a, "r1").await;

    assert!(trash(&db, &a).await.unwrap());
    assert!(!trash(&db, &a).await.unwrap(), "in the Trash already");
    assert_eq!(listed(&db, None).await, [b.clone()]);
    assert_eq!(listed(&db, Some("release")).await, [b.clone()], "search hides it too");
    assert_eq!(get_note(&db, &a).await.unwrap_err(), format!("note not found: {a}"));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM note_runs").await, 1, "the link stays");
}

#[tokio::test]
async fn trash_many_moves_every_live_note() {
    let db = memory_db().await;
    let a = note(&db, "A").await;
    let b = note(&db, "B").await;
    let c = note(&db, "C").await;
    let ids = vec![a, b, "gone".to_string()];

    assert_eq!(trash_many(&db, &ids).await.unwrap(), 2, "an unknown id is skipped");
    assert_eq!(listed(&db, None).await, [c]);
    assert_eq!(trash_many(&db, &ids).await.unwrap(), 0, "nothing left to move");
    assert_eq!(trash_many(&db, &[]).await.unwrap(), 0);
}

#[tokio::test]
async fn the_trash_lists_notes_by_their_shown_name() {
    let db = memory_db().await;
    sqlx::query(
        "INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at, deleted_at) VALUES \
         ('titled', '  Plan  ', 'body', 'p1', 0, 'c1', 'u', '2026-12-03T00:00:00+00:00'), \
         ('lined', '', '\n  first line  \nsecond', NULL, 1, 'c2', 'u', '2026-12-02T00:00:00+00:00'), \
         ('blank', '', '', NULL, 2, 'c3', 'u', '2026-12-01T00:00:00+00:00'), \
         ('live', 'Live', '', NULL, 3, 'c4', 'u', NULL)",
    )
    .execute(&db)
    .await
    .unwrap();

    let items = list_trash_items_inner(&db).await.unwrap();
    let got: Vec<_> = items
        .iter()
        .map(|i| (i.kind, i.id.as_str(), i.name.as_str(), i.project_name.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (TrashKind::Note, "titled", "Plan", Some("proj")),
            (TrashKind::Note, "lined", "first line", None),
            (TrashKind::Note, "blank", "", None),
        ],
        "the last trashed first"
    );
    assert_eq!(items[0].project_id.as_deref(), Some("p1"));
    assert_eq!((items[0].deleted_at.as_str(), items[0].created_at.as_str()), ("2026-12-03T00:00:00+00:00", "c1"));
    assert!(items.iter().all(|i| i.detail.is_none()));
}

#[tokio::test]
async fn a_restored_note_comes_back_with_its_links() {
    let db = memory_db().await;
    insert_run(&db, "r1").await;
    let a = note(&db, "A").await;
    link(&db, &a, "r1").await;
    assert!(trash(&db, &a).await.unwrap());

    restore_item_inner(&db, TrashKind::Note, &a).await.unwrap();
    assert_eq!(listed(&db, None).await, [a.clone()]);
    assert_eq!(get_note(&db, &a).await.unwrap().linked_run_count, 1);
    assert_eq!(
        restore_item_inner(&db, TrashKind::Note, &a).await,
        Err(shared::NOT_IN_TRASH.to_string()),
        "a live note"
    );
    assert_eq!(restore(&db, "gone").await, Err(shared::NOT_IN_TRASH.to_string()));
}

#[tokio::test]
async fn purge_deletes_a_trashed_note_with_its_links_only() {
    let db = memory_db().await;
    let app_data = std::env::temp_dir();
    insert_run(&db, "r1").await;
    let a = note(&db, "A").await;
    let b = note(&db, "B").await;
    link(&db, &a, "r1").await;
    link(&db, &b, "r1").await;

    assert_eq!(
        purge_item_inner(&db, &app_data, TrashKind::Note, &a).await,
        Err(shared::NOT_IN_TRASH.to_string()),
        "a live note is refused"
    );
    assert!(trash(&db, &a).await.unwrap());
    assert_eq!(purge_item_inner(&db, &app_data, TrashKind::Note, &a).await, Ok(PurgeOutcome::default()));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM notes").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM note_runs").await, 1, "only b's link is left");
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

/// A Restore landing between the purge's Trash check and its DELETE: the guarded
/// delete refuses the live note and keeps its links.
#[tokio::test]
async fn the_guarded_purge_keeps_a_live_note_and_its_links() {
    let db = memory_db().await;
    insert_run(&db, "r1").await;
    let a = note(&db, "A").await;
    link(&db, &a, "r1").await;

    assert_eq!(
        crate::commands::notes::purge_trashed_note(&db, &a).await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM notes").await, 1, "the live note stays");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM note_runs").await, 1, "and its link");

    assert!(trash(&db, &a).await.unwrap());
    assert_eq!(crate::commands::notes::purge_trashed_note(&db, &a).await, Ok(()));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM notes").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM note_runs").await, 0);
}
