//! Migration `*_schedule_pins`: schedules gain `account_id`, `model`, `effort` (NULL = follow the
//! Project), and a saved schedule without an engine gets the one it fired with.

use crate::db::test_support::db_before;
use std::path::Path;

/// The migration's file name, whatever number it got at commit.
fn pins_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_schedule_pins.sql"))
        .expect("no *_schedule_pins.sql in src-tauri/migrations")
}

async fn exec(db: &super::Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn schedule(db: &super::Db, id: &str, project: &str, engine: Option<&str>, proposed: bool, deleted: bool) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, timing, proposed, deleted_at, created_at, updated_at) \
         VALUES (?, ?, 'n', 'p', ?, '{}', ?, ?, 'c', 'c')",
    )
    .bind(id)
    .bind(project)
    .bind(engine)
    .bind(proposed)
    .bind(deleted.then_some("d"))
    .execute(db)
    .await
    .unwrap();
}

/// (engine, account_id, model, effort) of a schedule.
async fn pins(db: &super::Db, id: &str) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    sqlx::query_as("SELECT engine, account_id, model, effort FROM schedules WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn migrate(db: &super::Db) {
    sqlx::migrate!("./migrations").run(db).await.unwrap();
}

/// Projects: `px` overrides `codex`, `pb` a blank override, `pn` none.
async fn projects(db: &super::Db) {
    exec(
        db,
        "INSERT INTO projects (id, name, path, created_at, default_engine_override) VALUES \
         ('px', 'x', '/x', 'c', 'codex'), ('pb', 'b', '/b', 'c', ' '), ('pn', 'n', '/n', 'c', NULL)",
    )
    .await;
}

#[tokio::test]
async fn saved_schedules_get_the_engine_they_fired_with_and_proposals_keep_null() {
    let db = db_before(&pins_migration()).await;
    projects(&db).await;
    exec(&db, "INSERT OR REPLACE INTO settings (key, value) VALUES ('default_engine', ' codex ')").await;
    schedule(&db, "a", "px", None, false, false).await;
    schedule(&db, "b", "pn", None, false, false).await;
    schedule(&db, "b2", "pb", Some(" "), false, false).await;
    schedule(&db, "d", "pn", None, true, false).await;
    schedule(&db, "e", "px", Some("claude"), false, false).await;
    schedule(&db, "t", "pn", None, false, true).await;
    migrate(&db).await;

    let none = (None, None, None);
    for (id, engine) in [("a", Some("codex")), ("b", Some("codex")), ("b2", Some("codex")), ("d", None), ("e", Some("claude")), ("t", Some("codex"))] {
        let (got, account, model, effort) = pins(&db, id).await;
        assert_eq!(got.as_deref(), engine, "{id}");
        assert_eq!((account, model, effort), none, "{id}");
    }
}

#[tokio::test]
async fn nothing_set_or_an_unknown_setting_means_claude() {
    for setting in [None, Some("gpt")] {
        let db = db_before(&pins_migration()).await;
        projects(&db).await;
        exec(&db, "DELETE FROM settings WHERE key = 'default_engine'").await;
        if let Some(value) = setting {
            sqlx::query("INSERT INTO settings (key, value) VALUES ('default_engine', ?)").bind(value).execute(&db).await.unwrap();
        }
        schedule(&db, "c", "pn", None, false, false).await;
        schedule(&db, "a", "px", None, false, false).await;
        migrate(&db).await;
        assert_eq!(pins(&db, "c").await.0.as_deref(), Some("claude"), "{setting:?}");
        assert_eq!(pins(&db, "a").await.0.as_deref(), Some("codex"), "{setting:?}: the Project's override wins");
    }
}

#[tokio::test]
async fn a_fresh_database_has_the_three_columns() {
    let db = crate::db::test_support::memory_db().await;
    let cols: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('schedules') WHERE name IN ('account_id', 'model', 'effort') ORDER BY name")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(cols, ["account_id", "effort", "model"]);
}
