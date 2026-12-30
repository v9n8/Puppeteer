//! Migration 0084: the Inbox API's settings rows (switch, plain-text token, feature
//! prop) are deleted, and every other setting stays as it was.

use crate::db::test_support::db_before;

/// The Inbox API rows and their neighbours, as `(key, value)` by key.
async fn rows(db: &super::Db) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT key, value FROM settings WHERE key LIKE 'inbox_api%' OR key LIKE 'feature.integrations.%' \
         OR key IN ('mcp_builtin_puppeteer_enabled', 'theme') ORDER BY key",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn inbox_api_settings_are_deleted_and_other_settings_stay() {
    let db = db_before("0084").await;
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value) VALUES
         ('inbox_api_token', 'plain-token'), ('inbox_api_enabled', 'true'),
         ('feature.integrations.inbox_api', 'true'), ('mcp_builtin_puppeteer_enabled', 'false'),
         ('feature.integrations.google', 'true'), ('theme', 'dark')",
    )
    .execute(&db)
    .await
    .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    let kept = [
        ("feature.integrations.google", "true"),
        ("mcp_builtin_puppeteer_enabled", "false"),
        ("theme", "dark"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()));
    assert_eq!(rows(&db).await, kept);
}

#[tokio::test]
async fn a_database_that_never_had_the_api_is_left_as_it_was() {
    let db = db_before("0084").await;
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value) VALUES
         ('feature.integrations.google', 'false'), ('theme', 'light')",
    )
    .execute(&db)
    .await
    .unwrap();
    let before = rows(&db).await;

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert_eq!(rows(&db).await, before);
}
