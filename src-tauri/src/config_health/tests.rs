//! Scan, marks, fixes, triggers and the shapes the UI reads. Each check's own
//! "broken / fine" pair lives in its file.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

use super::test_support::{exec, memory_db, project, project_value, schedule, set, set_project, setting, temp_dir};
use super::*;
use crate::commands::models::fixtures::{add_account, scanned};

const FIXTURE: &str = include_str!("../../../src/lib/__tests__/fixtures/config-health.json");

fn has(report: &HealthReport, id: &str) -> bool {
    report.issues.iter().any(|i| i.id == id)
}

/// Preview then apply with the previewed fingerprint, as the UI does.
async fn preview_and_fix(db: &Db, issue_id: &str) -> fixes::Applied {
    let plan = fixes::preview(db, issue_id).await.unwrap();
    fixes::apply(db, issue_id, Some(&plan.fingerprint)).await.unwrap()
}

// ── scan ──────────────────────────────────────────────────────────────────────

struct Failing;

#[async_trait]
impl Check for Failing {
    fn name(&self) -> &'static str {
        "fake_failing"
    }
    async fn run(&self, _db: &Db) -> Result<Vec<HealthIssue>, String> {
        Err("boom".into())
    }
}

struct Finds;

#[async_trait]
impl Check for Finds {
    fn name(&self) -> &'static str {
        "fake_finds"
    }
    async fn run(&self, _db: &Db) -> Result<Vec<HealthIssue>, String> {
        Ok(vec![HealthIssue::new("fake_finds", "x", Severity::Warn, "configHealth.issue.fake", HealthEntity::new("project", "x", "X"))])
    }
}

/// One issue per `(key, severity)`: the marks logic without real checks.
struct Fixed(&'static [(&'static str, Severity)]);

#[async_trait]
impl Check for Fixed {
    fn name(&self) -> &'static str {
        "fake_fixed"
    }
    async fn run(&self, _db: &Db) -> Result<Vec<HealthIssue>, String> {
        Ok(self
            .0
            .iter()
            .map(|&(key, severity)| {
                HealthIssue::new("fake_fixed", key, severity, "configHealth.issue.fake", HealthEntity::new("project", key, key))
            })
            .collect())
    }
}

async fn scan_fixed(db: &Db, issues: &'static [(&'static str, Severity)]) -> HealthReport {
    scan_with(db, &[Box::new(Fixed(issues))]).await
}

#[tokio::test]
async fn failing_check_reports_health_check_failed_and_others_run() {
    let db = memory_db().await;
    let report = scan_with(&db, &[Box::new(Failing), Box::new(Finds)]).await;
    assert!(has(&report, "fake_finds:x"));
    let failed = report.issues.iter().find(|i| i.id == "health_check_failed:fake_failing").expect("failed issue");
    assert_eq!(failed.severity, Severity::Info);
    assert_eq!(failed.message_key, "configHealth.issue.health_check_failed");
    assert_eq!(failed.params["error"], "boom");
}

#[test]
fn registry_names_are_unique() {
    let names: Vec<&str> = registry().iter().map(|c| c.name()).collect();
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!((names.len(), unique.len()), (19, 19));
}

// ── seen / dismissed ──────────────────────────────────────────────────────────

#[tokio::test]
async fn new_issue_ids_skip_seen() {
    let db = memory_db().await;
    project(&db, "p1", "Shop", "/nowhere/shop").await;
    project(&db, "p2", "Docs", "/nowhere/docs").await;
    // Unreadable marks read as empty.
    set(&db, SEEN_KEY, "{oops").await;
    let report = scan(&db).await;
    assert_eq!(report.new_issue_ids, ["project_folder_missing:p1", "project_folder_missing:p2"]);
    mark_seen(&db, &["project_folder_missing:p1".to_string()]).await.unwrap();
    assert_eq!(scan(&db).await.new_issue_ids, ["project_folder_missing:p2"]);
}

