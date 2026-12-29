//! `delete_account`: the database row goes first, the Keychain token after, so a failed delete never
//! leaves an account in the list without its token. Once the row is gone the token goes too; a token
//! the Keychain refuses to drop is logged. `forget_accounts` follows the same order for every account.

use super::*;
use std::cell::Cell;

async fn db_with(accounts: &[(&str, i64, &str)]) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for (id, is_default, created_at) in accounts {
        sqlx::query("INSERT INTO google_accounts (id, label, is_default, created_at) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(id)
            .bind(is_default)
            .bind(created_at)
            .execute(&db)
            .await
            .unwrap();
    }
    db
}

async fn defaults(db: &Db) -> Vec<(String, i64)> {
    sqlx::query_as("SELECT id, is_default FROM google_accounts ORDER BY id").fetch_all(db).await.unwrap()
}

#[tokio::test]
async fn a_failed_db_delete_leaves_the_token() {
    let db = db_with(&[("a", 1, "2026-01-02"), ("b", 0, "2026-01-01")]).await;
    sqlx::query("CREATE TRIGGER no_delete BEFORE DELETE ON google_accounts BEGIN SELECT RAISE(ABORT, 'locked'); END")
        .execute(&db)
        .await
        .unwrap();
    let called = Cell::new(false);

    let result = delete_account(&db, "a", |_| {
        called.set(true);
        Ok::<(), &str>(())
    })
    .await;

    assert!(result.unwrap_err().contains("locked"));
    assert!(!called.get(), "the token went while the account stayed");
    assert_eq!(defaults(&db).await, [("a".to_string(), 1), ("b".to_string(), 0)]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_token_delete_still_deletes_the_account() {
    let db = db_with(&[("a", 1, "2026-01-02"), ("b", 0, "2026-01-01"), ("c", 0, "2026-01-03")]).await;
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();

    delete_account(&db, "a", |_| Err("denied: fake-refresh-token")).await.unwrap().unwrap();

    // The oldest remaining account takes over as default.
    assert_eq!(defaults(&db).await, [("b".to_string(), 1), ("c".to_string(), 0)]);
    let text = lines.text();
    let warned: Vec<&str> = text.lines().filter(|l| l.contains("google_token_delete_failed")).collect();
    assert_eq!(warned.len(), 1, "{text}");
    assert!(warned[0].contains("account_id=a"), "{text}");
    // The store's error text can quote what it held: only the event and the id are logged.
    assert!(!text.contains("fake-refresh-token"), "{text}");
}

/// The row is already gone: keeping the token would leave one no account points to.
#[tokio::test]
async fn a_failed_promote_still_deletes_the_token() {
    let db = db_with(&[("a", 1, "2026-01-02"), ("b", 0, "2026-01-01")]).await;
    sqlx::query("CREATE TRIGGER no_update BEFORE UPDATE ON google_accounts BEGIN SELECT RAISE(ABORT, 'locked'); END")
        .execute(&db)
        .await
        .unwrap();
    let called = Cell::new(false);

    let promoted = delete_account(&db, "a", |_| {
        called.set(true);
        Ok::<(), &str>(())
    })
    .await
    .unwrap();

    assert!(promoted.unwrap_err().contains("locked"));
    assert!(called.get(), "the token stayed after its account went");
    assert_eq!(defaults(&db).await, [("b".to_string(), 0)]);
}

/// `forget_accounts`: every account's token goes, not only the client's.
#[tokio::test]
async fn forgetting_the_client_deletes_every_account_token() {
    let db = db_with(&[("a", 1, "2026-01-02"), ("b", 0, "2026-01-01")]).await;
    let mut seen = Vec::new();

    forget_accounts(&db, |id| {
        seen.push(id.to_string());
        Ok::<(), &str>(())
    })
    .await
    .unwrap();

    seen.sort();
    assert_eq!(seen, ["a", "b"]);
    assert!(defaults(&db).await.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_token_delete_still_forgets_the_accounts() {
    let db = db_with(&[("a", 1, "2026-01-02"), ("b", 0, "2026-01-01")]).await;
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();

    forget_accounts(&db, |_| Err("denied: fake-refresh-token")).await.unwrap();

    assert!(defaults(&db).await.is_empty());
    let text = lines.text();
    let warned: Vec<&str> = text.lines().filter(|l| l.contains("google_token_delete_failed")).collect();
    assert_eq!(warned.len(), 2, "{text}");
    assert!(warned.iter().any(|l| l.contains("account_id=a")), "{text}");
    assert!(warned.iter().any(|l| l.contains("account_id=b")), "{text}");
    assert!(!text.contains("fake-refresh-token"), "{text}");
}

#[tokio::test]
async fn a_failed_db_delete_on_forget_leaves_every_token() {
    let db = db_with(&[("a", 1, "2026-01-02"), ("b", 0, "2026-01-01")]).await;
    sqlx::query("CREATE TRIGGER no_delete BEFORE DELETE ON google_accounts BEGIN SELECT RAISE(ABORT, 'locked'); END")
        .execute(&db)
        .await
        .unwrap();
    let called = Cell::new(false);

    let result = forget_accounts(&db, |_| {
        called.set(true);
        Ok::<(), &str>(())
    })
    .await;

    assert!(result.unwrap_err().contains("locked"));
    assert!(!called.get(), "a token went while its account stayed");
    assert_eq!(defaults(&db).await, [("a".to_string(), 1), ("b".to_string(), 0)]);
}
