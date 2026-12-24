//! Migration 0078: `runs.compare_group_id`, `runs.compare_error` and their index are gone
//! from a database that held them, and every former member stays an ordinary session.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0078: every migration up to 0077 applied.
async fn db_before_0078() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0078" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

async fn run_columns(db: &super::Db) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info('runs')").fetch_all(db).await.unwrap()
}

fn has_compare_column(columns: &[String]) -> bool {
    columns.iter().any(|c| c == "compare_group_id" || c == "compare_error")
}

#[tokio::test]
async fn compare_columns_and_index_go_and_member_runs_stay() {
    let db = db_before_0078().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, model, worktree_path, archived_at, \
                           compare_group_id, compare_error, created_at) VALUES \
         ('plain', 'p1', 'session', 'done', 'claude', NULL, NULL, NULL, NULL, NULL, '2026-01-01'), \
         ('m1', 'p1', 'session', 'done', 'claude', 'opus', '/wt/m1', NULL, 'g1', NULL, '2026-01-02'), \
         ('m2', 'p1', 'session', 'fetched', 'codex', 'gpt-5', NULL, '2026-01-04', 'g1', 'setup failed', '2026-01-03')",
    )
    .execute(&db)
    .await
    .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let columns = run_columns(&db).await;
    assert!(!has_compare_column(&columns), "{columns:?}");
    let index: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_runs_compare_group'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(index, 0);
    // The session list's real query returns former members as ordinary sessions, with
    // their worktree, model and archive state kept (the list hides archived rows itself).
    let mut runs = crate::commands::github::list_runs_inner(&db, "p1").await.unwrap();
    runs.sort_by(|a, b| a.id.cmp(&b.id));
    let ids: Vec<&str> = runs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["m1", "m2", "plain"]);
    assert_eq!(runs[0].worktree_path.as_deref(), Some("/wt/m1"));
    assert_eq!(runs[0].model.as_deref(), Some("opus"));
    assert_eq!(runs[1].archived_at.as_deref(), Some("2026-01-04"));
    assert_eq!(runs[1].engine, "codex");
}

#[tokio::test]
async fn a_database_without_compare_members_upgrades_too() {
    let db = db_before_0078().await;
    let columns = run_columns(&db).await;
    assert!(columns.iter().any(|c| c == "compare_group_id") && columns.iter().any(|c| c == "compare_error"));

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert!(!has_compare_column(&run_columns(&db).await));
}
