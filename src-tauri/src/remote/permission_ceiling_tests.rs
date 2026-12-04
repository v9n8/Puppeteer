use super::*;

async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, status, created_at) VALUES
         ('r1', 'p1', 'session', 'claude', 'done', '2026-01-01')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

async fn set_global(db: &Db, mode: &str) {
    crate::commands::settings::set_setting(db, "default_permission_mode", mode).await.unwrap();
}

async fn set_project(db: &Db, mode: Option<&str>) {
    sqlx::query("UPDATE projects SET default_permission_mode = ? WHERE id = 'p1'")
        .bind(mode)
        .execute(db)
        .await
        .unwrap();
}

/// `(room, run, action, result, reason)` of every audit row, oldest first.
async fn audit_rows(db: &Db) -> Vec<(Option<String>, Option<String>, String, String, Option<String>)> {
    let mut rows: Vec<_> = audit::list_audit(db, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.room_id, e.run_id, e.action, e.result, e.reason))
        .collect();
    rows.reverse();
    rows
}

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

const ALLOWED: [&str; 4] = ["auto", "acceptEdits", "plan", "default"];

#[test]
fn refused_modes_are_exactly_bypass_and_dont_ask() {
    for (mode, expected) in [
        ("bypassPermissions", true),
        ("dontAsk", true),
        (" dontAsk ", true),
        ("default", false),
        ("acceptEdits", false),
        ("plan", false),
        ("auto", false),
        ("yolo", false),
        ("", false),
    ] {
        assert_eq!(refused(mode), expected, "{mode:?}");
    }
}

#[test]
fn reject_reason_matches_the_ceiling_reason() {
    assert_eq!(RejectReason::PermissionModeNotAllowed.as_str(), REASON);
}

#[test]
fn errors_are_coded_for_the_ui() {
    // `backendError.ts` reads `<code>: <detail>` and quotes nothing from it.
    for err in [refusal_error("bypassPermissions"), default_refusal_error("dontAsk")] {
        assert!(err.starts_with("permission_mode_not_allowed: '"), "{err}");
        assert!(err.contains("pick auto, acceptEdits, plan or default"), "{err}");
    }
}

#[tokio::test]
async fn bridge_refuses_an_explicit_refused_pick() {
    for mode in ["bypassPermissions", "dontAsk"] {
        let db = test_db().await;
        let err = gate(&db, Some("rm_1"), true, Scope::Run("r1"), s(mode), "ipc:start_run").await.unwrap_err();
        assert_eq!(err, refusal_error(mode));
        assert_eq!(
            audit_rows(&db).await,
            vec![(s("rm_1"), s("r1"), "ipc:start_run".into(), audit::RESULT_REJECTED.into(), s(REASON))],
            "{mode}"
        );
    }
}

#[tokio::test]
async fn bridge_refuses_when_the_default_resolves_to_a_refused_mode() {
    // No pick, global default Bypass.
    let db = test_db().await;
    set_global(&db, "bypassPermissions").await;
    assert!(gate(&db, None, true, Scope::Run("r1"), None, "ipc:resume_run").await.is_err());
    // An unknown pick falls through to that default, like the launch.
    assert!(gate(&db, None, true, Scope::Run("r1"), s("yolo"), "ipc:resume_run").await.is_err());
    // A blank pick too.
    assert!(gate(&db, None, true, Scope::Run("r1"), s(""), "ipc:start_run").await.is_err());
    assert_eq!(audit_rows(&db).await.len(), 3);
    // The project's default wins over an allowed global one, for a run and for a new session.
    set_global(&db, "plan").await;
    set_project(&db, Some("dontAsk")).await;
    assert!(gate(&db, None, true, Scope::Run("r1"), None, "ipc:start_conductor").await.is_err());
    let err = gate(&db, None, true, Scope::Project("p1"), None, "ipc:focus_start_with_ai").await.unwrap_err();
    assert_eq!(err, refusal_error("dontAsk"));
    // An allowed pick still launches over a refused default.
    assert_eq!(gate(&db, None, true, Scope::Run("r1"), s("plan"), "ipc:start_run").await, Ok(s("plan")));
}

