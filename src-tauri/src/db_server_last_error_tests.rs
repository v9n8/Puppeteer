//! Migration `*_server_last_error`: a server the database already holds keeps every value and
//! its project links, and has no stored failure reason until its next test.

use crate::db::test_support::db_before;
use sqlx::Row;
use std::path::Path;

/// The migration's file name, whatever number it got at commit.
fn server_last_error_migration() -> String {
    std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| n.ends_with("_server_last_error.sql"))
        .expect("no *_server_last_error.sql in src-tauri/migrations")
}

#[tokio::test]
async fn old_servers_keep_their_values_and_have_no_error() {
    let db = db_before(&server_last_error_migration()).await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
        "INSERT INTO servers (id, label, host, port, username, auth_method, private_key_path, tags, \
         status, last_checked_at, created_at) \
         VALUES ('v1', 'prod', 'example.com', 2222, 'deploy', 'key', '/k', 'prod, vn', 'offline', 't', 'c')",
        "INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES ('p1', 'v1', 'production', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let row = sqlx::query(
        "SELECT label, host, port, username, auth_method, private_key_path, tags, status, last_checked_at, \
         created_at, last_error_code, last_error_detail FROM servers WHERE id = 'v1'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let text = |i: usize| row.get::<String, _>(i);
    assert_eq!(
        (text(0), text(1), row.get::<i64, _>(2), text(3), text(4), text(5), text(6), text(7), text(8), text(9)),
        ("prod".into(), "example.com".into(), 2222, "deploy".into(), "key".into(), "/k".into(), "prod, vn".into(),
         "offline".into(), "t".into(), "c".into())
    );
    assert_eq!((row.get::<Option<String>, _>(10), row.get::<Option<String>, _>(11)), (None, None));
    let links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project_servers WHERE server_id = 'v1'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(links, 1);

    let cols: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT name, type, \"notnull\" FROM pragma_table_info('servers') \
         WHERE name IN ('last_error_code', 'last_error_detail') ORDER BY name",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        cols,
        [("last_error_code".into(), "TEXT".into(), 0), ("last_error_detail".into(), "TEXT".into(), 0)]
    );
}
