//! Engine lock and model membership against a migrated in-memory database with
//! simulated scans (`models::fixtures`): no CLI, no account login.

use super::*;
use crate::commands::models::fixtures::{add_account, memory_db, scanned, scanned_aliases, set};
use crate::commands::models::eligible_model_ids;

const LARGE: &str = "claude-opus-5-5[1m]";
const OPUS: &str = "claude-opus-5-5";
const SOL: &str = "gpt-6.2-sol";

/// Claude account `ca-1` (default) offers both Opus IDs, `ca-2` only the ordinary
/// one; Codex `cx-1` offers Sol. Project `p1` saves the `[1m]` model.
async fn fixture() -> Db {
    let db = memory_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    scanned(&db, "claude", &[LARGE, OPUS], Some(LARGE)).await;
    add_account(&db, "claude", "ca-2", false).await;
    scanned(&db, "claude", &[OPUS], Some(OPUS)).await;
    add_account(&db, "codex", "cx-1", true).await;
    scanned(&db, "codex", &[SOL], Some(SOL)).await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at, default_model_claude) VALUES ('p1', 'p', '/p', 'c', ?)")
        .bind(LARGE)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(eligible_model_ids(&db, "claude", Some("p1"), Some("ca-1")).await.unwrap(), [LARGE, OPUS]);
    assert_eq!(eligible_model_ids(&db, "claude", Some("p1"), Some("ca-2")).await.unwrap(), [OPUS]);
    db
}

async fn run(db: &Db, id: &str, engine: &str, model: Option<&str>, started: bool) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, model, started_at, created_at) VALUES (?, 'p1', 'session', ?, ?, ?, ?, 'c')",
    )
    .bind(id)
    .bind(if started { "done" } else { "fetched" })
    .bind(engine)
    .bind(model)
    .bind(started.then_some("2026-12-12T00:00:00Z"))
    .execute(db)
    .await
    .unwrap();
}

