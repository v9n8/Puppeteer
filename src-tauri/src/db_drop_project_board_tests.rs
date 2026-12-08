//! Migration 0045: the project board link columns are gone from a database that held
//! them, and the project row stays.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0045: every migration up to 0044 applied.
async fn db_before_0045() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0045" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

#[tokio::test]
async fn board_columns_are_dropped_and_the_project_stays() {
    let db = db_before_0045().await;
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