#[tokio::test]
async fn bridge_pins_allowed_modes() {
    let db = test_db().await;
    for mode in ALLOWED {
        assert_eq!(gate(&db, Some("rm_1"), true, Scope::Run("r1"), s(mode), "ipc:start_run").await, Ok(s(mode)));
    }
    set_global(&db, "plan").await;
    assert_eq!(gate(&db, None, true, Scope::Run("r1"), None, "ipc:start_run").await, Ok(s("plan")));
    set_global(&db, "auto").await;
    set_project(&db, Some("acceptEdits")).await;
    assert_eq!(gate(&db, None, true, Scope::Project("p1"), None, "ipc:start_run").await, Ok(s("acceptEdits")));
    assert!(audit_rows(&db).await.is_empty(), "an allowed launch writes no refusal");
}

#[tokio::test]
async fn effective_matches_the_launch_rule() {
    let db = test_db().await;
    let modes = [None, Some(""), Some("yolo"), Some("auto"), Some("plan"), Some("bypassPermissions"), Some("dontAsk")];
    for project in modes {
        set_project(&db, project).await;
        for global in modes {
            set_global(&db, global.unwrap_or("")).await;
            for pick in modes {
                let expected = resolve_permission_mode(pick, project, global.unwrap_or(""));
                let got = effective(&db, Scope::Run("r1"), pick).await.unwrap();
                assert_eq!(got, expected, "pick {pick:?} project {project:?} global {global:?}");
                assert_eq!(effective(&db, Scope::Project("p1"), pick).await.unwrap(), expected);
            }
        }
    }
    assert!(effective(&db, Scope::Run("missing"), None).await.is_err());
}

#[tokio::test]
async fn local_calls_pass_through_untouched() {
    let db = test_db().await;
    set_global(&db, "bypassPermissions").await;
    // A run that does not exist still passes: nothing is read for a local call.
    for pick in [s("bypassPermissions"), s("dontAsk"), None, s("yolo")] {
        assert_eq!(gate(&db, None, false, Scope::Run("missing"), pick.clone(), "ipc:start_run").await, Ok(pick));
    }
    assert_eq!(default_gate(&db, None, false, DefaultOf::Global, Some("bypassPermissions"), "ipc:x").await, Ok(()));
    assert!(audit_rows(&db).await.is_empty());
}

#[test]
fn meta_refused_only_from_the_bridge() {
    assert!(meta_refused(true, Some("bypassPermissions")));
    assert!(meta_refused(true, Some("dontAsk")));
    assert!(!meta_refused(false, Some("bypassPermissions")));
    assert!(!meta_refused(true, Some("auto")));
    assert!(!meta_refused(true, Some("")));
    assert!(!meta_refused(true, None));
}

#[test]
fn a_backup_never_brings_bypass_and_from_a_paired_device_no_refused_mode() {
    for (from_remote, mode, expected) in [
        (false, "bypassPermissions", true),
        (true, "bypassPermissions", true),
        (true, "dontAsk", true),
        (false, "dontAsk", false),
        (true, "plan", false),
        (false, "auto", false),
    ] {
        assert_eq!(import_refused(from_remote, mode), expected, "{from_remote} {mode}");
    }
}

#[tokio::test]
async fn bridge_may_not_set_a_refused_default_mode() {
    let db = test_db().await;
    let action = "ipc:update_setting:default_permission_mode";
    for mode in ["bypassPermissions", "dontAsk", " dontAsk"] {
        assert_eq!(default_gate(&db, Some("rm_1"), true, DefaultOf::Global, Some(mode), action).await, Err(default_refusal_error(mode)));
    }
    for mode in [Some("auto"), Some("acceptEdits"), Some("plan"), Some("default"), Some(""), None] {
        assert_eq!(default_gate(&db, Some("rm_1"), true, DefaultOf::Global, mode, action).await, Ok(()), "{mode:?}");
    }
    let rows = audit_rows(&db).await;
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r == &(s("rm_1"), None, action.to_string(), audit::RESULT_REJECTED.to_string(), s(REASON))));
}

