//! Migration 0044: the Tasks tables and their settings are gone from a database that
//! held them, and everything else stays.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0044: every migration up to 0043 applied.
async fn db_before_0044() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0044" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

#[tokio::test]
async fn tasks_tables_and_settings_are_dropped_and_the_rest_stays() {
    let db = db_before_0044().await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
        "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c')",
        "INSERT INTO todos (id, text, position, created_at) VALUES ('t1', 'x', 0, 'c')",
        "INSERT INTO todo_runs (todo_id, run_id, project_id, source, linked_at) VALUES ('t1', 'r1', 'p1', 'manual', 'c')",
        "INSERT INTO todo_notifications (todo_id, kind, fire_key, fired_at) VALUES ('t1', 'remind', 'k', 'c')",
        "INSERT INTO focus_day_plans (date, plan_json, created_at) VALUES ('2026-01-01', '{}', 'c')",
        "INSERT INTO notes (id, position, created_at, updated_at) VALUES ('n1', 0, 'c', 'c')",
        "INSERT INTO note_runs (note_id, run_id, project_id, source, linked_at) VALUES ('n1', 'r1', 'p1', 'manual', 'c')",
        "INSERT OR REPLACE INTO settings (key, value) VALUES
         ('focus.work_start', '09:00'), ('focus.calendar_ids', '[]'),
         ('feature.productivity.todos', 'true'), ('feature.productivity.focus', 'true'),
         ('feature.text_tools.selection.save_todo', 'true'), ('feature.code_hosting.gantt', 'true'),
         ('feature.productivity.notes', 'true'), ('feature.productivity.calendar', 'true'),
         ('focus_mode', 'kept'), ('theme', 'dark')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let left: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE tbl_name IN ('todos', 'todo_runs', 'todo_notifications', 'focus_day_plans')",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(left.is_empty(), "{left:?}");
    let mut keys: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM settings WHERE key LIKE 'focus%' OR key LIKE 'feature.%' OR key = 'theme'",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    keys.sort();
    assert_eq!(
        keys,
        ["feature.productivity.calendar", "feature.productivity.notes", "focus_mode", "theme"]
    );
    let notes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM note_runs").fetch_one(&db).await.unwrap();
    assert_eq!(notes, 1);
}
