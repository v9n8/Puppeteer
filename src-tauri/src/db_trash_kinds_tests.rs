//! Migration `*_trash_kinds`: eight more tables get `deleted_at`, the rows a database
//! already holds stay live, and the UNIQUE name / key indexes ignore trashed rows.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::Row;
use std::path::Path;

const TABLES: [&str; 8] = [
    "notes",
    "slack_threads",
    "schedules",
    "mcp_servers",
    "servers",
    "response_styles",
    "session_flags",
    "repos",
];

fn migrations_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

/// The migration's file name, whatever number it got at commit.
fn trash_kinds_migration() -> String {
    std::fs::read_dir(migrations_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_trash_kinds.sql"))
        .expect("no *_trash_kinds.sql in src-tauri/migrations")
}

/// A database right before the migration, with one live row in each of the eight
/// tables, then migrated to the end.
async fn migrated_with_old_rows() -> super::Db {
    let cutoff = trash_kinds_migration();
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
        "INSERT INTO notes (id, title, position, created_at, updated_at) VALUES ('old', 'Note', 0, 'c', 'u')",
        "INSERT INTO slack_threads (id, created_at, updated_at, channel_id, thread_ts) VALUES ('old', 'c', 'u', 'C1', '1.0')",
        "INSERT INTO schedules (id, project_id, name, prompt, timing, created_at, updated_at) \
         VALUES ('old', 'p1', 'Nightly', 'go', '{}', 'c', 'u')",
        "INSERT INTO mcp_servers (id, name, transport, created_at) VALUES ('old', 'github', 'stdio', 'c')",
        "INSERT INTO servers (id, label, host, username, auth_method, created_at) VALUES ('old', 'box', 'h', 'u', 'agent', 'c')",
        "INSERT INTO response_styles (id, name, body, created_at, updated_at) VALUES ('old', 'Terse', 'b', 'c', 'u')",
        "INSERT INTO session_flags (id, name, color, created_at, updated_at) VALUES ('old', 'Mine', 'info', 'c', 'u')",
        "INSERT INTO repos (id, project_id, name, path, created_at) VALUES ('old', 'p1', 'api', '/w/api', 'c')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn old_rows_survive_and_get_no_stamp() {
    let db = migrated_with_old_rows().await;
    for table in TABLES {
        let row = sqlx::query(&format!("SELECT COUNT(*), COUNT(deleted_at) FROM {table} WHERE id = 'old'"))
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(row.get::<i64, _>(0), 1, "{table}: the old row is kept");
        assert_eq!(row.get::<i64, _>(1), 0, "{table}: the old row stays live");
    }
    let flags: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session_flags WHERE deleted_at IS NULL")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(flags, 6, "the five default flags and the user's one stay live");
}

#[tokio::test]
async fn each_table_has_its_deleted_at_index() {
    let db = migrated_with_old_rows().await;
    for table in TABLES {
        let index = format!("idx_{table}_deleted_at");
        let on: Option<String> = sqlx::query_scalar("SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?")
            .bind(&index)
            .fetch_optional(&db)
            .await
            .unwrap();
        assert_eq!(on.as_deref(), Some(table), "{index}");
    }
}

/// Inserts `sql` and tells whether SQLite accepted it.
async fn inserts(db: &super::Db, sql: &str) -> bool {
    match sqlx::query(sql).execute(db).await {
        Ok(_) => true,
        Err(e) => {
            assert!(e.to_string().contains("UNIQUE"), "{sql}: {e}");
            false
        }
    }
}

#[tokio::test]
async fn unique_indexes_ignore_trashed_rows() {
    let db = migrated_with_old_rows().await;
    // (a row that collides with the old one, the old row's table)
    let cases = [
        (
            "INSERT INTO response_styles (id, name, body, created_at, updated_at) VALUES ('new', 'TERSE', 'b', 'c', 'u')",
            "response_styles",
        ),
        (
            "INSERT INTO session_flags (id, name, color, created_at, updated_at) VALUES ('new', 'mine', 'info', 'c', 'u')",
            "session_flags",
        ),
        (
            "INSERT INTO slack_threads (id, created_at, updated_at, channel_id, thread_ts) VALUES ('new', 'c', 'u', 'C1', '1.0')",
            "slack_threads",
        ),
    ];
    for (insert, table) in cases {
        assert!(!inserts(&db, insert).await, "{table}: two live rows still collide");
        sqlx::query(&format!("UPDATE {table} SET deleted_at = 'd' WHERE id = 'old'"))
            .execute(&db)
            .await
            .unwrap();
        assert!(inserts(&db, insert).await, "{table}: a trashed row does not block a live one");
    }

    // The default flag `done` (migration 0025) holds builtin_key 'done'.
    let twin = "INSERT INTO session_flags (id, name, color, builtin_key, created_at, updated_at) \
                VALUES ('done2', 'Done again', 'info', 'done', 'c', 'u')";
    assert!(!inserts(&db, twin).await, "two live rows with one builtin_key collide");
    sqlx::query("UPDATE session_flags SET deleted_at = 'd' WHERE id = 'done'").execute(&db).await.unwrap();
    assert!(inserts(&db, twin).await, "a trashed default does not block its key");

    // The old conditions still hold: rows without a key never collide.
    for sql in [
        "INSERT INTO session_flags (id, name, color, created_at, updated_at) VALUES ('k1', 'No key 1', 'info', 'c', 'u')",
        "INSERT INTO session_flags (id, name, color, created_at, updated_at) VALUES ('k2', 'No key 2', 'info', 'c', 'u')",
        "INSERT INTO slack_threads (id, created_at, updated_at) VALUES ('legacy1', 'c', 'u')",
        "INSERT INTO slack_threads (id, created_at, updated_at) VALUES ('legacy2', 'c', 'u')",
    ] {
        assert!(inserts(&db, sql).await, "{sql}");
    }
}