// A remote save that keeps the stored default (the project page sends every
// default when only the effort changed) passes; only a change to a refused mode
// is refused.
#[tokio::test]
async fn bridge_may_keep_but_not_change_to_a_refused_default_mode() {
    let db = test_db().await;
    let project = "ipc:set_project_session_defaults";
    set_project(&db, Some("bypassPermissions")).await;
    assert_eq!(default_gate(&db, Some("rm_1"), true, DefaultOf::Project("p1"), Some("bypassPermissions"), project).await, Ok(()));
    set_global(&db, "dontAsk").await;
    let global = "ipc:update_setting:default_permission_mode";
    assert_eq!(default_gate(&db, Some("rm_1"), true, DefaultOf::Global, Some(" dontAsk"), global).await, Ok(()));
    assert!(audit_rows(&db).await.is_empty(), "keeping a stored mode is not a refusal");
    // A change to a refused mode is refused, for a project and the global default.
    set_project(&db, Some("plan")).await;
    let err = default_gate(&db, Some("rm_1"), true, DefaultOf::Project("p1"), Some("dontAsk"), project).await;
    assert_eq!(err, Err(default_refusal_error("dontAsk")));
    let err = default_gate(&db, Some("rm_1"), true, DefaultOf::Global, Some("bypassPermissions"), global).await;
    assert_eq!(err, Err(default_refusal_error("bypassPermissions")));
    let mut rows = audit_rows(&db).await;
    rows.sort();
    assert_eq!(
        rows,
        vec![
            (s("rm_1"), None, project.to_string(), audit::RESULT_REJECTED.to_string(), s(REASON)),
            (s("rm_1"), None, global.to_string(), audit::RESULT_REJECTED.to_string(), s(REASON)),
        ]
    );
}

// ── Wiring (the commands need an AppHandle / a webview, so check the source) ──

/// The text from `start` to the first `end` after it.
fn section<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
    let from = src.find(start).unwrap_or_else(|| panic!("missing {start}"));
    let rest = &src[from..];
    &rest[..rest.find(end).unwrap_or_else(|| panic!("no {end:?} after {start}"))]
}

fn before(body: &str, first: &str, then: &str) {
    let a = body.find(first).unwrap_or_else(|| panic!("missing {first}"));
    let b = body.find(then).unwrap_or_else(|| panic!("missing {then}"));
    assert!(a < b, "{first} must come before {then}");
}

fn fix(src: &str) -> String {
    src.replace("\r\n", "\n")
}

#[test]
fn phone_start_checks_before_create_and_before_launch() {
    let src = fix(include_str!("handler.rs"));
    let body = section(&src, "async fn handle_start_run(", "\n}\n");
    before(body, "ceiling::pin_for_controller(ctx, cmd, action, ceiling::Scope::Project(&project_id))", "create_session_run_for_remote(");
    before(body, "ceiling::launch_mode(ctx, cmd, action, &run_id, is_running)", "resume_run_with(");
    before(body, "ceiling::launch_mode(", "start_run_inner(");
    before(body, "ceiling::launch_mode(", "publish_run_meta(");
    let resume = section(body, "resume_run_with(", ".await");
    assert!(resume.contains("launch_mode,") && !resume.contains("permission_mode"), "{resume}");
    assert!(body.contains("permission_mode_override: launch_mode,"));
    assert!(!body.contains("permission_mode_override: permission_mode"));
}

#[test]
fn phone_set_run_meta_checks_before_publishing() {
    let src = fix(include_str!("handler.rs"));
    let body = section(&src, "async fn handle_set_run_meta(", "\n}\n");
    before(body, "ceiling::meta_allowed(ctx, cmd, action, &run_id)", "publish_run_meta(");
    let publish = section(&src, "fn publish_run_meta(", "\n}\n");
    assert!(publish.contains("permission_mode.filter(|m| !ceiling::refused(m))"));
}

