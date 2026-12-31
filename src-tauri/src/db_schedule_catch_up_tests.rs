//! Migration `*_schedule_catch_up`: the schedules a database already holds get
//! the default policy and keep their values and their run history (the column
//! is added, the table is not rebuilt: a rebuild would cascade-delete
//! `schedule_firings`).

use crate::db::test_support::db_before;
use sqlx::Row;
use std::path::Path;

/// The migration's file name, whatever number it got at commit.
fn catch_up_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_schedule_catch_up.sql"))
        .expect("no *_schedule_catch_up.sql in src-tauri/migrations")
}

#[tokio::test]
async fn an_old_schedule_gets_within_2h_and_keeps_its_values_and_history() {
    let db = db_before(&catch_up_migration()).await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO schedules (id, project_id, name, prompt, timing, enabled, next_run_at, last_status, created_at, updated_at) \
         VALUES ('s1', 'p1', 'Nightly', 'Run the tests', '{\"kind\":\"daily\",\"times\":[\"08:30\"]}', 1, 'n', 'started', 'c', 'u')",
        "INSERT INTO schedule_firings (schedule_id, slot_at, fired_at, trigger, status, run_id, created_at) \
         VALUES ('s1', '2026-11-08T01:30:00Z', '2026-11-08T01:30:05Z', 'on_time', 'started', 'r1', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let row = sqlx::query("SELECT name, enabled, next_run_at, last_status, catch_up FROM schedules WHERE id = 's1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("name"), "Nightly");
    assert_eq!(row.get::<i64, _>("enabled"), 1);
    assert_eq!(row.get::<Option<String>, _>("next_run_at").as_deref(), Some("n"));
    assert_eq!(row.get::<Option<String>, _>("last_status").as_deref(), Some("started"));
    assert_eq!(row.get::<String, _>("catch_up"), "within_2h");
    let firings: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM schedule_firings WHERE schedule_id = 's1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(firings, 1, "the run history survives the migration");
}