async fn row(db: &Db, id: &str) -> (String, Option<String>, Option<String>) {
    sqlx::query_as("SELECT engine, model, claude_account_id FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_started_session_keeps_its_engine_in_both_directions() {
    let db = fixture().await;
    run(&db, "claude-run", "claude", Some(LARGE), true).await;
    run(&db, "codex-run", "codex", Some(SOL), true).await;
    run(&db, "draft", "codex", None, false).await;
    let refused = check_engine(&load(&db, "claude-run").await.unwrap(), Some("codex")).unwrap_err();
    assert!(refused.starts_with("session_engine_locked: This session runs on 'claude'"), "{refused}");
    assert!(check_engine(&load(&db, "codex-run").await.unwrap(), Some("claude")).unwrap_err().contains("'codex'"));
    // Its own engine, or no engine named, is fine; a draft may switch either way.
    assert!(check_engine(&load(&db, "claude-run").await.unwrap(), Some("claude")).is_ok());
    assert!(check_engine(&load(&db, "claude-run").await.unwrap(), Some("")).is_ok());
    assert!(check_engine(&load(&db, "draft").await.unwrap(), Some("claude")).is_ok());
    // A captured conversation without a start time counts as started too (a mirrored run).
    sqlx::query("UPDATE runs SET started_at = NULL, session_id = 's' WHERE id = 'codex-run'").execute(&db).await.unwrap();
    assert!(check_engine(&load(&db, "codex-run").await.unwrap(), Some("claude")).is_err());
}

#[test]
fn an_unknown_engine_is_refused_with_its_code() {
    assert!(check_known_engine("claude").is_ok());
    assert!(check_known_engine("codex").is_ok());
    for engine in ["gemini", "", "Codex"] {
        let refused = check_known_engine(engine).unwrap_err();
        assert_eq!(refused, format!("session_engine_unknown: Puppeteer cannot run engine '{engine}'. Use Claude or Codex."));
    }
}

#[tokio::test]
async fn a_side_chat_keeps_its_main_sessions_engine_before_its_first_turn() {
    let db = fixture().await;
    run(&db, "main", "claude", Some(LARGE), true).await;
    run(&db, "side", "claude", None, false).await;
    sqlx::query("UPDATE runs SET side_of_run_id = 'main' WHERE id = 'side'").execute(&db).await.unwrap();
    // Not started yet: only being a side chat locks it.
    let side = load(&db, "side").await.unwrap();
    let refused = check_engine(&side, Some("codex")).unwrap_err();
    assert!(refused.starts_with("session_engine_locked: This session runs on 'claude'"), "{refused}");
    assert!(check_engine(&side, Some("claude")).is_ok());
    assert!(check_engine(&side, None).is_ok());
    let refused = check_patch(&db, "side", Some("codex"), None).await.unwrap_err();
    assert!(refused.starts_with("session_engine_locked"), "{refused}");
}

#[tokio::test]
async fn the_model_is_the_pick_else_the_run_s_own_else_the_default_order() {
    let db = fixture().await;
    let pick = |account: &'static str, picked: Option<&'static str>, previous: Option<&'static str>| {
        let db = db.clone();
        async move { model(&db, "claude", "p1", Some(account), picked, previous).await }
    };
    assert_eq!(pick("ca-1", Some(OPUS), Some(LARGE)).await.unwrap(), OPUS);
    assert_eq!(pick("ca-1", None, Some(OPUS)).await.unwrap(), OPUS);
    // No pick and no model of its own: the project's saved `[1m]` model, exactly.
    assert_eq!(pick("ca-1", None, None).await.unwrap(), LARGE);
    // That account lacks the project model: its own first eligible one.
    assert_eq!(pick("ca-2", None, None).await.unwrap(), OPUS);
    // A named model the account did not discover is refused, not swapped.
    let refused = pick("ca-2", Some(LARGE), None).await.unwrap_err();
    assert!(refused.starts_with("session_model_unavailable: Model 'claude-opus-5-5[1m]'"), "{refused}");
    assert!(pick("ca-2", None, Some(LARGE)).await.is_err());
    // A Codex ID on a Claude run is refused as well (it was silently dropped before).
    assert!(pick("ca-1", Some(SOL), None).await.is_err());
    // No source at all for the engine: refused with a way out.
    let none = model(&db, "codex", "p1", Some("gone"), None, None).await.unwrap_err();
    assert!(none.starts_with("session_no_model: No model is available for 'codex'"), "{none}");
}

#[tokio::test]
async fn a_conflicting_patch_is_refused_and_writes_nothing() {
    let db = fixture().await;
    run(&db, "started", "claude", Some(LARGE), true).await;
    run(&db, "draft", "claude", None, false).await;
    let before = row(&db, "started").await;
    assert!(check_patch(&db, "started", Some("codex"), Some(SOL)).await.unwrap_err().starts_with("session_engine_locked"));
    let refused = check_patch(&db, "started", Some("claude"), Some(SOL)).await;
    assert!(refused.as_ref().is_err_and(|e| e.starts_with("session_model_unavailable")), "{refused:?}");
    assert!(check_patch(&db, "started", None, Some(OPUS)).await.is_ok());
    assert_eq!(row(&db, "started").await, before);
    // Before its first start a draft may take the other engine with that engine's model.
    assert!(check_patch(&db, "draft", Some("codex"), Some(SOL)).await.is_ok());
    assert!(check_patch(&db, "draft", Some("codex"), Some(LARGE)).await.is_err());
    // The account the run would use decides: on `ca-2` the `[1m]` model is not offered.
    sqlx::query("UPDATE runs SET claude_account_id = 'ca-2' WHERE id = 'draft'").execute(&db).await.unwrap();
    assert!(check_patch(&db, "draft", Some("claude"), Some(LARGE)).await.is_err());
    assert!(check_patch(&db, "draft", Some("claude"), Some(OPUS)).await.is_ok());
}

