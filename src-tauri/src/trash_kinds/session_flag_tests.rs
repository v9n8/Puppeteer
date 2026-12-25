//! Session flags in the Trash: sessions keep the flag while every list, tag
//! and backup leaves it out, a restore brings it back with its sessions, a
//! purge clears them, and "Restore defaults" brings back a trashed default.

use super::*;
use crate::commands::session_flags::{
    self as flags,
    tests::{add_run, run_flag, test_db},
    SessionFlag,
};
use crate::commands::session_flags_backup::{self as backup, FlagEntry, SessionFlagsBackup};
use crate::commands::settings_backup::ImportReport;
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};

fn ids(list: &[SessionFlag]) -> Vec<&str> {
    list.iter().map(|f| f.id.as_str()).collect()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

const MARKS: &str = "SELECT COUNT(*) FROM project_hidden_flags";

#[tokio::test]
async fn a_trashed_flag_stays_on_its_sessions_and_comes_back_with_them() {
    let db = test_db().await;
    add_run(&db, "r1", "p1", Some("in_progress")).await;
    add_run(&db, "r2", "p1", Some("in_progress")).await;
    flags::set_hidden(&db, "p1", "in_progress", true)
        .await
        .unwrap();
    flags::delete(&db, "in_progress").await.unwrap();

    assert_eq!(run_flag(&db, "r1").await.as_deref(), Some("in_progress"));
    assert_eq!(count(&db, MARKS).await, 1);
    assert!(!ids(&flags::list(&db, None).await.unwrap()).contains(&"in_progress"));
    assert!(!ids(&flags::list(&db, Some("p1")).await.unwrap()).contains(&"in_progress"));
    add_run(&db, "r3", "p1", None).await;
    assert_eq!(
        flags::tag_run(&db, "r3", Some("in_progress")).await,
        Err("Flag not found".to_string())
    );

    let listed = list_trash_items_inner(&db).await.unwrap();
    assert_eq!(listed.len(), 1);
    let item = &listed[0];
    assert_eq!(
        (item.kind, item.id.as_str(), item.name.as_str()),
        (TrashKind::SessionFlag, "in_progress", "In Progress")
    );
    assert_eq!(
        (
            item.project_id.as_deref(),
            item.project_name.as_deref(),
            item.detail.as_deref()
        ),
        (None, None, None)
    );
    chrono::DateTime::parse_from_rfc3339(&item.deleted_at).unwrap();

    restore_item_inner(&db, TrashKind::SessionFlag, "in_progress")
        .await
        .unwrap();
    let p1 = flags::list(&db, Some("p1")).await.unwrap();
    let back = p1
        .iter()
        .find(|f| f.id == "in_progress")
        .expect("listed again");
    assert_eq!(
        (back.run_count, back.hidden),
        (2, true),
        "its sessions and mark came back"
    );
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
    assert_eq!(
        restore(&db, "in_progress").await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
}

#[tokio::test]
async fn purge_clears_its_sessions_and_hidden_marks() {
    let db = test_db().await;
    let app_data = std::env::temp_dir();
    add_run(&db, "r", "p1", Some("in_progress")).await;
    flags::set_hidden(&db, "p1", "in_progress", true)
        .await
        .unwrap();
    assert_eq!(
        purge(&db, &app_data, "in_progress").await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
    assert_eq!(run_flag(&db, "r").await.as_deref(), Some("in_progress"));

    flags::delete(&db, "in_progress").await.unwrap();
    let outcome = purge_item_inner(&db, &app_data, TrashKind::SessionFlag, "in_progress")
        .await
        .unwrap();
    assert_eq!(outcome, PurgeOutcome::default());
    assert_eq!(run_flag(&db, "r").await, None);
    assert_eq!(count(&db, MARKS).await, 0);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM session_flags WHERE id = 'in_progress'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn a_restore_onto_a_taken_name_or_default_is_refused() {
    let db = test_db().await;
    let own = flags::create(&db, Some("p1"), "Blocked", "info")
        .await
        .unwrap();
    flags::delete(&db, &own.id).await.unwrap();
    // A name only the Trash holds is free.
    let twin = flags::create(&db, Some("p1"), "blocked", "info")
        .await
        .unwrap();
    let err = restore(&db, &own.id).await.unwrap_err();
    assert!(err.starts_with("trash_name_taken: 'Blocked' "), "{err}");
    flags::delete(&db, &twin.id).await.unwrap();
    restore(&db, &own.id).await.unwrap();

    // A live row that is the same default blocks too (the partial unique index).
    flags::delete(&db, "done").await.unwrap();
    sqlx::query(
        "INSERT INTO session_flags (id, name, color, builtin_key, created_at, updated_at) \
         VALUES ('shipped', 'Shipped', 'info', 'done', 'c', 'u')",
    )
    .execute(&db)
    .await
    .unwrap();
    let err = restore(&db, "done").await.unwrap_err();
    assert!(err.starts_with("trash_name_taken: 'Done' "), "{err}");
}

#[tokio::test]
async fn restore_defaults_brings_back_a_trashed_default_in_its_place() {
    let db = test_db().await;
    add_run(&db, "r", "p1", Some("done")).await;
    flags::update(&db, "done", None, Some("info"))
        .await
        .unwrap();
    flags::delete(&db, "done").await.unwrap();
    // The other flags of the scope reorder without it.
    let live = ["in_review", "in_progress", "todo", "backlog"].map(String::from);
    flags::reorder(&db, None, &live).await.unwrap();

    let restored = flags::restore_defaults(&db).await.unwrap();
    assert_eq!(ids(&restored), ["done"]);
    let done = &restored[0];
    assert_eq!(
        (done.color.as_str(), done.position, done.run_count),
        ("info", 4, 1)
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM session_flags WHERE builtin_key = 'done'"
        )
        .await,
        1,
        "no twin row"
    );
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_backup_leaves_out_a_trashed_flag_its_marks_and_sessions() {
    let db = test_db().await;
    let own = flags::create(&db, Some("p1"), "Mine", "info")
        .await
        .unwrap();
    add_run(&db, "r1", "p1", Some(&own.id)).await;
    add_run(&db, "r2", "p1", Some("in_progress")).await;
    flags::set_hidden(&db, "p1", "in_progress", true)
        .await
        .unwrap();
    flags::delete(&db, &own.id).await.unwrap();
    flags::delete(&db, "in_progress").await.unwrap();

    let out = backup::collect(&db).await.unwrap();
    let names = out
        .flags
        .iter()
        .map(|f| f.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Backlog", "To Do", "In Review", "Done"]);
    assert!(out.hidden.is_empty());
    assert!(out.runs.is_empty());
}

#[tokio::test]
async fn an_import_brings_back_the_trashed_flag_with_its_id_unless_a_live_one_has_its_name() {
    let db = test_db().await;
    let old = flags::create(&db, None, "Blocked", "info").await.unwrap();
    flags::delete(&db, &old.id).await.unwrap();
    let entry = |name: &str| FlagEntry {
        id: old.id.clone(),
        project: None,
        name: name.into(),
        color: "info".into(),
        position: old.position,
        builtin_key: None,
    };

    // A live flag took its name: merged into that one, the trashed one stays.
    let live = flags::create(&db, None, "blocked", "info").await.unwrap();
    let mut report = ImportReport::default();
    let bundle = SessionFlagsBackup {
        flags: vec![entry("Blocked")],
        ..Default::default()
    };
    backup::import(&db, &bundle, &mut report).await;
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(list_trash_items_inner(&db).await.unwrap().len(), 1);
    assert_eq!(
        flags::list(&db, None).await.unwrap().last().unwrap().id,
        live.id
    );

    // No live one: the trashed flag comes back (counted as updated), sessions and all.
    flags::delete(&db, &live.id).await.unwrap();
    add_run(&db, "r", "p1", Some(&old.id)).await;
    let mut report = ImportReport::default();
    let bundle = SessionFlagsBackup {
        flags: vec![entry("Blocked")],
        ..Default::default()
    };
    backup::import(&db, &bundle, &mut report).await;
    let c = &report.counts[backup::SECTION];
    assert_eq!(
        (c.created, c.updated, c.unchanged),
        (0, 1, 0),
        "{:?}",
        report.warnings
    );
    let back = flags::list(&db, Some("p1")).await.unwrap();
    let back = back.iter().find(|f| f.id == old.id).expect("live again");
    assert_eq!(back.run_count, 1);
}
