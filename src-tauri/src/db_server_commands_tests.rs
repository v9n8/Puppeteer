//! Migration `*_server_commands`: a database with servers, links and Projects gets an empty
//! `vps_run` log table with the columns sidecar-mcp writes and both indexes; old rows stay.

use crate::db::test_support::db_before;
use sqlx::Row;
use std::path::Path;

/// The migration's file name, whatever number it got at commit.
fn server_commands_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_server_commands.sql"))
        .expect("no *_server_commands.sql in src-tauri/migrations")
}

#[tokio::test]
async fn old_db_gets_an_empty_log_table() {
    let db = db_before(&server_commands_migration()).await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO servers (id, label, host, port, username, auth_method, created_at) \
         VALUES ('v1', 'prod', 'example.com', 22, 'root', 'agent', 'c')",
        "INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES ('p1', 'v1', 'production', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let kept: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM servers) + (SELECT COUNT(*) FROM project_servers) + (SELECT COUNT(*) FROM projects)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(kept, 3, "the old rows survive");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM server_commands").fetch_one(&db).await.unwrap();
    assert_eq!(rows, 0);

    let columns: Vec<(String, String, i64, Option<String>)> =
        sqlx::query("SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('server_commands') ORDER BY cid")
            .fetch_all(&db)
            .await
            .unwrap()
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect();
    let expected: [(&str, &str, i64, Option<&str>); 11] = [
        ("id", "TEXT", 0, None),
        ("server_id", "TEXT", 1, None),
        ("project_id", "TEXT", 0, None),
        ("run_id", "TEXT", 0, None),
        ("source", "TEXT", 1, Some("'vps_run'")),
        ("command", "TEXT", 1, None),
        ("exit_code", "INTEGER", 0, None),
        ("ok", "INTEGER", 1, None),
        ("duration_ms", "INTEGER", 1, None),
        ("output_tail", "TEXT", 0, None),
        ("created_at", "TEXT", 1, None),
    ];
    let expected: Vec<(String, String, i64, Option<String>)> = expected
        .iter()
        .map(|(n, t, nn, d)| (n.to_string(), t.to_string(), *nn, d.map(str::to_string)))
        .collect();
    assert_eq!(columns, expected);

    let mut indexes: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'server_commands' AND sql IS NOT NULL",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    indexes.sort();
    assert_eq!(indexes, ["idx_server_commands_created", "idx_server_commands_server_created"]);
    let fks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pragma_foreign_key_list('server_commands')")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(fks, 0, "no foreign key: the purge deletes the rows itself");

    // `source` defaults to vps_run; `command` is required.
    sqlx::query("INSERT INTO server_commands (id, server_id, command, ok, duration_ms, created_at) VALUES ('a', 'v1', 'ls', 1, 1, 'c')")
        .execute(&db)
        .await
        .unwrap();
    let source: String = sqlx::query_scalar("SELECT source FROM server_commands WHERE id = 'a'").fetch_one(&db).await.unwrap();
    assert_eq!(source, "vps_run");
    assert!(sqlx::query("INSERT INTO server_commands (id, server_id, command, ok, duration_ms, created_at) VALUES ('b', 'v1', NULL, 1, 1, 'c')")
        .execute(&db)
        .await
        .is_err());
}
