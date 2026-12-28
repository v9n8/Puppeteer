//! Migration `*_runs_project_index`: a project's History list finds its runs
//! through `idx_runs_project`, the unread list has a partial `unread_at` index,
//! and the runs a database already holds stay as they were.

use crate::db::test_support::db_before;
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
    let pool = db_before(&cutoff).await;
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
    // SQLite picks `idx_runs_unread` only once `sqlite_stat1` exists:
    // see `optimize_gives_the_unread_list_its_index`.

    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM runs ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(ids, ["deleted", "plain", "unread"]);
}

/// Rows `sqlite_stat1` holds for `runs`; 0 when no ANALYZE ever ran (no table yet).
async fn runs_stats(db: &super::Db) -> i64 {
    let has_table: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name = 'sqlite_stat1'")
        .fetch_one(db)
        .await
        .unwrap();
    if has_table == 0 {
        return 0;
    }
    sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_stat1 WHERE tbl = 'runs'").fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn optimize_gives_the_unread_list_its_index() {
    let db = migrated_with_old_rows().await;
    // `PRAGMA optimize` flag 0x10000 (every table) exists since SQLite 3.46.
    let version: String = sqlx::query_scalar("SELECT sqlite_version()").fetch_one(&db).await.unwrap();
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap());
    assert!((parts.next().unwrap(), parts.next().unwrap()) >= (3, 46), "SQLite {version}");
    // Enough read runs that the partial index is the clear choice once SQLite has statistics.
    for i in 0..20 {
        sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES (?, 'p1', 'session', 'done', 'claude', 'c')")
            .bind(format!("read{i}"))
            .execute(&db)
            .await
            .unwrap();
    }

    crate::db::optimize(&db).await;

    assert!(runs_stats(&db).await > 0);
    // Sliced from the source so the test follows `list_unread` if its SQL changes; the Rust
    // string's `\`-newline continuations are joined back into one line.
    let src = include_str!("runs/unread.rs").replace("\r\n", "\n");
    let start = src.find("SELECT r.id AS run_id").expect("unread SQL in runs/unread.rs");
    let len = src[start..].find('"').unwrap();
    let body: Vec<&str> = src[start..start + len].split("\\\n").map(str::trim_start).collect();
    let sql = format!("EXPLAIN QUERY PLAN {}", body.join(" "));
    let details: Vec<String> =
        sqlx::query(&sql).fetch_all(&db).await.unwrap().iter().map(|r| r.get::<String, _>("detail")).collect();
    assert!(details.iter().any(|d| d.contains("idx_runs_unread")), "{details:?}");
}

/// The first start sees an empty `runs`; only a later start's optimize can analyze it, so the
/// statistics come from the optimize every start runs after its migrations.
#[tokio::test]
async fn every_startup_refreshes_the_statistics() {
    let dir = std::env::temp_dir().join(format!("puppeteer-optimize-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("data.db");
    let db = crate::db::init_db(&path).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('r1', 'p1', 'session', 'done', 'c')",
        "INSERT INTO runs (id, project_id, type, status, created_at, unread_at) VALUES ('r2', 'p1', 'session', 'done', 'c', 'u')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    assert_eq!(runs_stats(&db).await, 0);
    db.close().await;

    let db = crate::db::init_db(&path).await.unwrap();
    assert!(runs_stats(&db).await > 0);
    db.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}
