//! Migration 0061 (UX-173): a Codex model saved in `translate_model` by a user on
//! the Codex translate engine moves to `translate_codex_model`.

use crate::db::test_support::{db_before, migrate_where};

/// A database right before 0061 holding `rows`, then migrated to the end.
async fn upgraded(rows: &[(&str, &str)]) -> super::Db {
    let pool = db_before("0061").await;
    for (key, value) in rows {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(key)
            .bind(value)
            .execute(&pool)
            .await
            .unwrap();
    }
    migrate_where(&pool, |_| true).await;
    pool
}

async fn setting(db: &super::Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_codex_translate_model_moves_to_its_own_key() {
    let db = upgraded(&[("translate_engine", "codex"), ("translate_model", "gpt-x")]).await;
    assert_eq!(setting(&db, "translate_codex_model").await.as_deref(), Some("gpt-x"));
    assert_eq!(setting(&db, "translate_model").await.as_deref(), Some(""));
}

#[tokio::test]
async fn a_claude_translate_model_stays() {
    let db = upgraded(&[("translate_engine", "claude"), ("translate_model", "haiku")]).await;
    assert_eq!(setting(&db, "translate_model").await.as_deref(), Some("haiku"));
    assert_eq!(setting(&db, "translate_codex_model").await, None);
}

#[tokio::test]
async fn a_codex_model_already_set_is_kept() {
    let db = upgraded(&[
        ("translate_engine", " Codex "),
        ("translate_model", "gpt-old"),
        ("translate_codex_model", "gpt-new"),
    ])
    .await;
    assert_eq!(setting(&db, "translate_codex_model").await.as_deref(), Some("gpt-new"));
    assert_eq!(setting(&db, "translate_model").await.as_deref(), Some(""));
}

#[tokio::test]
async fn a_blank_codex_model_is_filled_and_a_fresh_database_migrates() {
    let db = upgraded(&[
        ("translate_engine", "codex"),
        ("translate_model", "gpt-x"),
        ("translate_codex_model", " "),
    ])
    .await;
    assert_eq!(setting(&db, "translate_codex_model").await.as_deref(), Some("gpt-x"));

    let fresh = upgraded(&[]).await;
    assert_eq!(setting(&fresh, "translate_codex_model").await, None);
}

#[tokio::test]
async fn a_claude_model_under_the_codex_engine_stays_claude() {
    for model in ["claude-haiku-4-5", " Sonnet ", "HAIKU", "opus"] {
        let db = upgraded(&[("translate_engine", "codex"), ("translate_model", model)]).await;
        assert_eq!(setting(&db, "translate_codex_model").await, None, "{model}");
        assert_eq!(setting(&db, "translate_model").await.as_deref(), Some(model), "{model}");
    }
}
