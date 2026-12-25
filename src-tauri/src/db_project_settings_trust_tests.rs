//! Migration `*_project_settings_trust`: a database with projects and runs gains
//! the empty trust table; a row follows its project out (cascade).

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

fn migrations_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

/// The migration's file name, whatever number it got at commit.
fn trust_migration() -> String {
    std::fs::read_dir(migrations_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_project_settings_trust.sql"))
        .expect("no *_project_settings_trust.sql in src-tauri/migrations")
}

/// A database right before the migration, with a project and a run, then migrated to the end.
async fn migrated_with_old_rows() -> super::Db {
    let cutoff = trust_migration();
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = migrations_dir();
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name < cutoff {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('r1', 'p1', 'session', 'done', 'claude', 'c1')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

async fn count(db: &super::Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn old_rows_stay_and_the_table_starts_empty() {
    let db = migrated_with_old_rows().await;
    assert_eq!(count(&db, "SELECT COUNT(*) FROM runs WHERE id = 'r1' AND project_id = 'p1'").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_settings_trust").await, 0);
}

#[tokio::test]
async fn a_row_goes_with_its_project() {
    let db = migrated_with_old_rows().await;
    sqlx::query("INSERT INTO project_settings_trust (project_id, content_hash, approved_at) VALUES ('p1', 'h', 'a')")
        .execute(&db)
        .await
        .unwrap();
    let orphan = sqlx::query("INSERT INTO project_settings_trust (project_id, content_hash, approved_at) VALUES ('nope', 'h', 'a')")
        .execute(&db)
        .await;
    assert!(orphan.is_err(), "a row needs its project");
    sqlx::query("DELETE FROM runs").execute(&db).await.unwrap();
    sqlx::query("DELETE FROM projects WHERE id = 'p1'").execute(&db).await.unwrap();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_settings_trust").await, 0);
}
