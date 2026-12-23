//! Migration 0073 (RT-57): `run_transcript_chain` holds the earlier transcript files of a
//! run; it starts empty on an existing database and loses a run's rows with the run.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// Applies to `db` every migration whose file name sorts before `cutoff`.
async fn migrate_before(db: &super::Db, cutoff: &str) {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < cutoff {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(db).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A database a user had right before 0073: every migration up to 0072 applied.
async fn db_before_0073() -> super::Db {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    migrate_before(&pool, "0073").await;
    pool
}

/// Every column of a `runs` row, quoted, so a type or value change shows.
async fn run_row(db: &super::Db, id: &str) -> String {
    let cols: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('runs') ORDER BY cid")
        .fetch_all(db)
        .await
        .unwrap();
    let expr = cols.iter().map(|c| format!("quote(\"{c}\")")).collect::<Vec<_>>().join(" || '|' || ");
    sqlx::query_scalar(&format!("SELECT {expr} FROM runs WHERE id = ?")).bind(id).fetch_one(db).await.unwrap()
}

/// (name, type, notnull, pk) of each `run_transcript_chain` column.
async fn chain_columns(db: &super::Db) -> Vec<(String, String, i64, i64)> {
    let sql = "SELECT name, type, \"notnull\", pk FROM pragma_table_info('run_transcript_chain') ORDER BY cid";
    sqlx::query_as(sql).fetch_all(db).await.unwrap()
}

async fn chain_of(db: &super::Db, run_id: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT session_id FROM run_transcript_chain WHERE run_id = ? ORDER BY seq")
        .bind(run_id)
        .fetch_all(db)
        .await
        .unwrap()
}

async fn add_link(db: &super::Db, run_id: &str, seq: i64, session_id: &str) {
    sqlx::query("INSERT INTO run_transcript_chain (run_id, seq, session_id, transcript_path, added_at) VALUES (?, ?, ?, NULL, 'c')")
        .bind(run_id)
        .bind(seq)
        .bind(session_id)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn existing_runs_are_unchanged_and_start_with_an_empty_chain() {
    let db = db_before_0073().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')")
        .execute(&db)
        .await
        .unwrap();
    for id in ["r1", "r2"] {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, title, transcript_path, transcript_synced_size, mirrored, created_at) \
             VALUES (?, 'p1', 'session', 'done', 'claude', ?, 'Shop work', '/h/.claude/projects/-w-shop/s.jsonl', 2048, 1, '2026-12-01T07:29:59+00:00')",
        )
        .bind(id)
        .bind(format!("sess-{id}"))
        .execute(&db)
        .await
        .unwrap();
    }
    let before = run_row(&db, "r1").await;

    // Up to 0073 only: a later migration (0076) drops a `runs` column, which would change
    // the whole-row comparison below for a reason that is not 0073's.
    migrate_before(&db, "0074").await;

    assert_eq!(run_row(&db, "r1").await, before);
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM run_transcript_chain").fetch_one(&db).await.unwrap();
    assert_eq!(rows, 0);
    let s = |x: &str| x.to_string();
    assert_eq!(
        chain_columns(&db).await,
        vec![
            (s("run_id"), s("TEXT"), 1, 1),
            (s("seq"), s("INTEGER"), 1, 2),
            (s("session_id"), s("TEXT"), 1, 0),
            (s("transcript_path"), s("TEXT"), 0, 0),
            (s("added_at"), s("TEXT"), 1, 0),
        ]
    );
    let index: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_run_transcript_chain_session'",
    )
    .fetch_optional(&db)
    .await
    .unwrap();
    assert!(index.is_some());

    // Deleting a run takes its chain with it, and only its chain.
    add_link(&db, "r1", 0, "a").await;
    add_link(&db, "r1", 1, "b").await;
    add_link(&db, "r2", 0, "c").await;
    sqlx::query("DELETE FROM runs WHERE id = 'r1'").execute(&db).await.unwrap();
    assert!(chain_of(&db, "r1").await.is_empty());
    assert_eq!(chain_of(&db, "r2").await, vec!["c".to_string()]);

    let fresh = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&fresh).await.unwrap();
    assert_eq!(chain_columns(&fresh).await.len(), 5);
}
