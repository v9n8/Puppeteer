//! Migration 0077: the one-open-side-chat unique index of 0064 becomes a plain
//! index, so a main session can keep several open side chats (panel tabs), and
//! the side chats a database already holds stay as they were.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// A database a user had right before 0077: every migration up to 0076 applied.
async fn db_before_0077() -> super::Db {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0077" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    pool
}

async fn exec(db: &super::Db, sql: &str) -> Result<(), sqlx::Error> {
    sqlx::query(sql).execute(db).await.map(|_| ())
}

const SECOND_OPEN: &str = "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id, side_from) \
     VALUES ('s2', 'p1', 'session', 'done', 'claude', 'c3', 'm', 30)";

type SideRow = (String, Option<String>, Option<i64>, Option<String>);

async fn side_rows(db: &super::Db) -> Vec<SideRow> {
    sqlx::query_as("SELECT id, side_of_run_id, side_from, archived_at FROM runs WHERE side_of_run_id IS NOT NULL ORDER BY id")
        .fetch_all(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_main_session_can_keep_several_open_side_chats_and_old_rows_stay() {
    let db = db_before_0077().await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('m', 'p1', 'session', 'done', 'claude', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id, side_from) \
         VALUES ('s1', 'p1', 'session', 'done', 'claude', 'c1', 'm', 10)",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id, side_from, archived_at) \
         VALUES ('s0', 'p1', 'session', 'done', 'claude', 'c0', 'm', 5, 'a')",
    ] {
        exec(&db, sql).await.unwrap();
    }
    // The old schema: one open side chat per main session.
    assert!(exec(&db, SECOND_OPEN).await.unwrap_err().to_string().contains("UNIQUE"));
    let before = side_rows(&db).await;

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert_eq!(side_rows(&db).await, before);
    let indexes: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_runs_open_side_chat%'")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(indexes, vec!["idx_runs_open_side_chats".to_string()]);
    let unique: i64 = sqlx::query_scalar("SELECT \"unique\" FROM pragma_index_list('runs') WHERE name = 'idx_runs_open_side_chats'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(unique, 0);

    exec(&db, SECOND_OPEN).await.unwrap();
    let open: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runs WHERE side_of_run_id = 'm' AND archived_at IS NULL AND deleted_at IS NULL",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(open, 2);
}
