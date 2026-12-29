//! `reconcile_interrupted_runs`: only a run the banner can list gets the
//! "interrupted" mark, and a mark nobody can dismiss any more is cleared.

use sqlx::sqlite::SqlitePoolOptions;

async fn migrated(rows: &str) -> super::Db {
    let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in ["INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')", rows] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

async fn marks(db: &super::Db) -> Vec<(String, String, Option<String>, i64)> {
    sqlx::query_as("SELECT id, status, end_reason, interrupted_pending FROM runs ORDER BY id")
        .fetch_all(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_cut_off_side_chat_gets_no_mark() {
    let db = migrated(
        "INSERT INTO runs (id, project_id, type, status, created_at, side_of_run_id) VALUES \
         ('m', 'p1', 'session', 'running', 'c', NULL), ('side', 'p1', 'session', 'running', 'c', 'm')",
    )
    .await;
    super::reconcile_interrupted_runs(&db).await.unwrap();
    let closed = Some("app_closed".to_string());
    assert_eq!(
        marks(&db).await,
        [("m".into(), "cancelled".into(), closed.clone(), 1), ("side".into(), "cancelled".into(), closed, 0)]
    );
}

#[tokio::test]
async fn a_stale_mark_in_the_trash_or_on_a_side_chat_is_cleared() {
    let db = migrated(
        "INSERT INTO runs (id, project_id, type, status, created_at, end_reason, interrupted_pending, deleted_at, side_of_run_id) VALUES \
         ('keep', 'p1', 'session', 'cancelled', 'c', 'app_closed', 1, NULL, NULL), \
         ('sc', 'p1', 'session', 'cancelled', 'c', 'app_closed', 1, NULL, 'keep'), \
         ('t', 'p1', 'session', 'cancelled', 'c', 'app_closed', 1, 'x', NULL)",
    )
    .await;
    super::reconcile_interrupted_runs(&db).await.unwrap();
    let pending: Vec<(String, i64)> = marks(&db).await.into_iter().map(|r| (r.0, r.3)).collect();
    assert_eq!(pending, [("keep".into(), 1), ("sc".into(), 0), ("t".into(), 0)], "a live main run keeps its mark");
}
