//! A project that fixes its engine may only default to an effort that engine (and its model
//! there) takes. Declared as a child of `session_defaults.rs` so it can use the private check.

use super::*;
use crate::commands::response_styles::tests::test_db;

fn defaults(engine: Option<&str>, model_claude: Option<&str>, effort: &str) -> ProjectSessionDefaults {
    ProjectSessionDefaults {
        engine: engine.map(str::to_string),
        model_claude: model_claude.map(str::to_string),
        effort: Some(effort.to_string()),
        ..Default::default()
    }
}

#[tokio::test]
async fn validate_refuses_max_for_a_codex_project() {
    let db = test_db().await;
    let err = validate(&db, "p1", defaults(Some("codex"), None, "max")).await.unwrap_err();
    assert_eq!(err, "Effort max does not work with Codex, so it cannot be this project's default");
}

#[tokio::test]
async fn validate_refuses_level_the_claude_model_lacks() {
    let db = test_db().await;
    let err = validate(&db, "p1", defaults(Some("claude"), Some("claude-opus-4-5"), "max")).await.unwrap_err();
    assert_eq!(err, "Effort max does not work with Claude claude-opus-4-5, so it cannot be this project's default");
    assert!(validate(&db, "p1", defaults(Some("claude"), Some("claude-sonnet-4-5"), "low")).await.is_err(), "no effort at all");
}

#[tokio::test]
async fn validate_accepts_any_level_without_override() {
    let db = test_db().await;
    // No fixed engine: a session may still run on Claude, so `max` is kept (the UI warns).
    let saved = validate(&db, "p1", defaults(None, Some("claude-opus-4-5"), "max")).await.unwrap();
    assert_eq!(saved.effort.as_deref(), Some("max"));
}

#[tokio::test]
async fn validate_accepts_a_taken_level() {
    let db = test_db().await;
    for (engine, model, effort) in [(Some("codex"), None, "xhigh"), (Some("claude"), None, "max"), (Some("claude"), Some("claude-opus-4-5"), "high")] {
        let saved = validate(&db, "p1", defaults(engine, model, effort)).await;
        assert_eq!(saved.map(|d| d.effort), Ok(Some(effort.to_string())), "{engine:?} {model:?}");
    }
}
