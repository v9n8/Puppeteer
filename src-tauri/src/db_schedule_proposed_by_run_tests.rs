//! Migration `*_schedule_proposed_by_run`: a proposal the database already holds
//! keeps its values and its run history and has no source Session (the column is
//! added, the table is not rebuilt: a rebuild would cascade-delete `schedule_firings`).

use crate::db::test_support::db_before;
use sqlx::Row;
use std::path::Path;

/// The migration's file name, whatever number it got at commit.
fn proposed_by_run_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_schedule_proposed_by_run.sql"))
        .expect("no *_schedule_proposed_by_run.sql in src-tauri/migrations")
}

#[tokio::test]
async fn an_old_proposal_keeps_its_values_and_history_and_has_no_source() {
    let db = db_before(&proposed_by_run_migration()).await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO schedules (id, project_id, name, prompt, timing, proposed, created_at, updated_at) \
         VALUES ('s1', 'p1', 'PR report', 'List the PRs', '{\"kind\":\"daily\",\"times\":[\"09:00\"]}', 1, 'c', 'u')",
        "INSERT INTO schedule_firings (schedule_id, slot_at, fired_at, trigger, status, run_id, created_at) \
         VALUES ('s1', '2026-11-08T01:30:00Z', '2026-11-08T01:30:05Z', 'on_time', 'started', 'r1', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let row = sqlx::query("SELECT name, proposed, enabled, proposed_by_run_id FROM schedules WHERE id = 's1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("name"), "PR report");
    assert_eq!((row.get::<i64, _>("proposed"), row.get::<i64, _>("enabled")), (1, 0));
    assert_eq!(row.get::<Option<String>, _>("proposed_by_run_id"), None);
    let firings: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM schedule_firings WHERE schedule_id = 's1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(firings, 1, "the run history survives the migration");
}
