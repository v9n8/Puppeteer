//! Migration 0061 (UX-173): a Codex model saved in `translate_model` by a user on
//! the Codex translate engine moves to `translate_codex_model`.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

/// Run the migrations named before `upto` (all when `None`) from a copy of the folder.
async fn migrate(pool: &super::Db, upto: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if upto.is_none_or(|u| name.as_str() < u) {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A database right before 0061 holding `rows`, then migrated to the end.
async fn upgraded(rows: &[(&str, &str)]) -> super::Db {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    migrate(&pool, Some("0061")).await;
    for (key, value) in rows {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(key)
            .bind(value)
            .execute(&pool)
            .await
            .unwrap();
    }
    migrate(&pool, None).await;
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
