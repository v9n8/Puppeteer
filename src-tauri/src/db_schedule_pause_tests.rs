//! Migration `*_schedule_pause`: the schedules a database already holds keep
//! their values and start with no failures counted and no pause reason.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::Row;
use std::path::Path;

fn migrations_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

/// The migration's file name, whatever number it got at commit (a renumber at
/// merge is then only a file rename).
fn pause_migration() -> String {
    std::fs::read_dir(migrations_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_schedule_pause.sql"))
        .expect("no *_schedule_pause.sql in src-tauri/migrations")
}

/// A database right before the migration, with a schedule in it, then migrated to the end.
async fn migrated_with_old_rows() -> super::Db {
    let cutoff = pause_migration();
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = migrations_dir();
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name < cutoff {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO schedules (id, project_id, name, prompt, timing, enabled, next_run_at, last_status, last_message, created_at, updated_at) \
         VALUES ('s1', 'p1', 'Nightly', 'Run the tests', '{\"kind\":\"daily\",\"time\":\"08:30\"}', 1, 'n', 'error', 'boom', 'c', 'u')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn an_old_schedule_keeps_its_values_and_starts_unpaused() {
    let db = migrated_with_old_rows().await;
    let row = sqlx::query(
        "SELECT name, enabled, next_run_at, last_status, last_message, consecutive_failures, paused_reason FROM schedules WHERE id = 's1'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>("name"), "Nightly");
    assert_eq!(row.get::<i64, _>("enabled"), 1);
    assert_eq!(row.get::<Option<String>, _>("next_run_at").as_deref(), Some("n"));
    assert_eq!(row.get::<Option<String>, _>("last_status").as_deref(), Some("error"));
    assert_eq!(row.get::<Option<String>, _>("last_message").as_deref(), Some("boom"));
    assert_eq!(row.get::<i64, _>("consecutive_failures"), 0);
    assert_eq!(row.get::<Option<String>, _>("paused_reason"), None);
}
