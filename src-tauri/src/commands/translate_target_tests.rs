//! Which engine, model and account a translation turn runs on.

use super::*;
use crate::commands::settings::set_setting;

fn temp(tag: &str) -> String {
    std::env::temp_dir()
        .join(format!("puppeteer-ux173-{tag}-{}", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .to_string()
}

/// A Claude account; returns its config dir.
async fn claude_account(db: &Db, id: &str, is_default: bool) -> String {
    let dir = temp(id);
    sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, is_default, created_at) VALUES (?, ?, ?, ?, 'c')")
        .bind(id)
        .bind(id)
        .bind(&dir)
        .bind(is_default)
        .execute(db)
        .await
        .unwrap();
    dir
}

/// A Codex account; returns its home.
async fn codex_account(db: &Db, id: &str, is_default: bool) -> String {
    let home = temp(id);
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES (?, ?, ?, ?, 'c')")
        .bind(id)
        .bind(id)
        .bind(&home)
        .bind(is_default)
        .execute(db)
        .await
        .unwrap();
    home
}

async fn run(db: &Db, id: &str, engine: &str, claude: Option<&str>, codex: Option<&str>) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, engine, status, created_at, claude_account_id, codex_account_id) \
         VALUES (?, 'p1', 'session', ?, 'done', 'c', ?, ?)",
    )
    .bind(id)
    .bind(engine)
    .bind(claude)
    .bind(codex)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_codex_session_translates_on_its_engine_account_and_translation_model() {
    let db = crate::slack_threads::tests::memory_db().await;
    claude_account(&db, "cl-a", true).await;
    codex_account(&db, "cx-a", true).await;
    let b_home = codex_account(&db, "cx-b", false).await;
    set_setting(&db, "translate_engine", "claude").await.unwrap();
    set_setting(&db, "translate_codex_model", "gpt-fast").await.unwrap();
    run(&db, "r1", "codex", None, Some("cx-b")).await;

    let s = for_run(&db, Some("r1")).await.unwrap();
    assert_eq!(s.engine, "codex");
    assert_eq!(s.codex_home.as_deref(), Some(b_home.as_str()));
    assert_eq!(s.account_id.as_deref(), Some("cx-b"));
    assert_eq!(s.claude_config_dir, None);
    // The translation model, never the session's own.
    assert_eq!(s.model, "gpt-fast");
}

#[tokio::test]
async fn a_claude_session_translates_with_its_account() {
    let db = crate::slack_threads::tests::memory_db().await;
    claude_account(&db, "cl-a", true).await;
    let b_dir = claude_account(&db, "cl-b", false).await;
    set_setting(&db, "translate_engine", "codex").await.unwrap();
    set_setting(&db, "translate_model", "haiku").await.unwrap();
    run(&db, "r2", "claude", Some("cl-b"), None).await;

    let s = for_run(&db, Some("r2")).await.unwrap();
    assert_eq!(s.engine, "claude");
    assert_eq!(s.claude_config_dir.as_deref(), Some(b_dir.as_str()));
    assert_eq!(s.codex_home, None);
    assert_eq!(s.model, "haiku");
}

#[tokio::test]
async fn outside_a_session_the_translate_engine_uses_its_default_account() {
    let db = crate::slack_threads::tests::memory_db().await;
    let a_dir = claude_account(&db, "cl-a", true).await;
    let a_home = codex_account(&db, "cx-a", true).await;
    set_setting(&db, "translate_engine", "codex").await.unwrap();
    let s = for_run(&db, None).await.unwrap();
    assert_eq!((s.engine.as_str(), s.codex_home.as_deref()), ("codex", Some(a_home.as_str())));
    assert_eq!(s.account_id.as_deref(), Some("cx-a"));

    set_setting(&db, "translate_engine", "claude").await.unwrap();
    let s = load_settings(&db).await.unwrap();
    assert_eq!((s.engine.as_str(), s.claude_config_dir.as_deref()), ("claude", Some(a_dir.as_str())));
    assert_eq!(s.codex_home, None);
}

#[tokio::test]
async fn an_unknown_run_or_a_lost_account_falls_back_to_the_settings() {
    let db = crate::slack_threads::tests::memory_db().await;
    set_setting(&db, "translate_engine", "codex").await.unwrap();
    let s = for_run(&db, Some("no-such-run")).await.unwrap();
    assert_eq!(s.engine, "codex");
    // An empty Codex translation model is the engine's default.
    assert_eq!(s.model, "");

    set_setting(&db, "translate_engine", "claude").await.unwrap();
    // A run row naming an account that is gone (as the resolver guards against).
    sqlx::query("PRAGMA foreign_keys = OFF").execute(&db).await.unwrap();
    run(&db, "r3", "codex", None, Some("deleted-account")).await;
    let s = for_run(&db, Some("r3")).await.unwrap();
    assert_eq!(s.engine, "claude");
    assert_eq!(other_engine(&s.engine), "codex");
    assert_eq!(other_engine("codex"), "claude");
}
