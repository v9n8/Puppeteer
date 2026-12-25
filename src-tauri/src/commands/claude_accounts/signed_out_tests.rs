//! A signed-out Claude account found by a run: which line marks which account,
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
        sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, 'c')")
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
    sqlx::query_as("SELECT status, last_checked_at FROM claude_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

/// The turn the CLI ends with when the API refuses the login, shaped as the
/// SDK's `SDKAssistantMessage` (`error?: SDKAssistantMessageError`). Only
/// `error` decides; the text is illustrative.
fn assistant_error(error: &str) -> Value {
    json!({
        "type": "assistant",
        "message": {
            "id": "msg_x", "type": "message", "role": "assistant", "model": "<synthetic>",
            "content": [{ "type": "text", "text": "Invalid API key · Please run /login" }],
            "stop_reason": "stop_sequence", "stop_sequence": "",
            "usage": { "input_tokens": 0, "output_tokens": 0 }
        },
        "parent_tool_use_id": null,
        "error": error,
        "uuid": "u",
        "session_id": "s"
    })
}

#[test]
fn an_auth_failed_turn_of_a_claude_run_names_its_account() {
    assert_eq!(signed_out_account("claude", &assistant_error(AUTH_FAILED), Some("a")), Some("a"));
}

#[test]
fn other_errors_and_lines_name_nothing() {
    for code in ["rate_limit", "billing_error", "overloaded", "server_error", "oauth_org_not_allowed", "unknown"] {
        assert_eq!(signed_out_account("claude", &assistant_error(code), Some("a")), None, "{code}");
    }
    let mut plain = assistant_error(AUTH_FAILED);
    plain.as_object_mut().unwrap().remove("error");
    for other in [
        plain,
        json!({ "type": "system", "subtype": "api_retry", "attempt": 1, "error": AUTH_FAILED, "session_id": "s" }),
        json!({ "type": "_puppeteer_error", "error": "Invalid API key · Please run /login" }),
        json!({ "type": "result", "subtype": "success", "is_error": true, "result": "Invalid API key · Please run /login" }),
    ] {
        assert_eq!(signed_out_account("claude", &other, Some("a")), None, "{other}");
    }
    assert_eq!(signed_out_account("codex", &assistant_error(AUTH_FAILED), Some("a")), None, "Claude only");
}

#[test]
fn a_run_without_an_account_marks_nothing() {
    let line = assistant_error(AUTH_FAILED);
    assert_eq!(signed_out_account("claude", &line, None), None, "the global login has no row");
    assert_eq!(signed_out_account("claude", &line, Some(" ")), None);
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
    let rec = compute_recommendation(&db, BalanceEngine::Claude).await.unwrap();
    let a = rec.accounts.iter().find(|l| l.id == "a").unwrap();
    assert!(!a.eligible);
    assert_eq!(rec.recommended_id.as_deref(), Some("b"));
    assert!(rec.should_swap);
}
