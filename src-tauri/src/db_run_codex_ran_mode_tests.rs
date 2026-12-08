//! Migration 0047 (AU-51): `runs.codex_ran_mode` is added to a database that had runs
//! (they read NULL: not known) and to a fresh one.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0047: every migration up to 0046 applied.
async fn db_before_0047() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0047" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

/// (type, notnull, default) of `runs.codex_ran_mode`.
async fn column(db: &super::Db) -> Option<(String, i64, Option<String>)> {
    sqlx::query_as("SELECT type, \"notnull\", dflt_value FROM pragma_table_info('runs') WHERE name = 'codex_ran_mode'")
        .fetch_optional(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_column_is_added_to_an_existing_and_a_fresh_database() {
    let db = db_before_0047().await;
    assert_eq!(column(&db).await, None);
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'adhoc', 'c')")
        .execute(&db)
        .await
        .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert_eq!(column(&db).await, Some(("TEXT".into(), 0, None)));
    let old: Option<String> = sqlx::query_scalar("SELECT codex_ran_mode FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
    assert_eq!(old, None);
    sqlx::query("UPDATE runs SET codex_ran_mode = 'plan' WHERE id = 'r1'").execute(&db).await.unwrap();
    let new: Option<String> = sqlx::query_scalar("SELECT codex_ran_mode FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
    assert_eq!(new.as_deref(), Some("plan"));

    let fresh = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&fresh).await.unwrap();
    assert_eq!(column(&fresh).await, Some(("TEXT".into(), 0, None)));
}
