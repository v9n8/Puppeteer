//! Migration 0078: `runs.compare_group_id`, `runs.compare_error` and their index are gone
//! from a database that held them, and every former member stays an ordinary session.

use crate::db::test_support::db_before;

async fn run_columns(db: &super::Db) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info('runs')").fetch_all(db).await.unwrap()
}

fn has_compare_column(columns: &[String]) -> bool {
    columns.iter().any(|c| c == "compare_group_id" || c == "compare_error")
}

#[tokio::test]
async fn compare_columns_and_index_go_and_member_runs_stay() {
    let db = db_before("0078").await;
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
    let db = db_before("0078").await;
    let columns = run_columns(&db).await;
    assert!(columns.iter().any(|c| c == "compare_group_id") && columns.iter().any(|c| c == "compare_error"));

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert!(!has_compare_column(&run_columns(&db).await));
}
