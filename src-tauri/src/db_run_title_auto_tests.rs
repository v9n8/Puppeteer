//! Migration 0034: `runs.title_auto` exists on a database that already holds runs, and only
//! "Imported session" runs start out as app-named.

use crate::db::test_support::db_before;

#[tokio::test]
async fn only_imported_session_runs_start_out_app_named() {
    let db = db_before("0034").await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, created_at, title) VALUES
         ('imported', 'p1', 'session', 'c', 'Imported session'),
         ('prompt', 'p1', 'session', 'c', 'Fix the login bug'),
         ('untitled', 'p1', 'session', 'c', NULL),
         ('review', 'p1', 'review_pr', 'c', 'PR #1')",
    )
    .execute(&db)
    .await
    .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let rows: Vec<(String, Option<String>, i64)> =
        sqlx::query_as("SELECT id, title, title_auto FROM runs ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(
        rows,
        vec![
            ("imported".into(), Some("Imported session".into()), 1),
            ("prompt".into(), Some("Fix the login bug".into()), 0),
            ("review".into(), Some("PR #1".into()), 0),
            ("untitled".into(), None, 0),
        ]
    );

    let (ty, notnull, default): (String, i64, Option<String>) = sqlx::query_as(
        "SELECT type, \"notnull\", dflt_value FROM pragma_table_info('runs') WHERE name = 'title_auto'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((ty.as_str(), notnull, default.as_deref()), ("INTEGER", 1, Some("0")));

    // A run inserted without the column is not app-named.
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES ('new', 'p1', 'session', 'c')")
        .execute(&db)
        .await
        .unwrap();
    let flag: i64 = sqlx::query_scalar("SELECT title_auto FROM runs WHERE id = 'new'").fetch_one(&db).await.unwrap();
    assert_eq!(flag, 0);
}
