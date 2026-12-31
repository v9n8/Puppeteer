//! Migration `*_schedule_firings`: a database with schedules gets the empty run history
//! table and its indexes, and its schedules stay as they were.

use crate::db::test_support::db_before;
use sqlx::Row;
use std::path::Path;

/// The migration's file name, whatever number it got at commit (a renumber at
/// merge is then only a file rename).
fn firings_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_schedule_firings.sql"))
        .expect("no *_schedule_firings.sql in src-tauri/migrations")
}

#[tokio::test]
async fn an_old_database_gets_an_empty_history_and_keeps_its_schedules() {
    let pool = db_before(&firings_migration()).await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO schedules (id, project_id, name, prompt, engine, timing, enabled, next_run_at, last_run_id, last_status, last_message, created_at, updated_at) \
         VALUES ('s1', 'p1', 'Nightly', 'Run the tests', 'codex', '{\"kind\":\"daily\",\"time\":\"08:30\"}', 1, 'n', 'r1', 'started', NULL, 'c', 'u')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE tbl_name = 'schedule_firings' ORDER BY name")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(names, ["idx_schedule_firings_schedule_slot", "idx_schedule_firings_slot", "schedule_firings"]);
    let firings: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM schedule_firings").fetch_one(&pool).await.unwrap();
    assert_eq!(firings, 0, "no history is made up from the last_* columns");
    let row = sqlx::query("SELECT name, engine, enabled, next_run_at, last_run_id, last_status FROM schedules WHERE id = 's1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("name"), "Nightly");
    assert_eq!(row.get::<Option<String>, _>("engine").as_deref(), Some("codex"));
    assert_eq!(row.get::<i64, _>("enabled"), 1);
    assert_eq!(row.get::<Option<String>, _>("next_run_at").as_deref(), Some("n"));
    assert_eq!(row.get::<Option<String>, _>("last_run_id").as_deref(), Some("r1"));
    assert_eq!(row.get::<Option<String>, _>("last_status").as_deref(), Some("started"));
}