#[tokio::test]
async fn first_scan_seeds_warn_and_info_and_reports_errors() {
    let db = memory_db().await;
    set(&db, DISMISSED_KEY, r#"["fake_fixed:d"]"#).await;
    let report =
        scan_fixed(&db, &[("e", Severity::Error), ("w", Severity::Warn), ("d", Severity::Warn), ("i", Severity::Info)]).await;
    assert_eq!(report.new_issue_ids, ["fake_fixed:e"]);
    // The dismissed warn stays dismissed only; it is not counted as seen.
    assert_eq!(setting(&db, SEEN_KEY).await.as_deref(), Some(r#"["fake_fixed:i","fake_fixed:w"]"#));
    assert_eq!(setting(&db, SEEDED_KEY).await.as_deref(), Some("1"));
}

#[tokio::test]
async fn after_the_seed_a_new_warn_is_new() {
    let db = memory_db().await;
    scan_fixed(&db, &[("e", Severity::Error), ("w", Severity::Warn)]).await;
    let report = scan_fixed(&db, &[("e", Severity::Error), ("w", Severity::Warn), ("w2", Severity::Warn)]).await;
    assert_eq!(report.new_issue_ids, ["fake_fixed:e", "fake_fixed:w2"]);
    assert_eq!(setting(&db, SEEN_KEY).await.as_deref(), Some(r#"["fake_fixed:w"]"#));
}

#[tokio::test]
async fn seeded_scan_reports_unseen_issues_of_every_severity() {
    let db = memory_db().await;
    set(&db, SEEDED_KEY, "1").await;
    set(&db, SEEN_KEY, r#"["fake_fixed:w"]"#).await;
    set(&db, DISMISSED_KEY, r#"["fake_fixed:d"]"#).await;
    let report = scan_fixed(
        &db,
        &[
            ("e", Severity::Error),
            ("w", Severity::Warn),
            ("d", Severity::Warn),
            ("w2", Severity::Warn),
            ("i", Severity::Info),
        ],
    )
    .await;
    assert_eq!(report.new_issue_ids, ["fake_fixed:e", "fake_fixed:w2", "fake_fixed:i"]);
    assert_eq!(setting(&db, SEEN_KEY).await.as_deref(), Some(r#"["fake_fixed:w"]"#));
}

#[tokio::test]
async fn any_stored_seed_flag_counts_as_seeded() {
    let db = memory_db().await;
    set(&db, SEEDED_KEY, "0").await;
    assert_eq!(scan_fixed(&db, &[("w", Severity::Warn)]).await.new_issue_ids, ["fake_fixed:w"]);
    assert_eq!(setting(&db, SEEN_KEY).await, None);
}

#[tokio::test]
async fn seed_flag_waits_for_the_seen_save() {
    let db = memory_db().await;
    exec(
        &db,
        "CREATE TRIGGER no_seen BEFORE INSERT ON settings WHEN NEW.\"key\" = 'config_health_seen' \
         BEGIN SELECT RAISE(ABORT, 'no'); END",
    )
    .await;
    // The seed still applies in memory, so old warns do not pop up meanwhile.
    let report = scan_fixed(&db, &[("e", Severity::Error), ("w", Severity::Warn)]).await;
    assert_eq!(report.new_issue_ids, ["fake_fixed:e"]);
    assert_eq!(setting(&db, SEEN_KEY).await, None);
    assert_eq!(setting(&db, SEEDED_KEY).await, None);
    exec(&db, "DROP TRIGGER no_seen").await;
    scan_fixed(&db, &[("e", Severity::Error), ("w", Severity::Warn)]).await;
    assert_eq!(setting(&db, SEEN_KEY).await.as_deref(), Some(r#"["fake_fixed:w"]"#));
    assert_eq!(setting(&db, SEEDED_KEY).await.as_deref(), Some("1"));
}

#[tokio::test]
async fn seed_with_nothing_to_add_still_sets_the_flag() {
    let db = memory_db().await;
    scan_with(&db, &[]).await;
    assert_eq!(setting(&db, SEEDED_KEY).await.as_deref(), Some("1"));
    assert_eq!(setting(&db, SEEN_KEY).await, None);
}

#[tokio::test]
async fn reappearing_issue_is_new_again() {
    let db = memory_db().await;
    set(&db, SEEDED_KEY, "1").await;
    set(&db, SEEN_KEY, r#"["fake_fixed:w"]"#).await;
    scan_fixed(&db, &[]).await;
    assert_eq!(scan_fixed(&db, &[("w", Severity::Warn)]).await.new_issue_ids, ["fake_fixed:w"]);
}

#[tokio::test]
async fn failed_check_is_seeded_then_new() {
    let failed = "health_check_failed:fake_failing";
    let db = memory_db().await;
    assert!(scan_with(&db, &[Box::new(Failing)]).await.new_issue_ids.is_empty());
    assert_eq!(setting(&db, SEEN_KEY).await, Some(format!(r#"["{failed}"]"#)));
    let db = memory_db().await;
    set(&db, SEEDED_KEY, "1").await;
    assert_eq!(scan_with(&db, &[Box::new(Failing)]).await.new_issue_ids, [failed]);
}

#[tokio::test]
async fn dismiss_error_is_refused() {
    let db = memory_db().await;
    project(&db, "p1", "Shop", "/nowhere/shop").await;
    let err = dismiss(&db, "project_folder_missing:p1").await.unwrap_err();
    assert!(err.starts_with("health_issue_not_dismissable:"), "{err}");
    let err = dismiss(&db, "account_default_unhealthy:none").await.unwrap_err();
    assert!(err.starts_with("issue_resolved:"), "{err}");
    let err = dismiss(&db, "nope").await.unwrap_err();
    assert!(err.starts_with("health_issue_invalid:"), "{err}");
}

#[tokio::test]
async fn dismissed_warn_is_hidden() {
    let db = memory_db().await;
    add_account(&db, "codex", "x1", true).await;
    exec(&db, "UPDATE codex_accounts SET status = 'needs_login'").await;
    let id = "account_default_unhealthy:x1";
    assert!(has(&scan(&db).await, id));
    dismiss(&db, id).await.unwrap();
    let report = scan(&db).await;
    assert!(!has(&report, id));
    assert_eq!(HealthChanged::of(&report, false).warns, 0);
    // A failed check's notice can be hidden too.
    dismiss(&db, "health_check_failed:schedule_paused").await.unwrap();
}

#[tokio::test]
async fn vanished_ids_are_pruned() {
    let db = memory_db().await;
    project(&db, "p1", "Shop", "/nowhere/shop").await;
    add_account(&db, "codex", "x1", true).await;
    exec(&db, "UPDATE codex_accounts SET status = 'needs_login'").await;
    set(&db, SEEN_KEY, r#"["project_folder_missing:p1","project_folder_missing:gone"]"#).await;
    set(&db, DISMISSED_KEY, r#"["account_default_unhealthy:x1","schedule_paused:gone"]"#).await;
    // Pins prune alone; the seed has its own tests.
    set(&db, SEEDED_KEY, "1").await;
    scan(&db).await;
    assert_eq!(setting(&db, SEEN_KEY).await.as_deref(), Some(r#"["project_folder_missing:p1"]"#));
    assert_eq!(setting(&db, DISMISSED_KEY).await.as_deref(), Some(r#"["account_default_unhealthy:x1"]"#));
}

#[tokio::test]
async fn mark_seen_rejects_oversized_input() {
    let db = memory_db().await;
    let many: Vec<String> = (0..501).map(|n| format!("project_folder_missing:{n}")).collect();
    assert!(mark_seen(&db, &many).await.unwrap_err().starts_with("health_ids_invalid:"));
    assert!(mark_seen(&db, &["x".repeat(301)]).await.unwrap_err().starts_with("health_ids_invalid:"));
    assert!(mark_seen(&db, &[" ".to_string()]).await.unwrap_err().starts_with("health_ids_invalid:"));
    assert_eq!(setting(&db, SEEN_KEY).await, None);
}

#[test]
fn marks_keys_are_not_portable() {
    for key in [SEEN_KEY, DISMISSED_KEY, SEEDED_KEY] {
        assert!(!crate::commands::settings::is_portable_setting(key), "{key} must stay out of backups");
        assert!(crate::features::owner(key).is_none(), "{key}");
    }
}

// ── fixes ─────────────────────────────────────────────────────────────────────

async fn pin_setup() -> Db {
    let db = memory_db().await;
    let dir = temp_dir("fix");
    project(&db, "p1", "Shop", &dir.to_string_lossy()).await;
    set_project(&db, "p1", "claude_account_id", Some("gone-c")).await;
    schedule(&db, "s1", "p1", "Nightly", None).await;
    // Another engine: does not follow the Claude pin.
    schedule(&db, "s2", "p1", "Codex job", Some("codex")).await;
    db
}

const PIN: &str = "account_project_pin_missing:p1:claude";

#[tokio::test]
async fn fix_clear_project_account_pin_applies_and_rescan_clears() {
    let db = pin_setup().await;
    let plan = fixes::preview(&db, PIN).await.unwrap();
    let labels: Vec<&str> = plan.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Shop", "Nightly"]);
    assert_eq!(
        plan.items[0].action,
        crate::impact::ImpactAction::Move { from: "gone-c".into(), to: String::new() }
    );
    let applied = fixes::apply(&db, PIN, Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(applied.plan, plan);
    assert_eq!(project_value(&db, "p1", "claude_account_id").await, None);
    assert!(!has(&scan(&db).await, PIN));
}

#[tokio::test]
async fn fix_clear_project_account_pin_stale_fingerprint_is_impact_changed() {
    let db = pin_setup().await;
    let plan = fixes::preview(&db, PIN).await.unwrap();
    schedule(&db, "s3", "p1", "Weekly", Some("claude")).await;
    let err = fixes::apply(&db, PIN, Some(&plan.fingerprint)).await.err().unwrap();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(project_value(&db, "p1", "claude_account_id").await.as_deref(), Some("gone-c"));
}

#[tokio::test]
async fn fix_clear_project_account_pin_gone_is_issue_resolved() {
    let db = pin_setup().await;
    add_account(&db, "claude", "gone-c", true).await;
    for err in [fixes::preview(&db, PIN).await.err().unwrap(), fixes::apply(&db, PIN, None).await.err().unwrap()] {
        assert!(err.starts_with("issue_resolved:"), "{err}");
    }
}

async fn model_setup() -> Db {
    let db = memory_db().await;
    project(&db, "p1", "Shop", "/nowhere/shop").await;
    schedule(&db, "s1", "p1", "Nightly", Some("claude")).await;
    scanned(&db, "claude", &["claude-a-1"], None).await;
    set(&db, "claude_model", "claude-a-1").await;
    set_project(&db, "p1", "default_model_claude", Some("claude-gone-1")).await;
    db
}

const MODEL: &str = "model_project_default_unlisted:p1:claude";

#[tokio::test]
async fn fix_clear_project_default_model_applies_and_rescan_clears() {
    let db = model_setup().await;
    let plan = fixes::preview(&db, MODEL).await.unwrap();
    assert_eq!(plan.items.len(), 2);
    assert_eq!(
        plan.items[1].action,
        crate::impact::ImpactAction::Move { from: "claude-gone-1".into(), to: "claude-a-1".into() }
    );
    fixes::apply(&db, MODEL, Some(&plan.fingerprint)).await.unwrap();
    assert_eq!(project_value(&db, "p1", "default_model_claude").await, None);
    assert!(!has(&scan(&db).await, MODEL));
}

#[tokio::test]
async fn fix_clear_project_default_model_stale_fingerprint_is_impact_changed() {
    let db = model_setup().await;
    let plan = fixes::preview(&db, MODEL).await.unwrap();
    exec(&db, "UPDATE schedules SET enabled = 0").await;
    let err = fixes::apply(&db, MODEL, Some(&plan.fingerprint)).await.err().unwrap();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(project_value(&db, "p1", "default_model_claude").await.as_deref(), Some("claude-gone-1"));
}

#[tokio::test]
async fn fix_clear_project_default_model_gone_is_issue_resolved() {
    let db = model_setup().await;
    set_project(&db, "p1", "default_model_claude", Some("claude-a-1")).await;
    let err = fixes::apply(&db, MODEL, None).await.err().unwrap();
    assert!(err.starts_with("issue_resolved:"), "{err}");
}

#[tokio::test]
async fn fix_other_kinds_apply() {
    let db = memory_db().await;
    project(&db, "p1", "Shop", "/nowhere/shop").await;
    exec(
        &db,
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, codex_account_id) \
         VALUES ('r1', 'p1', 'chat', 'running', 'codex', 'c', 'gone-x')",
    )
    .await;
    set_project(&db, "p1", "default_engine_override", Some("codex")).await;
    set_project(&db, "p1", "default_effort", Some("max")).await;
    set(&db, "default_style", "gone-style").await;
    exec(&db, "INSERT INTO notes (id, project_id, position, created_at, updated_at) VALUES ('n1', 'purged', 0, 'c', 'c')").await;

    preview_and_fix(&db, "account_run_pin_missing:r1").await;
    let run_pin: Option<String> =
        sqlx::query_scalar("SELECT codex_account_id FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
    assert_eq!(run_pin, None);

    // Effort first: it is only judged on a known fixed engine.
    preview_and_fix(&db, "effort_project_unsupported:p1").await;
    assert_eq!(project_value(&db, "p1", "default_effort").await, None);
    set_project(&db, "p1", "default_engine_override", Some("gemini")).await;

    let applied = preview_and_fix(&db, "engine_project_override_unavailable:p1").await;
    assert_eq!(applied.plan.items.len(), 1);
    assert_eq!(project_value(&db, "p1", "default_engine_override").await, None);

    let applied = preview_and_fix(&db, "style_default_missing:global").await;
    assert_eq!(applied.settings_keys, ["default_style"]);
    assert_eq!(setting(&db, "default_style").await.as_deref(), Some(""));

    preview_and_fix(&db, "dangling_project_ref:purged").await;
    let note: Option<String> = sqlx::query_scalar("SELECT project_id FROM notes WHERE id = 'n1'").fetch_one(&db).await.unwrap();
    assert_eq!(note, None);

    let report = scan(&db).await;
    let left: Vec<&str> = report.issues.iter().map(|i| i.check.as_str()).collect();
    assert_eq!(left, ["project_folder_missing"]);
}

#[tokio::test]
async fn fix_errors_name_their_code() {
    let db = memory_db().await;
    project(&db, "p1", "Shop", "/nowhere/shop").await;
    let err = fixes::preview(&db, "project_folder_missing:p1").await.unwrap_err();
    assert!(err.starts_with("health_fix_unavailable:"), "{err}");
    for id in ["nope", "unknown_check:x"] {
        let err = fixes::apply(&db, id, None).await.err().unwrap();
        assert!(err.starts_with("health_issue_invalid:"), "{err}");
    }
}

// ── triggers ──────────────────────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn five_requests_in_two_seconds_scan_once() {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let runs = Arc::new(AtomicUsize::new(0));
    let counter = runs.clone();
    tokio::spawn(triggers::debounce(rx, Duration::from_secs(2), move |_reasons| {
        let counter = counter.clone();
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    }));
    for _ in 0..5 {
        tx.send("lists_changed".to_string()).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    tx.send("periodic".to_string()).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[test]
fn emitters_request_a_scan() {
    use crate::commands::accounts_sync::tests::fn_body;
    let sources = [
        (include_str!("../commands/accounts_sync.rs"), "emit_changed"),
        (include_str!("../commands/lists_sync.rs"), "emit_changed"),
        (include_str!("../commands/settings_backup/gate.rs"), "apply"),
        (include_str!("../commands/vps_servers.rs"), "delete_vps_server"),
        (include_str!("../schedules/commands.rs"), "changed"),
    ];
    for (src, name) in sources {
        let src = src.replace("\r\n", "\n");
        assert!(fn_body(&src, name).contains("config_health::request_scan("), "{name} must request a scan");
    }
}

/// A fix whose plan lists schedules tells the Schedules screen (a desktop fix
/// emits no `impact:applied`). Pinned on the source: the command needs an AppHandle.
#[test]
fn a_fix_on_schedules_emits_schedules_changed() {
    use crate::commands::accounts_sync::tests::fn_body;
    let src = include_str!("commands.rs").replace("\r\n", "\n");
    let body = fn_body(&src, "config_health_fix");
    assert!(body.contains("ImpactKind::Schedule") && body.contains("schedules::CHANGED_EVENT"));
}

/// Writes that reach a scan through a list event pinned above (no own call).
/// The git / cloud account deletes are pinned in `accounts_sync`, the MCP
/// delete / disable in `lists_sync`.
#[test]
fn sign_outs_scan_through_their_list_event() {
    use crate::commands::accounts_sync::tests::fn_body;
    let sources = [
        (include_str!("../commands/claude_accounts/signed_out.rs"), "mark", "emit_changed("),
        (include_str!("../commands/codex_accounts/signed_out.rs"), "on_signed_out", "emit_changed("),
    ];
    for (src, name, event) in sources {
        let src = src.replace("\r\n", "\n");
        assert!(fn_body(&src, name).contains(event), "{name} must emit {event}");
    }
}

#[test]
fn commands_stay_off_the_remote_allow_list() {
    let handlers = include_str!("../handlers.rs");
    for name in ["config_health_scan", "preview_config_health_fix", "config_health_fix", "config_health_dismiss", "config_health_mark_seen"] {
        assert!(!crate::remote::command::ALLOW_LIST.contains(&name), "{name} must stay desktop-only");
        assert!(handlers.contains(&format!("config_health::commands::{name},")), "{name} not registered");
    }
}

// ── shapes the UI reads ───────────────────────────────────────────────────────

#[test]
fn shapes_match_the_ui_fixture() {
    let issues = vec![
        HealthIssue::new(
            "account_project_pin_missing",
            "p1:claude",
            Severity::Error,
            "configHealth.issue.account_project_pin_missing",
            HealthEntity::new("project", "p1", "Shop"),
        )
        .project("p1")
        .param("engine", "claude")
        .param("account", "acc-gone")
        .fix("clear_project_account_pin", "configHealth.fix.clear_project_account_pin", true)
        .open("/projects/p1/settings?section=accounts"),
        HealthIssue::new(
            "style_default_missing",
            "global",
            Severity::Warn,
            "configHealth.issue.style_default_missing_global",
            HealthEntity::new("setting", "default_style", "terse"),
        )
        .param("style", "terse")
        .param("in_trash", "false")
        .fix("clear_default_style", "configHealth.fix.clear_default_style", false)
        .open("/settings/styles"),
        HealthIssue::new("schedule_paused", "s1", Severity::Warn, "configHealth.issue.schedule_paused", HealthEntity::new("schedule", "s1", "Nightly"))
            .project("p2")
            .param("schedule", "Nightly")
            .param("project", "Docs")
            .param("reason", crate::schedules::pause::REPEATED_FAILURES)
            .param("last_message", "Model not available")
            .open("/schedules"),
        HealthIssue::new(
            "dangling_project_ref",
            "old-p",
            Severity::Info,
            "configHealth.issue.dangling_project_ref",
            HealthEntity::new("project", "old-p", "old-p"),
        )
        .param("notes", "2")
        .fix("clear_dangling_project_refs", "configHealth.fix.clear_dangling_project_refs", false),
    ];
    let report = HealthReport {
        issues,
        scanned_at: "2026-12-25T10:00:00+00:00".into(),
        new_issue_ids: vec!["account_project_pin_missing:p1:claude".into()],
    };
    let fix_result = FixResult {
        issue_id: "account_run_pin_missing:r1".into(),
        applied: ImpactPlan::new("clear_run_account_pin", "Fix login bug").finish(),
        report: HealthReport { issues: vec![], scanned_at: "2026-12-25T10:05:00+00:00".into(), new_issue_ids: vec![] },
    };
    let built = serde_json::json!({
        "report": report,
        "fix_result": fix_result,
        "changed": HealthChanged::of(&report, false),
    });
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(built, fixture);
}