#[tokio::test]
async fn an_account_switch_needs_the_run_s_model() {
    let db = fixture().await;
    run(&db, "started", "claude", Some(LARGE), true).await;
    run(&db, "draft", "claude", Some(LARGE), false).await;
    let refused = check_account(&db, "started", "claude", Some("ca-2")).await.unwrap_err();
    assert!(refused.starts_with("session_account_lacks_model: This account cannot run model 'claude-opus-5-5[1m]'"), "{refused}");
    assert!(check_account(&db, "started", "claude", Some("ca-1")).await.is_ok());
    // A draft's account follows the picker, which offers only models of that account.
    assert!(check_account(&db, "draft", "claude", Some("ca-2")).await.is_ok());
    sqlx::query("UPDATE runs SET model = ? WHERE id = 'started'").bind(OPUS).execute(&db).await.unwrap();
    assert!(check_account(&db, "started", "claude", Some("ca-2")).await.is_ok());
}

/// A side chat is a fork that copies the main run's model, and each side turn
/// resumes it with that model as `previous`. `model_policy::check_model` lets a
/// run keep its previous model, so this check is what stops a fork from running
/// on a model now turned off: it refuses rather than keeps it.
#[tokio::test]
async fn a_run_whose_own_model_is_now_off_is_refused_not_kept() {
    let db = fixture().await;
    let only_large = r#"{"claude":["claude-opus-5-5[1m]"],"codex":null}"#;
    crate::commands::models::fixtures::set(&db, "enabled_models", only_large).await;
    for picked in [None, Some(OPUS)] {
        let refused = model(&db, "claude", "p1", Some("ca-1"), picked, Some(OPUS)).await.unwrap_err();
        assert!(refused.starts_with("session_model_unavailable: Model 'claude-opus-5-5'"), "{refused}");
    }
    let enabled = crate::model_policy::EnabledModels::parse(Some(only_large));
    assert!(crate::model_policy::check_model("claude", Some(OPUS), Some(OPUS), &enabled).is_ok());
    // The explicit model a side chat now seeds runs.
    assert_eq!(model(&db, "claude", "p1", Some("ca-1"), Some(LARGE), Some(OPUS)).await.unwrap(), LARGE);
}

/// Claude `ca-1` (default, no alias map) lists two Opus ids and a Sonnet; Codex
/// `cx-1` three slugs in catalog order. Project `p1` has no defaults of its own.
async fn resume_fixture() -> Db {
    let db = memory_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    scanned(&db, "claude", &[OPUS, "claude-opus-4-8", "claude-sonnet-5-5"], Some(OPUS)).await;
    add_account(&db, "codex", "cx-1", true).await;
    scanned(&db, "codex", &["gpt-a", "gpt-b", "gpt-c"], Some("gpt-a")).await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").execute(&db).await.unwrap();
    db
}

/// A resume's model check of `p1` on the default account: the model and the run-log notice.
async fn resume(db: &Db, engine: &str, picked: Option<&str>, previous: Option<&str>) -> Result<(String, Option<String>), String> {
    checked_resume_model(db, engine, "p1", None, picked, previous).await.map(|(m, r)| (m, r.map(|r| r.note())))
}

fn replaced(from: &str, to: &str) -> Result<(String, Option<String>), String> {
    Ok((to.to_string(), Some(format!("[log:info] Model {from} is no longer available, so this session continues with {to}.\n"))))
}