#[test]
fn bridge_commands_gate_before_launch() {
    let runs = fix(include_str!("../commands/runs.rs"));
    let start = section(&runs, "pub async fn start_run(", "\n}\n");
    before(start, "permission_ceiling::start_payload(&app, &webview,", "start_run_inner(");
    let resume = section(&runs, "pub async fn resume_run(", "\n}\n");
    before(resume, "permission_ceiling::resume_mode(&app, &webview,", "resume_run_with(");

    let conductor = fix(include_str!("../conductor/commands.rs"));
    let body = section(&conductor, "pub async fn start_conductor(", "\n}\n");
    before(body, "permission_ceiling::gate_bridge(", "launch_token(");
    assert!(section(body, "permission_ceiling::gate_bridge(", ".await").contains("Scope::Run(&run_id)"));

    let focus = fix(include_str!("../commands/focus_ai.rs"));
    let body = section(&focus, "pub async fn focus_start_with_ai(", "\n}\n");
    before(body, "permission_ceiling::gate_bridge(", "create_session_run(");
    assert!(body.contains("permission_mode_override: permission_mode,"));

    // The banner's resume of cut-off runs: checked in runs/interrupted.rs (its own
    // tests allow no other file to name its functions).

    let meta = fix(include_str!("meta.rs"));
    let body = section(&meta, "pub async fn set_run_meta(", "\n}\n");
    before(body, "ceiling::meta_refused(crate::remote::guard::from_remote_bridge(&webview)", "apply_run_meta(");
}

/// Every launch site, reviewed: a new caller of `start_run_inner(` / `resume_run_with(`
/// fails here until someone decides whether a paired device can reach it.
#[test]
fn every_launch_site_is_reviewed() {
    let reviewed: &[(&str, usize, &str)] = &[
        ("commands/runs.rs", 2, "start_run / resume_run: start_payload / resume_mode"),
        ("remote/handler.rs", 2, "phone / web Controller: pin_for_controller / launch_mode"),
        ("conductor/commands.rs", 1, "start_conductor: gate_bridge"),
        ("commands/focus_ai.rs", 1, "focus_start_with_ai: gate_bridge"),
        ("runs/interrupted.rs", 1, "the cut-off runs banner's resume: gate"),
        ("conductor/tools.rs", 2, "workers: capped at their conductor's own mode"),
        ("conductor/wake.rs", 1, "wake: the mode the conductor launched with"),
        ("runs/routing/escalate.rs", 1, "escalation: keeps the worker's mode"),
        ("schedules/runner.rs", 1, "schedules: switching one on is local-only"),
    ];
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, usize)>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = path.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                walk(&path, root, out);
                continue;
            }
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name.contains("_tests_") {
                continue;
            }
            let src = fix(&std::fs::read_to_string(&path).unwrap());
            // The code before the first test module (`mod tests {`, `mod mirror_tests {`, …).
            let is_test_mod = |l: &str| l.trim_start().starts_with("mod ") && (l.contains("tests {") || l.contains("tests;"));
            let code = src.lines().take_while(|l| !is_test_mod(l));
            let calls = code
                .filter(|l| l.contains("start_run_inner(") || l.contains("resume_run_with("))
                .filter(|l| !l.trim_start().starts_with("//") && !l.contains("fn start_run_inner(") && !l.contains("fn resume_run_with("))
                .count();
            if calls > 0 {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, calls));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    walk(&root, &root, &mut found);
    found.sort();
    let mut expected: Vec<(String, usize)> = reviewed.iter().map(|(f, n, _)| (f.to_string(), *n)).collect();
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn bridge_default_mode_writes_are_gated() {
    let settings = fix(include_str!("../commands/settings.rs"));
    let body = section(&settings, "pub async fn update_setting(", "\n}\n");
    // `set_setting(db` — `remote_may_set_setting(` above also ends in `set_setting(`.
    before(body, "default_gate_bridge(&app, &webview, db.inner(), DefaultOf::Global,", "set_setting(db.inner()");
    let defaults = fix(include_str!("../commands/session_defaults.rs"));
    let body = section(&defaults, "pub async fn set_project_session_defaults(", "\n}\n");
    before(body, "default_gate_bridge(&app, &webview, db.inner(), DefaultOf::Project(&project_id),", "set(db.inner()");
}
