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

use crate::commands::models::fixtures::{scanned_aliases, REAL_SCAN};
use crate::model_policy::resolve::Reason;

/// The stored scan, and the list with every Haiku id off.
fn scan() -> Catalog {
    Catalog { ids: REAL_SCAN.iter().map(|s| s.to_string()).collect(), reported_default: Some("claude-opus-5-5".into()) }
}

fn without_haiku() -> Vec<String> {
    REAL_SCAN.iter().filter(|id| !id.contains("haiku")).map(|s| s.to_string()).collect()
}

fn without_haiku_json() -> String {
    serde_json::json!({ "claude": without_haiku(), "codex": null }).to_string()
}

#[test]
fn an_empty_translate_model_with_haiku_off_runs_the_replacement() {
    let aliases = [("haiku", "claude-haiku-5-5"), ("sonnet", "claude-sonnet-5-5"), ("default", "claude-opus-5-5")]
        .into_iter()
        .map(|(a, id)| (a.to_string(), id.to_string()))
        .collect();
    let off = EnabledModels { claude: Some(without_haiku()), ..Default::default() }.with_claude_aliases(aliases);
    let got = translate_model_choice("claude", "", false, &off, &scan());
    // The `haiku` the session would ask for, replaced by the shared rule.
    assert_eq!(got, resolve_allowed("claude", "haiku", &off, &scan()));
    assert_ne!(got.reason, Reason::Kept);
    assert!(got.model.as_deref().is_some_and(|m| !m.contains("haiku")), "{got:?}");
    // With no scan the alias is not governed: it runs as before.
    let no_map = EnabledModels { claude: Some(without_haiku()), ..Default::default() };
    assert_eq!(translate_model_choice("claude", "", false, &no_map, &scan()), Allowed { model: Some("haiku".into()), reason: Reason::Kept });
    // The CLI picks: nothing to check.
    assert_eq!(translate_model_choice("claude", "", true, &off, &scan()), Allowed { model: None, reason: Reason::Kept });
}

#[test]
fn a_codex_translate_model_off_moves_or_goes_empty() {
    let catalog = Catalog { ids: vec!["gpt-5.5".into(), "gpt-5.4".into(), "gpt-5.1-codex-mini".into()], reported_default: None };
    let on = |ids: &[&str]| EnabledModels { codex: Some(ids.iter().map(|s| s.to_string()).collect()), ..Default::default() };
    assert_eq!(
        translate_model_choice("codex", "gpt-5.4", false, &on(&["gpt-5.1-codex-mini"]), &catalog),
        Allowed { model: Some("gpt-5.1-codex-mini".into()), reason: Reason::NearestSlug }
    );
    assert_eq!(translate_model_choice("codex", "gpt-5.4", false, &on(&[]), &catalog), Allowed { model: None, reason: Reason::NoneLeft });
    // Empty: the engine picks.
    assert_eq!(translate_model_choice("codex", "", false, &on(&[]), &catalog), Allowed { model: None, reason: Reason::Kept });
}

#[tokio::test]
async fn a_run_translates_within_its_projects_list() {
    let db = crate::slack_threads::tests::memory_db().await;
    scanned_aliases(&db).await;
    set_setting(&db, "translate_engine", "claude").await.unwrap();
    sqlx::query("UPDATE projects SET enabled_models = ? WHERE id = 'p1'").bind(without_haiku_json()).execute(&db).await.unwrap();
    run(&db, "r1", "claude", None, None).await;
    // The project turns Haiku off: the reported default instead.
    let s = for_run(&db, Some("r1")).await.unwrap();
    assert_eq!(s.model, "claude-opus-5-5");
    // Outside the run only the global list applies (all on): the default stays.
    let s = for_run(&db, None).await.unwrap();
    assert_eq!((s.model.as_str(), s.cli_default_model), ("", false));
}

#[tokio::test]
async fn without_a_project_only_the_global_list_applies() {
    let db = crate::slack_threads::tests::memory_db().await;
    scanned_aliases(&db).await;
    set_setting(&db, "translate_engine", "claude").await.unwrap();
    set_setting(&db, crate::model_policy::SETTING, &without_haiku_json()).await.unwrap();
    assert_eq!(load_settings(&db).await.unwrap().model, "claude-opus-5-5");
    // Nothing on: Claude leaves the model to the CLI.
    set_setting(&db, crate::model_policy::SETTING, r#"{"claude":[],"codex":[]}"#).await.unwrap();
    let s = load_settings(&db).await.unwrap();
    assert_eq!((s.model.as_str(), s.cli_default_model), ("", true));
    // A Codex translate model that is off with nothing on: no model is set.
    set_setting(&db, "translate_engine", "codex").await.unwrap();
    set_setting(&db, "translate_codex_model", "gpt-5.4").await.unwrap();
    assert_eq!(load_settings(&db).await.unwrap().model, "");
}

/// A session's translation checks its model once, on the settings it runs on (the
/// run's project list), and logs that one move; a caller that only reads a field or
/// brings its own model checks nothing.
#[tokio::test]
async fn the_model_is_resolved_and_logged_once_per_call() {
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();
    let moves = || lines.text().matches("translate_model_off").count();
    let db = crate::slack_threads::tests::memory_db().await;
    scanned_aliases(&db).await;
    set_setting(&db, "translate_engine", "claude").await.unwrap();
    // Haiku is off everywhere; the project also turns off the global pick.
    set_setting(&db, crate::model_policy::SETTING, &without_haiku_json()).await.unwrap();
    let own: Vec<String> = without_haiku().into_iter().filter(|id| id != "claude-opus-5-5").collect();
    sqlx::query("UPDATE projects SET enabled_models = ? WHERE id = 'p1'")
        .bind(serde_json::json!({ "claude": own }).to_string())
        .execute(&db)
        .await
        .unwrap();
    run(&db, "r1", "claude", None, None).await;

    let s = for_run(&db, Some("r1")).await.unwrap();
    assert!(own.contains(&s.model), "{}", s.model);
    assert_eq!(moves(), 1, "{}", lines.text());
    assert!(lines.text().contains(&format!("to=Some(\"{}\")", s.model)), "{}", lines.text());
    // Readers and side tasks with their own model: no check, no line.
    assert_eq!(read_settings(&db).await.unwrap().model, "");
    side_task_settings(&db, "claude", None).await.unwrap();
    assert_eq!(moves(), 1);
    // Outside a run: one check, on the global list.
    assert_eq!(for_run(&db, None).await.unwrap().model, "claude-opus-5-5");
    assert_eq!(moves(), 2);
}