#[tokio::test]
async fn a_resume_continues_on_a_replacement_for_its_own_dead_model() {
    let db = resume_fixture().await;
    // Claude: the CLI dropped the session's Opus; the composer resends it as the pick.
    let gone = "claude-opus-4-1";
    assert_eq!(resume(&db, "claude", None, Some(gone)).await, replaced(gone, OPUS));
    assert_eq!(resume(&db, "claude", Some(gone), Some(gone)).await, replaced(gone, OPUS));
    // Still listed: kept, no notice.
    assert_eq!(resume(&db, "claude", None, Some(OPUS)).await, Ok((OPUS.to_string(), None)));
    // No family left: the default order of a new session (the app default here).
    set(&db, "claude_model", "claude-sonnet-5-5").await;
    assert_eq!(resume(&db, "claude", None, Some("claude-haiku-4-5")).await, replaced("claude-haiku-4-5", "claude-sonnet-5-5"));
    // Turned off in Settings: the newest Opus still on.
    set(&db, "enabled_models", r#"{"claude":["claude-opus-4-8","claude-sonnet-5-5"],"codex":["gpt-a","gpt-c"]}"#).await;
    assert_eq!(resume(&db, "claude", Some(OPUS), Some(OPUS)).await, replaced(OPUS, "claude-opus-4-8"));
    // An alias the scan did not map is not governed: refused as before.
    let refused = resume(&db, "claude", None, Some("sonnet")).await.unwrap_err();
    assert!(refused.starts_with("session_model_unavailable: Model 'sonnet'"), "{refused}");
    // Codex: an off slug moves to the nearest one on (tie toward the head) ...
    assert_eq!(resume(&db, "codex", None, Some("gpt-b")).await, replaced("gpt-b", "gpt-a"));
    // ... a slug the catalog dropped to the default order.
    set(&db, "codex_model", "gpt-c").await;
    assert_eq!(resume(&db, "codex", Some("gpt-gone"), Some("gpt-gone")).await, replaced("gpt-gone", "gpt-c"));
}

#[tokio::test]
async fn a_resume_that_picks_a_dead_model_is_refused() {
    let db = resume_fixture().await;
    for (engine, previous, picked) in [
        ("claude", Some(OPUS), "claude-opus-4-1"),
        ("claude", Some("claude-opus-4-1"), "claude-opus-4-0"),
        ("codex", Some("gpt-a"), "gpt-gone"),
        ("codex", None, "gpt-gone"),
    ] {
        let refused = resume(&db, engine, Some(picked), previous).await.unwrap_err();
        assert!(refused.starts_with(&format!("session_model_unavailable: Model '{picked}'")), "{refused}");
    }
}

/// A run or schedule whose own model is a Claude alias (from an import, or a schedule
/// save while the scan maps it):
/// an alias the account's scan maps to an eligible id runs as that id; an alias the
/// scan does not map is still refused (the list cannot judge it).
#[tokio::test]
async fn a_resume_runs_a_mapped_alias_as_its_id_and_refuses_an_unmapped_one() {
    let db = memory_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    scanned_aliases(&db).await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").execute(&db).await.unwrap();
    assert_eq!(resume(&db, "claude", None, Some("sonnet")).await, Ok(("claude-sonnet-5-5".to_string(), None)));
    assert_eq!(resume(&db, "claude", Some("opus"), Some("opus")).await, Ok((OPUS.to_string(), None)));
    let refused = resume(&db, "claude", None, Some("opusplan")).await.unwrap_err();
    assert!(refused.starts_with("session_model_unavailable: Model 'opusplan'"), "{refused}");
    // The id it maps to is off in Settings › Model: replaced as that id would be.
    set(&db, "enabled_models", r#"{"claude":["claude-sonnet-5-5"],"codex":null}"#).await;
    assert_eq!(resume(&db, "claude", None, Some("opus")).await, replaced("opus", "claude-sonnet-5-5"));
}

/// Every way in checks before its first write: start and retry (engine, then
/// model before the unattended flag, the account snapshot and the running
/// mark), resume (before the transcript copy and the mark), account switches
/// (before the copy), and both composer patches (before the run_meta broadcast).
/// These paths need an AppHandle or a paired relay, so their order is checked.
#[test]
fn every_entry_point_checks_before_it_writes() {
    fn body<'a>(src: &'a str, head: &str) -> &'a str {
        let from = src.find(head).unwrap_or_else(|| panic!("missing {head}"));
        &src[from..from + src[from..].find("\n}\n").unwrap()]
    }
    fn before(body: &str, check: &str, writes: &[&str]) {
        let at = body.find(check).unwrap_or_else(|| panic!("missing {check}"));
        for w in writes {
            let first = body.find(w).unwrap_or_else(|| panic!("missing {w}"));
            assert!(at < first, "{check} must come before {w}");
        }
    }
    let start = include_str!("start.rs").replace("\r\n", "\n");
    let start = body(&start, "pub(crate) async fn start_run_inner(");
    before(start, "session_selection::check_engine(", &["skill_proposals::set(", "start_mark::mark_running("]);
    // An unknown engine is refused before any binary lookup, which would take it for Codex.
    before(start, "session_selection::check_known_engine(", &["session_selection::checked_model(", "codex_start_account(", "codex_bin::resolve_codex(", "claude_bin::sdk_override("]);
    // The model check comes before the resolution that may create the profile
    // directory or run the Codex auto-balancer (`codex_start_account`).
    before(start, "session_selection::checked_model(", &["resolve_runtime_account(", "codex_start_account(", "skill_proposals::set(", "start_mark::mark_running("]);
    let resume = include_str!("resume.rs").replace("\r\n", "\n");
    let resume = body(&resume, "pub(crate) async fn resume_run_with(");
    before(resume, "session_selection::checked_resume_model(", &["effective_run_claude_account(", "run_codex_account(", "mirror_codex_rollout_for_account(", "mirror_claude_transcript(", "UPDATE runs SET"]);
    assert!(resume.contains("buf.push_str(&model_replaced.as_ref().map(|r| r.note()).unwrap_or_default());"));
    let claude = include_str!("account.rs").replace("\r\n", "\n");
    before(&claude, "session_selection::check_account(", &["if status == \"running\" {", "mirror_claude_transcript_for_account("]);
    let codex = include_str!("../run_codex_account.rs").replace("\r\n", "\n");
    before(&codex, "session_selection::check_account(", &["mirror_codex_rollout_for_account(", "let query = match &mirrored"]);
    let meta = include_str!("../../remote/meta.rs").replace("\r\n", "\n");
    before(body(&meta, "pub async fn set_run_meta("), "session_selection::check_patch(", &["store.apply_run_meta("]);
    let handler = include_str!("../../remote/handler.rs").replace("\r\n", "\n");
    before(body(&handler, "async fn handle_start_run("), "selection::allowed(", &["publish_run_meta(", "start_run_inner(", "resume_run_with("]);
    let set_meta = body(&handler, "async fn handle_set_run_meta(");
    before(set_meta, "selection::allowed(", &["publish_run_meta(", "run_account::apply("]);
    before(set_meta, "if (claude.is_some() || codex.is_some()) && (cmd.engine.is_some() || cmd.model.is_some())",
        &["publish_run_meta(", "run_account::apply("]);
}

