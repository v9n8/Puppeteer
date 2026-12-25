//! Migration 0045: the project board link columns are gone from a database that held
//! them, and the project row stays.

use crate::db::test_support::db_before;

#[tokio::test]
async fn board_columns_are_dropped_and_the_project_stays() {
    let db = db_before("0045").await;
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at, position, color, \
         github_project_board_url, github_project_field_mappings) \
         VALUES ('p1', 'shop', '/w/shop', 'c', 3, 'info', 'https://github.com/orgs/o/projects/1', '{}')",
    )
    .execute(&db)
    .await
    .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('projects')")
        .fetch_all(&db)
        .await
        .unwrap();
    assert!(!columns.iter().any(|c| c.starts_with("github_project_")), "{columns:?}");
    let row: (String, i64, Option<String>) =
        sqlx::query_as("SELECT name, position, color FROM projects WHERE id = 'p1'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(row, ("shop".into(), 3, Some("info".into())));
}
