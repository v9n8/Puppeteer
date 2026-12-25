//! Migration 0044: the Tasks tables and their settings are gone from a database that
//! held them, and everything else stays.

use crate::db::test_support::db_before;

#[tokio::test]
async fn tasks_tables_and_settings_are_dropped_and_the_rest_stays() {
    let db = db_before("0044").await;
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
