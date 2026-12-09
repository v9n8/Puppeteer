//! Migration 0052 (TR-06): `runs.limit_resume_at` and `runs.limit_resume_mode` are added to a
//! database that had runs (they read NULL: not armed) and to a fresh one, with the partial index.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0052: every migration up to 0051 applied.
async fn db_before_0052() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0052" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

/// (type, notnull, default) of `runs.limit_resume_at`; the same for `limit_resume_mode`.
async fn column(db: &super::Db) -> Option<(String, i64, Option<String>)> {
    let mut found: Vec<Option<(String, i64, Option<String>)>> = Vec::new();
    for name in ["limit_resume_at", "limit_resume_mode"] {
        let sql = "SELECT type, \"notnull\", dflt_value FROM pragma_table_info('runs') WHERE name = ?";
        found.push(sqlx::query_as(sql).bind(name).fetch_optional(db).await.unwrap());
    }
    assert_eq!(found[0], found[1]);
    found.remove(0)
}

async fn has_index(db: &super::Db) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_runs_limit_resume_at'")
        .fetch_one(db)
        .await
        .unwrap()
        == 1
}

#[tokio::test]
async fn the_column_is_added_to_an_existing_and_a_fresh_database() {
    let db = db_before_0052().await;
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
    assert!(has_index(&db).await);
    let old: Option<String> = sqlx::query_scalar("SELECT limit_resume_at FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
    assert_eq!(old, None);

    let fresh = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&fresh).await.unwrap();
    assert_eq!(column(&fresh).await, Some(("TEXT".into(), 0, None)));
    assert!(has_index(&fresh).await);
}

/// A copy of a real database (`PUPPETEER_DB_COPY`, made with `sqlite3 -readonly … .backup`)
/// takes every migration. Never point it at the live database.
#[tokio::test]
#[ignore]
async fn real_db_copy_migrates() {
    let path = std::env::var("PUPPETEER_DB_COPY").expect("PUPPETEER_DB_COPY");
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite://{path}"))
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    assert_eq!(column(&db).await, Some(("TEXT".into(), 0, None)));
    assert!(has_index(&db).await);
    let max: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations").fetch_one(&db).await.unwrap();
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(&db).await.unwrap();
    println!("migrated copy: MAX(version) = {max}, runs = {runs}");
}