/// The check resolves the account the way a start would, but only reads: a
/// refused start leaves no profile directory behind.
#[tokio::test]
async fn a_refused_check_creates_no_profile_directory() {
    let db = memory_db().await;
    let dir = std::env::temp_dir().join(format!("puppeteer-guard-{}", uuid::Uuid::new_v4()));
    sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) VALUES ('fresh', 'f', ?, 'ready', 1, 'c')")
        .bind(dir.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").execute(&db).await.unwrap();
    assert_eq!(resolved_account(&db, "claude", "p1", None).await.unwrap().as_deref(), Some("fresh"));
    let refused = checked_model(&db, "claude", "p1", None, Some(LARGE), None).await.unwrap_err();
    assert!(refused.starts_with("session_no_model:"), "{refused}");
    assert!(!dir.exists(), "no profile directory was created");
    assert!(resolved_account(&db, "claude", "p1", Some("gone")).await.unwrap_err().contains("no longer exists"));
}

#[test]
fn only_the_selection_codes_count_as_refusals() {
    for code in [
        "session_engine_locked: x",
        "session_model_unavailable: x",
        "session_no_model: x",
        "session_account_lacks_model: x",
        "session_account_missing: x",
    ] {
        assert!(is_refusal(code), "{code}");
    }
    for other in ["session_selection_changed: x", "over budget", "model_disabled:m: x", ""] {
        assert!(!is_refusal(other), "{other}");
    }
}

/// A Conductor wake the checks refuse is reported at once (a retry cannot help).
#[test]
fn a_refused_conductor_wake_is_reported() {
    let wake = include_str!("../../conductor/wake.rs").replace("\r\n", "\n");
    let at = wake.find("session_selection::is_refusal(&e)").expect("the refusal branch");
    let report = wake.find("nudge_delivery::report_refused(app, conductor_run_id, &e)").expect("the report");
    assert!(at < report && report < wake.find("lost_twice(&db, conductor_run_id).await").unwrap());
}
