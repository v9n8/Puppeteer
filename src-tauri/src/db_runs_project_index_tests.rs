//! Migration `*_runs_project_index`: a project's History list finds its runs
//! through `idx_runs_project`, the unread list has a partial `unread_at` index,
//! and the runs a database already holds stay as they were.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::Row;
use std::path::Path;

fn migrations_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

/// The migration's file name, whatever number it got at commit (a renumber at
/// merge is then only a file rename).
fn index_migration() -> String {
    std::fs::read_dir(migrations_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_runs_project_index.sql"))
        .expect("no *_runs_project_index.sql in src-tauri/migrations")
}

/// A database right before the migration, with runs in it, then migrated to the end.
async fn migrated_with_old_rows() -> super::Db {
    let cutoff = index_migration();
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
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('plain', 'p1', 'session', 'done', 'claude', 'c1')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, unread_at) \
         VALUES ('unread', 'p1', 'session', 'done', 'claude', 'c2', 'u')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, deleted_at) \
         VALUES ('deleted', 'p1', 'session', 'done', 'claude', 'c3', 'd')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn history_searches_runs_by_project() {
    let db = migrated_with_old_rows().await;
    // Sliced from the source so the test follows `list_runs_inner` if its SQL changes.
    let src = include_str!("commands/github.rs");
    let start = src.find("FROM runs WHERE project_id = ?").expect("History SQL in commands/github.rs");
    let len = src[start..].find('"').unwrap();
    let sql = format!("EXPLAIN QUERY PLAN SELECT id {}", &src[start..start + len]);

    let details: Vec<String> = sqlx::query(&sql)
        .bind("p1")
        .fetch_all(&db)
        .await
        .unwrap()
        .iter()
        .map(|r| r.get::<String, _>("detail"))
        .collect();
    assert!(
        details.iter().any(|d| d.contains("USING INDEX idx_runs_project (project_id=? AND deleted_at=?)")),
        "{details:?}"
    );
}

#[tokio::test]
async fn both_indexes_exist_and_old_rows_stay() {
    let db = migrated_with_old_rows().await;
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name IN ('idx_runs_project', 'idx_runs_unread') ORDER BY name",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(names, ["idx_runs_project", "idx_runs_unread"]);
    // The unread plan is not asserted: SQLite picks `idx_runs_unread` only once
    // `sqlite_stat1` exists, and the app never runs ANALYZE.

    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM runs ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(ids, ["deleted", "plain", "unread"]);
}
