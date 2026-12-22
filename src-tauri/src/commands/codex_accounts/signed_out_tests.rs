//! A signed-out Codex account found by a run: which line marks which account,
//! the mark itself, and what the balancer makes of it.
use super::*;
use crate::commands::account_balance::compute_recommendation;
use serde_json::json;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    // Ready accounts `a` (the default) and `b`.
    for (id, default) in [("a", 1), ("b", 0)] {
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, 'c')")
            .bind(id)
            .bind(id)
            .bind(format!("/accounts/{id}"))
            .bind(default)
            .execute(&db)
            .await
            .unwrap();
    }
    db
}

async fn status(db: &Db, id: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT status, last_checked_at FROM codex_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[test]
fn only_a_coded_error_of_a_codex_run_on_an_account_names_it() {
    let line = json!({ "type": "_puppeteer_error", "error": "Codex is not signed in", "code": NOT_LOGGED_IN });
    assert_eq!(signed_out_account("codex", &line, Some("a")), Some("a"));
    assert_eq!(signed_out_account("codex", &line, None), None, "the global ~/.codex login has no row");
    assert_eq!(signed_out_account("codex", &line, Some(" ")), None);
    assert_eq!(signed_out_account("claude", &line, Some("a")), None, "Codex only");
    for other in [
        json!({ "type": "_puppeteer_error", "error": "boom" }),
        json!({ "type": "_puppeteer_error", "error": "boom", "code": "codex_app_server_failed" }),
        json!({ "type": "_puppeteer_stderr", "text": "x", "code": NOT_LOGGED_IN }),
    ] {
        assert_eq!(signed_out_account("codex", &other, Some("a")), None, "{other}");
    }
}

#[tokio::test]
async fn an_account_is_marked_once() {
    let db = db().await;
    assert!(mark_needs_login(&db, "a").await.unwrap());
    let (s, checked) = status(&db, "a").await;
    assert_eq!(s, STATUS_NEEDS_LOGIN);
    assert!(checked.is_some_and(|t| chrono::DateTime::parse_from_rfc3339(&t).is_ok()));
    assert!(!mark_needs_login(&db, "a").await.unwrap(), "already marked: nothing to tell");
    assert!(!mark_needs_login(&db, "gone").await.unwrap());
    assert_eq!(status(&db, "b").await, ("ready".to_string(), None), "other accounts untouched");
}

#[tokio::test]
async fn the_balancer_moves_off_a_marked_default() {
    let db = db().await;
    mark_needs_login(&db, "a").await.unwrap();
    let rec = compute_recommendation(&db, BalanceEngine::Codex).await.unwrap();
    let a = rec.accounts.iter().find(|l| l.id == "a").unwrap();
    assert!(!a.eligible);
    assert_eq!(rec.recommended_id.as_deref(), Some("b"));
    assert!(rec.should_swap);
}
