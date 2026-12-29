//! The warm park's state machine: Running → Announcing → ParkedWarm →
//! Leased → Running (adopt) or Discarding → QuietExit, and every way out.

use super::*;
use crate::commands::runs::send_user_message_inner;
use crate::runs::stand_in::{self, Echo};
use crate::runs::stdin_writer::queued_tests::{message, run_db};
use crate::runs::TurnGate;
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Mutex;

/// The table is app-wide and `discard_all` empties it: one test at a time.
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static SERIAL: OnceLock<Mutex<()>> = OnceLock::new();
    SERIAL.get_or_init(Default::default).lock().await
}

fn key() -> WarmKey {
    WarmKey {
        eligible: true,
        claude_account: Some("a1".into()),
        model: Some("haiku".into()),
        effort: Some("low".into()),
        sdk_mode: "default".into(),
        cwd: "/tmp/p1".into(),
        mcp: 1,
        spawn_env: 2,
        context: Some(3),
        reseed: false,
    }
}

fn success() -> Value {
    json!({ "type": "result", "subtype": "success", "is_error": false })
}

/// A registered session `run_id` of a new generation, spawned with [`key`],
/// whose process echoes like `cat` and ends when its input closes.
async fn live(registry: &RunRegistry, run_id: &str) -> (u64, Echo) {
    let (mut child, echo) = stand_in::spawn_echo().await;
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let generation = crate::runs::generation::next();
    registry.lock().await.insert(
        run_id.to_string(),
        RunHandles {
            proc: None,
            pgid: None,
            child,
            stdin: input,
            session_id: Arc::new(Mutex::new(None)),
            log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: Some("a1".into()),
            codex_account_id: None,
            turn_gate: TurnGate::default(),
            generation,
        },
    );
    record_spawn(generation, key());
    (generation, echo)
}

/// The drain at a qualifying `result`: the input is held, the process parked,
/// its `run:done` announced.
async fn parked(registry: &RunRegistry, run_id: &str) -> (u64, Echo, u64) {
    let (generation, echo) = live(registry, run_id).await;
    let stdin = registry.lock().await.get_mut(run_id).unwrap().stdin.take().unwrap();
    let token = park(registry, run_id, generation, stdin).await.expect("parked");
    announced(generation);
    (generation, echo, token)
}

/// The process ended: its stdout reached EOF.
async fn exits(echo: &mut Echo) -> bool {
    let eof = async {
        while let Ok(Some(_)) = echo.next_line().await {}
    };
    tokio::time::timeout(Duration::from_secs(10), eof).await.is_ok()
}

async fn still_runs(echo: &mut Echo) -> bool {
    tokio::time::timeout(Duration::from_millis(200), echo.next_line()).await.is_err()
}

async fn row(db: &sqlx::SqlitePool, run_id: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT status, finished_at FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
}

#[path = "warm_idle_bookkeeping_tests.rs"]
mod bookkeeping;
#[path = "warm_idle_cap_tests.rs"]
mod cap;

#[test]
fn park_decision_table() {
    let eligible = key();
    let unattended = WarmKey { eligible: crate::runs::precompact::is_interactive(None, true), ..key() };
    let worker = WarmKey { eligible: crate::runs::precompact::is_interactive(Some("worker"), false), ..key() };
    let unbounded = WarmKey { context: None, ..key() };
    let origin = json!({ "type": "result", "subtype": "success", "origin": { "kind": "task-notification" } });
    let error = json!({ "type": "result", "subtype": "error_during_execution" });
    let is_error = json!({ "type": "result", "subtype": "success", "is_error": true });
    // (engine, result, closing, stopping, unresolved_error, key) → park
    let rows: [(&str, &Value, bool, bool, bool, Option<&WarmKey>, bool); 13] = [
        ("claude", &success(), true, false, false, Some(&eligible), true),
        ("codex", &success(), true, false, false, Some(&eligible), false),
        ("claude", &origin, true, false, false, Some(&eligible), false),
        ("claude", &error, true, false, false, Some(&eligible), false),
        ("claude", &is_error, true, false, false, Some(&eligible), false),
        ("claude", &success(), true, false, true, Some(&eligible), false),
        ("claude", &success(), true, true, false, Some(&eligible), false),
        // A live background task, a queued follow-up, a held steer: not closing.
        ("claude", &success(), false, false, false, Some(&eligible), false),
        ("claude", &success(), true, false, false, Some(&unattended), false),
        ("claude", &success(), true, false, false, Some(&worker), false),
        // No context (too many files): never adopted, so not held either.
        ("claude", &success(), true, false, false, Some(&unbounded), false),
        ("claude", &success(), true, false, false, None, false),
        ("claude", &json!({ "type": "result", "subtype": "success" }), true, false, false, Some(&eligible), true),
    ];
    for (i, (engine, result, closing, stopping, unresolved, key, want)) in rows.into_iter().enumerate() {
        assert_eq!(wants_park(engine, result, closing, stopping, unresolved, key), want, "row {i}");
    }
}

/// FU-58: a completed turn flagged only for auto-mode skips parks; a real error next to them does not.
#[test]
fn an_auto_mode_only_result_parks() {
    use crate::runs::auto_mode_unchecked::{sample, SKIP};
    assert!(wants_park("claude", &sample("success", &[SKIP]), true, false, false, Some(&key())));
    assert!(!wants_park("claude", &sample("success", &[SKIP, "API Error: 500"]), true, false, false, Some(&key())));
}

#[tokio::test]
async fn kill_switch_from_env_or_setting() {
    assert!(enabled_from(None, None));
    assert!(enabled_from(Some("1"), Some("1")));
    assert!(!enabled_from(Some("0"), None));
    assert!(!enabled_from(Some(" 0 "), None));
    assert!(!enabled_from(None, Some("0")));
    let db = run_db("wi-switch").await;
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, '0')").bind(SETTING).execute(&db).await.unwrap();
    assert!(!enabled(&db).await);
}

#[test]
fn keep_warm_setting_is_not_portable() {
    assert!(!crate::commands::settings::is_portable_setting(SETTING));
}

#[test]
fn compare_table() {
    let base = key();
    assert_eq!(compare(&base, &base), Fit::Reuse);
    assert_eq!(compare(&base, &WarmKey { claude_account: Some(" a1 ".into()), ..key() }), Fit::Reuse);
    let rows: [(WarmKey, &str); 11] = [
        (WarmKey { eligible: false, ..key() }, "not interactive"),
        (WarmKey { claude_account: Some("a2".into()), ..key() }, "account"),
        (WarmKey { model: None, ..key() }, "model cleared"),
        (WarmKey { effort: None, ..key() }, "effort cleared"),
        (WarmKey { sdk_mode: "bypassPermissions".into(), ..key() }, "bypass"),
        (WarmKey { mcp: 9, ..key() }, "mcp"),
        (WarmKey { cwd: "/tmp/other".into(), ..key() }, "cwd"),
        (WarmKey { context: Some(9), ..key() }, "context files"),
        (WarmKey { context: None, ..key() }, "context files"),
        (WarmKey { spawn_env: 9, ..key() }, "spawn env"),
        (WarmKey { reseed: true, ..key() }, "style or language"),
    ];
    for (new, why) in rows {
        assert_eq!(compare(&base, &new), Fit::Respawn(why));
    }
    let bypass = WarmKey { sdk_mode: "bypassPermissions".into(), ..key() };
    assert_eq!(compare(&bypass, &key()), Fit::Respawn("bypass"));
    // Too many files at the spawn and at the resume: still never reused.
    let unbounded = WarmKey { context: None, ..key() };
    assert_eq!(compare(&unbounded, &unbounded), Fit::Respawn("context files"));
    assert_eq!(compare(&unbounded, &key()), Fit::Respawn("context files"));
    // A key that is never reused has no context; it stops before it.
    let unwatched = WarmKey { eligible: false, context: None, ..key() };
    assert_eq!(compare(&unwatched, &unwatched), Fit::Respawn("not interactive"));
    // Model, effort and mode switch in place: only what changed is sent.
    let soft = |model: Option<&str>, effort: Option<&str>, mode: Option<&str>| {
        let owned = |v: Option<&str>| v.map(str::to_string);
        Fit::Reconfigure(Change { model: owned(model), effort: owned(effort), mode: owned(mode) })
    };
    let rows: [(WarmKey, Fit); 4] = [
        (WarmKey { model: Some("sonnet".into()), ..key() }, soft(Some("sonnet"), None, None)),
        (WarmKey { effort: Some("high".into()), ..key() }, soft(None, Some("high"), None)),
        (WarmKey { sdk_mode: "plan".into(), ..key() }, soft(None, None, Some("plan"))),
        (
            WarmKey { model: Some("opus".into()), effort: Some("max".into()), sdk_mode: "acceptEdits".into(), ..key() },
            soft(Some("opus"), Some("max"), Some("acceptEdits")),
        ),
    ];
    for (new, fit) in rows {
        assert_eq!(compare(&base, &new), fit);
    }
    let unset = WarmKey { model: None, effort: None, ..key() };
    assert_eq!(compare(&unset, &key()), soft(Some("haiku"), Some("low"), None), "a pick on the CLI default");
}

#[test]
fn spawn_env_change_respawns() {
    fn cmd(changed: Option<&str>, session: &str) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new("probe");
        for name in SPAWN_ENV {
            cmd.env(name, if changed == Some(name) { "other" } else { "v" });
        }
        cmd.env("PUPPETEER_RESUME_SESSION", session);
        cmd
    }
    let base = spawn_env_of(&cmd(None, "s1"));
    assert_eq!(spawn_env_of(&cmd(None, "s2")), base, "the session id is not compared");
    for name in SPAWN_ENV {
        assert_ne!(spawn_env_of(&cmd(Some(name), "s1")), base, "{name}");
    }
    let mut removed = cmd(None, "s1");
    removed.env_remove(crate::runs::compact_window::ENV);
    assert_ne!(spawn_env_of(&removed), base);
    // Settings a live process cannot take: the Stop-hook reminder, the CLI binary.
    assert!(SPAWN_ENV.contains(&crate::runs::verify_on_stop::ENV) && SPAWN_ENV.contains(&"PUPPETEER_CLAUDE_PATH"));
    assert!(SPAWN_ENV.contains(&crate::runs::user_hooks::ENV), "the user's hooks run or not");
    assert!(SPAWN_ENV.contains(&crate::runs::project_trust::ENV), "a process of the other trust mode is never adopted");
    assert!(SPAWN_ENV.contains(&crate::runs::verify_on_stop::SUGGESTIONS_OFF_ENV), "the suggestion switch applies to a warm session's next turn");
    assert!(SPAWN_ENV.contains(&crate::runs::verify_on_stop::NO_BACKGROUND_ENV), "a side chat's process is never adopted by a normal session");
    let resume = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
    let probe = &resume[resume.find("async fn warm_spawn_env(").unwrap()..];
    let probe = &probe[..probe.find("\n}\n").unwrap()];
    for setter in ["apply_claude_path(&mut probe", "verify_on_stop::apply(db, &mut probe", "user_hooks::apply(db, &mut probe", "trust.apply(&mut probe"] {
        assert!(probe.contains(setter), "the probe sets what the spawn sets: {setter}");
    }
}

/// QĐ-11: a resume parks only a session somebody watches, as a start does.
#[test]
fn an_unattended_resume_is_not_eligible() {
    let resume = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
    assert!(resume.contains("let eligible = crate::runs::precompact::is_interactive(is_worker.then_some(\"worker\"), unattended);"));
    // That same value goes into the key and gates the context walk.
    let key_literal = &resume[resume.find("let warm_key = crate::runs::warm_idle::WarmKey {").unwrap()..];
    let key_literal = &key_literal[..key_literal.find("\n    };\n").unwrap()];
    assert!(key_literal.contains("\n        eligible,\n"), "the key takes `eligible`");
    assert!(resume.contains("context_for_key(db.inner(), eligible, &cwd, account_dir)"));
    let unattended = WarmKey { eligible: crate::runs::precompact::is_interactive(None, true), ..key() };
    assert!(!wants_park("claude", &success(), true, false, false, Some(&unattended)));
    assert_eq!(compare(&key(), &unattended), Fit::Respawn("not interactive"));
}

/// Parked, then the next message: the resume leases it, claims the run,
/// adopts it, and the prompt reaches the same process.
#[tokio::test]
async fn a_parked_run_is_resumed_in_place_and_takes_the_prompt() {
    let _serial = serial().await;
    let db = run_db("wi-adopt").await;
    let registry = crate::runs::new_registry();
    let (generation, mut echo) = live(&registry, "wi-adopt").await;
    // The park's final write, while still registered.
    let stdin = registry.lock().await.get_mut("wi-adopt").unwrap().stdin.take().unwrap();
    let write = crate::runs::final_write::FinalWrite {
        status: "done",
        finished_at: "2026-12-10T00:00:00Z".into(),
        output_path: "/tmp/wi-adopt.log".into(),
        guard_at: chrono::Utc::now().to_rfc3339(),
        end_reason: None,
    };
    crate::runs::final_write::first_try(&db, "wi-adopt", &write).await.unwrap();
    park(&registry, "wi-adopt", generation, stdin).await.expect("parked");
    announced(generation);
    assert_eq!(row(&db, "wi-adopt").await, ("done".into(), Some("2026-12-10T00:00:00Z".into())));
    assert!(registry.lock().await.is_empty(), "done everywhere: not registered");
    assert!(is_parked(generation) && is_parked_run("wi-adopt"));
    let err = send_user_message_inner(&db, &registry, message("wi-adopt", "early"), false).await.unwrap_err();
    assert_eq!(err, "run not active", "today's answer for a done run: resume first");

    let lease = lease(&registry, "wi-adopt").await.expect("leased");
    let claim = crate::runs::claim::take(&registry, "wi-adopt").await.expect("claimed, not already active");
    let marked = sqlx::query("UPDATE runs SET finished_at = NULL, status = 'running' WHERE id = ? AND status != 'running'")
        .bind("wi-adopt")
        .execute(&db)
        .await;
    crate::runs::claim::won(marked).unwrap();
    use crate::runs::broker::approver::run_memory;
    let reason = "unknown or unlisted aws command — needs confirmation";
    let shape = run_memory::key_for("aws", &["ec2".to_string(), "describe-instances".to_string()], reason).unwrap();
    run_memory::remember("wi-adopt", shape.clone());
    assert_eq!(try_adopt(&registry, lease, &key(), true).await, Adopt::Adopted(generation));
    assert!(!run_memory::contains("wi-adopt", &shape), "turn two asks as a new process would");
    drop(claim);
    assert_eq!(row(&db, "wi-adopt").await, ("running".into(), None));
    assert_eq!(registry.lock().await.get("wi-adopt").map(|h| h.generation), Some(generation));
    assert!(!is_parked(generation));

    send_user_message_inner(&db, &registry, message("wi-adopt", "second turn"), false).await.unwrap();
    let line = tokio::time::timeout(Duration::from_secs(5), echo.next_line()).await.unwrap().unwrap().unwrap();
    let text = serde_json::from_str::<Value>(&line).unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.starts_with("<current_state>\nToday: ") && text.ends_with("</current_state>\n\nsecond turn"), "{text}");
    // Once per adopt, like a new process' first message; never before a slash command.
    let third = crate::runs::codex_turn_state::prompt_line("wi-adopt", generation, "third", vec![]).await;
    assert_eq!(serde_json::from_str::<Value>(third.trim_end()).unwrap()["text"], "third");
    state().turn_state_due.insert(generation, "/tmp/p1".into());
    assert_eq!(with_turn_state(generation, "/compact").await, None);
    assert!(!take_quiet(generation), "an adopted process' exit is told as usual");
}

/// The drain keeps one `TurnTiming` for the process: turn two after an adopt
/// is not a fresh process.
#[test]
fn turn_two_on_an_adopted_process_is_not_fresh() {
    use crate::runs::turn_timing::{SpawnMarks, TurnTiming};
    let t0 = std::time::Instant::now();
    let at = |ms| t0 + Duration::from_millis(ms);
    let mut timing = TurnTiming::new(SpawnMarks { command_at: t0, spawned_at: at(5), mcp_server_count: Some(0), resumed: false });
    timing.on_event(at(30), &json!({ "type": "stream_event" }));
    assert_eq!(timing.finish(at(40), Some(at(10)), "claude")["fresh_process"], true);
    // Parked, then adopted: the same drain reads turn two.
    timing.on_event(at(150), &json!({ "type": "stream_event" }));
    let record = timing.finish(at(200), Some(at(100)), "claude");
    assert_eq!(record["fresh_process"], false);
    assert_eq!(record["first_token_ms"], 50);
}

#[tokio::test]
async fn idle_expiry_closes_the_process() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, mut echo, token) = parked(&registry, "wi-idle").await;
    expire(generation, token + 1000);
    assert!(is_parked(generation), "another park's deadline leaves it");
    assert!(still_runs(&mut echo).await);
    expire(generation, token);
    assert!(!is_parked(generation));
    assert!(exits(&mut echo).await);
}

#[tokio::test]
async fn a_process_that_ignores_its_closed_input_is_killed() {
    let child = stand_in::idle().stdin(std::process::Stdio::piped()).spawn().unwrap();
    let pid = child.id().unwrap();
    let handles = RunHandles {
        proc: None,
        pgid: None,
        child,
        stdin: None,
        session_id: Arc::new(Mutex::new(None)),
        log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
        broker_run: None,
        ssh_access: None,
        claude_account_id: None,
        codex_account_id: None,
        turn_gate: TurnGate::default(),
        generation: crate::runs::generation::next(),
    };
    tokio::time::timeout(Duration::from_secs(5), close(handles)).await.expect("bounded");
    #[cfg(unix)]
    assert_ne!(unsafe { libc::kill(pid as libc::pid_t, 0) }, 0, "killed and reaped");
    let _ = pid;
}

/// Each trigger of the diagram's `ParkedWarm → Discarding` and
/// `Leased → Discarding` closes the process.
#[tokio::test]
async fn every_trigger_closes_the_parked_process() {
    let _serial = serial().await;
    let db = run_db("wi-db").await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p2', 'p2', '/tmp/p2', 'c')").execute(&db).await.unwrap();
    for (id, project) in [("wi-archive", "p1"), ("wi-trash", "p1"), ("wi-resync", "p1"), ("wi-project", "p2")] {
        sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, ?, 'session', 'done', 'c')")
            .bind(id)
            .bind(project)
            .execute(&db)
            .await
            .unwrap();
    }
    let registry = crate::runs::new_registry();
    let triggers: Vec<(&str, Option<WarmKey>)> = vec![
        ("wi-claim", None),
        ("wi-resync", None),
        ("wi-project", None),
        ("wi-account", None),
        ("wi-archive", None),
        ("wi-trash", None),
        ("wi-engine", None),
        ("wi-lease-drop", None),
        ("wi-rewind", Some(key())),
        ("wi-k-account", Some(WarmKey { claude_account: Some("a2".into()), ..key() })),
        ("wi-k-model", Some(WarmKey { model: None, ..key() })),
        ("wi-k-mode", Some(WarmKey { sdk_mode: "bypassPermissions".into(), ..key() })),
        ("wi-k-effort", Some(WarmKey { effort: None, ..key() })),
        ("wi-k-mcp", Some(WarmKey { mcp: 7, ..key() })),
        ("wi-k-style", Some(WarmKey { reseed: true, ..key() })),
        ("wi-k-cwd", Some(WarmKey { cwd: "/elsewhere".into(), ..key() })),
        ("wi-k-context", Some(WarmKey { context: Some(8), ..key() })),
    ];
    for (run_id, new_key) in triggers {
        let (generation, mut echo, _) = parked(&registry, run_id).await;
        match (run_id, new_key) {
            ("wi-claim", _) => drop(crate::runs::claim::take(&registry, run_id).await.unwrap()),
            ("wi-account", _) => {
                // The same account keeps it; another one closes it.
                use crate::runs::account_switch::{stop_idle, Engine};
                stop_idle(&db, &registry, run_id, Engine::Claude, Some("a1")).await;
                assert!(is_parked(generation), "same account");
                stop_idle(&db, &registry, run_id, Engine::Claude, Some("a2")).await;
            }
            ("wi-resync", _) => {
                // A re-sync that rebuilds the log closes the process; one that keeps the log
                // (nothing new in the transcript) or fails before it does not.
                let cwd: String = sqlx::query_scalar("SELECT path FROM projects WHERE id = 'p1'").fetch_one(&db).await.unwrap();
                let dir = std::env::temp_dir().join(format!("puppeteer-wi-resync-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&dir).unwrap();
                let user = json!({ "type": "user", "cwd": cwd, "message": { "role": "user", "content": "hi" } });
                let reply = json!({ "type": "assistant", "cwd": cwd, "message": { "role": "assistant", "content": [{ "type": "text", "text": "hello" }] } });
                std::fs::write(dir.join("wi-s.jsonl"), format!("{user}\n{reply}\n")).unwrap();
                sqlx::query("UPDATE runs SET session_id = 'wi-s', engine = 'claude' WHERE id = ?").bind(run_id).execute(&db).await.unwrap();
                let stores = crate::commands::run_resync::Stores { claude_dirs: vec![dir.clone()], codex_roots: Vec::new() };
                crate::commands::run_resync::resync(&db, &registry, run_id, &stores).await.unwrap();
                let _ = std::fs::remove_dir_all(&dir);
            }
            ("wi-project", _) => {
                crate::commands::projects::trash_project_inner(&db, &registry, "p2").await.unwrap();
            }
            ("wi-archive", _) => {
                crate::commands::run_archive::archive_tree(&db, &registry, run_id, "2026-12-10T00:00:00Z").await.unwrap();
            }
            ("wi-trash", _) => {
                crate::commands::runs::trash_run_tree(&db, &registry, None, run_id, "2026-12-10T00:00:00Z").await.unwrap();
            }
            ("wi-engine", _) => {
                engine_traffic(generation, &json!({ "type": "_puppeteer_task_output" }));
                engine_traffic(generation, &json!({ "type": "_puppeteer_heartbeat" }));
                assert!(is_parked(generation), "the sidecar's own lines are not engine traffic");
                engine_traffic(generation, &json!({ "type": "system", "subtype": "status", "permissionMode": "plan" }));
                assert!(is_parked(generation), "a status line is no turn");
                engine_traffic(generation, &json!({ "type": "system" }));
            }
            ("wi-lease-drop", _) => drop(lease(&registry, run_id).await.expect("leased")),
            ("wi-rewind", Some(k)) => {
                let lease = lease(&registry, run_id).await.expect("leased");
                assert_eq!(try_adopt(&registry, lease, &k, false).await, Adopt::Respawn);
            }
            (_, Some(k)) => {
                let lease = lease(&registry, run_id).await.expect("leased");
                assert_eq!(try_adopt(&registry, lease, &k, true).await, Adopt::Respawn, "{run_id}");
            }
            _ => unreachable!(),
        }
        assert!(!is_parked(generation), "{run_id}");
        assert!(exits(&mut echo).await, "{run_id} closed");
        assert!(registry.lock().await.is_empty(), "{run_id}: nothing registered");
    }
}

#[tokio::test]
async fn app_quit_kills_every_parked_process() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (g1, mut e1, _) = parked(&registry, "wi-quit-1").await;
    let (g2, mut e2, _) = parked(&registry, "wi-quit-2").await;
    discard_all();
    assert!(!is_parked(g1) && !is_parked(g2));
    assert!(exits(&mut e1).await && exits(&mut e2).await);
}

/// Deleting a Claude account closes the processes parked on it, and only those.
#[tokio::test]
async fn an_account_delete_closes_only_that_accounts_parked_processes() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (g1, mut e1, _) = parked(&registry, "wi-acct-1").await;
    let (g2, mut e2) = live(&registry, "wi-acct-2").await;
    record_spawn(g2, WarmKey { claude_account: Some("a2".into()), ..key() });
    let stdin = registry.lock().await.get_mut("wi-acct-2").unwrap().stdin.take().unwrap();
    park(&registry, "wi-acct-2", g2, stdin).await.expect("parked");

    close_account("a1").await;
    assert!(!is_parked(g1), "the account's process closed");
    assert!(exits(&mut e1).await);
    assert!(is_parked(g2), "another account's process stays");
    assert!(still_runs(&mut e2).await);
    discard_all();
}

/// A discard drops the run's broker registration and ssh dir at once: the
/// next sidecar of the run, wired before the old one exits, keeps its own.
#[tokio::test]
async fn a_discarded_process_leaves_the_next_sidecars_guards() {
    use crate::runs::ssh_access::SshAccessGuard;
    use crate::runs::{BrokerRunCtx, BrokerRunGuard};
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let runs = crate::runs::new_broker_runs();
    let ctx = || BrokerRunCtx { cwd: None, project_id: None, permission_mode: "default".into(), proxy_digest: None, run_secret_digest: None, roots: Vec::new(), ended: None };
    let ssh_dir = std::env::temp_dir().join(format!("puppeteer-wi-guards-{}", uuid::Uuid::new_v4()));
    let (generation, mut echo) = live(&registry, "wi-guards").await;
    let stdin = {
        let mut reg = registry.lock().await;
        let handles = reg.get_mut("wi-guards").unwrap();
        handles.broker_run = Some(BrokerRunGuard::register(runs.clone(), "wi-guards".into(), ctx()));
        handles.ssh_access = Some(SshAccessGuard::of_dir(ssh_dir.clone()));
        handles.stdin.take().unwrap()
    };
    park(&registry, "wi-guards", generation, stdin).await.expect("parked");
    announced(generation);
    discard(&registry, "wi-guards").await;
    // The next spawn wires its own, while the old process is still exiting.
    let _next = BrokerRunGuard::register(runs.clone(), "wi-guards".into(), ctx());
    std::fs::create_dir_all(&ssh_dir).unwrap();
    assert!(exits(&mut echo).await);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(runs.lock().unwrap().contains_key("wi-guards"), "the next sidecar's broker context");
    assert!(ssh_dir.is_dir(), "the next sidecar's ssh dir");
    let _ = std::fs::remove_dir_all(&ssh_dir);
}

/// A parked process' drain ends no turn: a resume that failed after its mark
/// while holding the lease is flipped, and a stale `running` row repaired.
#[tokio::test]
async fn a_parked_drain_is_no_live_turn() {
    use crate::runs::finishing;
    let _serial = serial().await;
    let db = run_db("wi-stale").await;
    let registry = crate::runs::new_registry();
    let (generation, _echo, _) = parked(&registry, "wi-stale").await;
    let _parked_drain = finishing::begin(&registry, "wi-stale", generation).await;
    let lease = lease(&registry, "wi-stale").await.expect("leased");
    assert!(!finishing::drain_alive(&*registry.lock().await, "wi-stale"));
    crate::runs::stale_running::repair(&db, &registry, "wi-stale", None).await.expect("not already active");
    assert_eq!(row(&db, "wi-stale").await.0, "cancelled");
    drop(lease);
    let (live_generation, _live_echo) = live(&registry, "wi-stale-live").await;
    let _live_drain = finishing::begin(&registry, "wi-stale-live", live_generation).await;
    assert!(finishing::drain_alive(&*registry.lock().await, "wi-stale-live"), "a turn's drain still counts");
}

/// A lease waits for the park's `run:done`, so `run:activated` never comes first.
#[tokio::test]
async fn a_lease_waits_for_the_announcement() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, _echo) = live(&registry, "wi-wait").await;
    let stdin = registry.lock().await.get_mut("wi-wait").unwrap().stdin.take().unwrap();
    park(&registry, "wi-wait", generation, stdin).await.unwrap();
    let waiting = tokio::spawn({
        let registry = registry.clone();
        async move { lease(&registry, "wi-wait").await.map(|l| l.generation) }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    announced(generation);
    assert_eq!(waiting.await.unwrap(), Some(generation));
    // Never announced: the lease gives up and the resume spawns.
    let (g2, _e2) = live(&registry, "wi-silent").await;
    let stdin = registry.lock().await.get_mut("wi-silent").unwrap().stdin.take().unwrap();
    park(&registry, "wi-silent", g2, stdin).await.unwrap();
    assert!(lease(&registry, "wi-silent").await.is_none());
    discard(&registry, "wi-silent").await;
}

/// A park only takes an idle entry of its own generation that has no input.
#[tokio::test]
async fn a_park_refuses_a_busy_or_foreign_entry() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, _echo) = live(&registry, "wi-refuse").await;
    let stdin = registry.lock().await.get_mut("wi-refuse").unwrap().stdin.take().unwrap();
    registry.lock().await.get_mut("wi-refuse").unwrap().turn_gate.busy = true;
    let (writer, _reader) = tokio::io::duplex(64);
    let other = SidecarInput::spawn(writer, Box::new(|_| {}));
    assert_eq!(park(&registry, "wi-refuse", generation + 1000, other).await, None, "another generation");
    assert_eq!(park(&registry, "wi-refuse", generation, stdin).await, None, "a turn started");
    assert!(registry.lock().await.contains_key("wi-refuse"), "left registered: the exit tail ends it");
    assert!(!is_parked(generation));
}

/// A parked process' exit writes and emits nothing (the park did), once; the
/// exit of an adopted one is told as usual.
#[tokio::test]
async fn a_parked_exit_leaves_the_row() {
    let _serial = serial().await;
    let db = run_db("wi-quiet").await;
    sqlx::query("UPDATE runs SET status = 'done', finished_at = 'f' WHERE id = 'wi-quiet'").execute(&db).await.unwrap();
    let registry = crate::runs::new_registry();
    // Crash: the process dies by itself while parked.
    let (generation, mut echo) = live(&registry, "wi-quiet").await;
    let pid = registry.lock().await.get("wi-quiet").unwrap().child.id().unwrap();
    let stdin = registry.lock().await.get_mut("wi-quiet").unwrap().stdin.take().unwrap();
    park(&registry, "wi-quiet", generation, stdin).await.unwrap();
    announced(generation);
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
    #[cfg(not(unix))]
    discard(&registry, "wi-quiet").await;
    assert!(exits(&mut echo).await);
    assert!(take_quiet(generation), "the drain's tail stays silent");
    assert!(!take_quiet(generation), "once");
    assert!(!is_parked(generation), "let go");
    assert_eq!(row(&db, "wi-quiet").await, ("done".into(), Some("f".into())));
    // Idle timeout: closed, then the same quiet tail.
    let (g2, mut e2, token) = parked(&registry, "wi-quiet").await;
    expire(g2, token);
    assert!(exits(&mut e2).await);
    assert!(take_quiet(g2));
    assert!(spawned_key(g2).is_none(), "the spawn record ends with the drain");
}

#[tokio::test]
async fn quit_question_ignores_parked_runs() {
    use crate::procs::commands::BgEntry;
    use crate::procs::{ProcKind, ProcState};
    let entry = |run_id: Option<&str>, infra: bool| BgEntry {
        id: run_id.unwrap_or("infra").into(),
        kind: ProcKind::Run,
        state: ProcState::Active,
        label: "Session".into(),
        run_id: run_id.map(Into::into),
        project_id: None,
        project_name: None,
        created_at: String::new(),
        ended_at: None,
        infra,
        processes: Vec::new(),
        cpu: 0.0,
        rss_kb: 0,
    };
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, _echo, _) = parked(&registry, "wi-quit-q").await;
    let kept = crate::procs::quit::user_work(vec![entry(Some("wi-quit-q"), false), entry(Some("wi-live"), false), entry(None, true)]);
    assert_eq!(kept.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["wi-live"]);
    discard(&registry, "wi-quit-q").await;
    assert!(!is_parked(generation));
}

/// A parked process, leased, and offered `new`. `answer`: the sidecar's reply
/// to the line it was sent, if one was sent. The adopt's outcome, the
/// generation and the line the process read (None: nothing in 200 ms).
async fn offered(registry: &RunRegistry, run_id: &str, new: WarmKey, answer: Option<Value>) -> (Adopt, u64, Option<String>, Echo) {
    let (generation, mut echo, _) = parked(registry, run_id).await;
    let lease = lease(registry, run_id).await.expect("leased");
    let sidecar = async {
        let line = tokio::time::timeout(Duration::from_millis(200), echo.next_line()).await.ok().and_then(|l| l.ok().flatten());
        if let (Some(_), Some(answer)) = (&line, &answer) {
            let kind = answer["type"].as_str().unwrap();
            crate::runs::warm_reconfigure::on_reply(generation, kind, answer);
        }
        line
    };
    let (adopted, line) = tokio::join!(try_adopt(registry, lease, &new, true), sidecar);
    (adopted, generation, line, echo)
}

/// A wake turn that starts while a switch waits for its answer: the process
/// is not adopted, even though the switch was applied.
#[tokio::test]
async fn engine_traffic_during_a_switch_respawns() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, mut echo, _) = parked(&registry, "wi-wake").await;
    let lease = lease(&registry, "wi-wake").await.expect("leased");
    let sidecar = async {
        let line = tokio::time::timeout(Duration::from_millis(200), echo.next_line()).await;
        assert!(line.is_ok(), "the switch was asked for");
        engine_traffic(generation, &json!({ "type": "assistant" }));
        let applied = json!({ "type": crate::runs::warm_reconfigure::APPLIED });
        crate::runs::warm_reconfigure::on_reply(generation, crate::runs::warm_reconfigure::APPLIED, &applied);
    };
    let new = WarmKey { model: Some("sonnet".into()), ..key() };
    let (adopted, ()) = tokio::join!(try_adopt(&registry, lease, &new, true), sidecar);
    assert_eq!(adopted, Adopt::Respawn);
    assert!(exits(&mut echo).await, "closed");
    assert!(registry.lock().await.is_empty());
}

/// A Stop that reaches a resume holding a warm lease, after its mark and
/// before the adopt: the warm process takes no turn, closes, and the row stays
/// `cancelled`. Once that claim is gone the next resume starts clean.
#[tokio::test]
async fn a_stop_during_a_warm_adopt_takes_no_turn() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let db = run_db("wi-stop").await;
    let (generation, mut echo, _) = parked(&registry, "wi-stop").await;
    let lease = lease(&registry, "wi-stop").await.expect("leased");
    let claim = crate::runs::claim::take(&registry, "wi-stop").await.expect("claimed");
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'wi-stop'").execute(&db).await.unwrap();
    let marked = sqlx::query("UPDATE runs SET started_at = ?, status = 'running' WHERE id = ? AND status != 'running'")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind("wi-stop")
        .execute(&db)
        .await;
    crate::runs::claim::won(marked).unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    crate::commands::runs::cancel_run_inner(&registry, &db, "wi-stop", true).await.unwrap();
    assert_eq!(try_adopt(&registry, lease, &key(), true).await, Adopt::Cancelled);
    crate::runs::launch_cancel::settle(&db, "wi-stop").await.unwrap();
    assert!(registry.lock().await.is_empty(), "nothing registered");
    assert!(!is_parked(generation));
    assert!(exits(&mut echo).await, "the warm process closed");
    assert_eq!(row(&db, "wi-stop").await.0, "cancelled");
    drop(claim);
    let next = crate::runs::claim::take(&registry, "wi-stop").await.expect("claimable again");
    assert!(!next.cancelled());
}

/// A stopped resume that cannot reuse the warm process (here a rewind) closes
/// it and ends there, rather than spawning a fresh one only to kill it.
#[tokio::test]
async fn a_stopped_resume_that_cannot_adopt_spawns_nothing() {
    use crate::commands::runs::{begin_stop, StopOutcome, StopStart};
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, mut echo, _) = parked(&registry, "wi-stop-rewind").await;
    let lease = lease(&registry, "wi-stop-rewind").await.expect("leased");
    let claim = crate::runs::claim::take(&registry, "wi-stop-rewind").await.expect("claimed");
    assert!(matches!(begin_stop(&registry, "wi-stop-rewind").await, StopStart::Done(StopOutcome::NotLive)));
    assert!(claim.cancelled());
    assert_eq!(try_adopt(&registry, lease, &key(), false).await, Adopt::Cancelled);
    assert!(registry.lock().await.is_empty(), "nothing registered");
    assert!(!is_parked(generation));
    assert!(exits(&mut echo).await, "the warm process closed");
}

fn parse(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

/// An applied switch: adopted with the new settings recorded, and the
/// process told only what changed.
#[tokio::test]
async fn a_soft_change_is_applied_in_place() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let new = WarmKey { model: Some("sonnet".into()), sdk_mode: "plan".into(), ..key() };
    let answer = json!({ "type": "_puppeteer_reconfigured", "model": "sonnet", "permissionMode": "plan" });
    let (adopted, generation, line, mut echo) = offered(&registry, "wi-soft", new.clone(), Some(answer)).await;
    assert_eq!(adopted, Adopt::Adopted(generation));
    let line = parse(&line.expect("a reconfigure line"));
    assert_eq!(line, json!({ "type": "reconfigure", "model": "sonnet", "permissionMode": "plan" }));
    assert_eq!(spawned_key(generation), Some(new), "the next park compares with what runs now");
    assert_eq!(registry.lock().await.get("wi-soft").map(|h| h.generation), Some(generation));
    assert!(still_runs(&mut echo).await);
}

/// The same settings: the prompt goes straight in, nothing else is written.
#[tokio::test]
async fn the_same_config_writes_no_reconfigure() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (adopted, generation, line, _echo) = offered(&registry, "wi-same", key(), None).await;
    assert_eq!(adopted, Adopt::Adopted(generation));
    assert_eq!(line, None);
}

/// A refusal (an effort the model does not take, thinking on or off, an SDK
/// error): the process is closed and the resume spawns with the new settings.
#[tokio::test]
async fn a_refused_reconfigure_respawns() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let new = WarmKey { model: Some("claude-haiku-4-5".into()), effort: Some("high".into()), ..key() };
    let answer = json!({ "type": "_puppeteer_reconfigure_refused", "reason": "effort high is not available on claude-haiku-4-5" });
    let (adopted, generation, line, mut echo) = offered(&registry, "wi-refused", new, Some(answer)).await;
    assert_eq!(adopted, Adopt::Respawn, "spawn fresh");
    assert_eq!(parse(&line.unwrap())["effort"], "high");
    assert!(!is_parked(generation));
    assert!(exits(&mut echo).await, "closed");
    assert!(registry.lock().await.is_empty());
}

/// No answer in time reads as refused; a late one finds nobody.
#[tokio::test]
async fn no_reply_in_time_respawns() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let new = WarmKey { sdk_mode: "acceptEdits".into(), ..key() };
    let (adopted, generation, line, mut echo) = offered(&registry, "wi-silent", new, None).await;
    assert_eq!(adopted, Adopt::Respawn);
    assert!(line.is_some(), "the switch was asked for");
    assert!(!crate::runs::warm_reconfigure::pending(generation));
    crate::runs::warm_reconfigure::on_reply(generation, crate::runs::warm_reconfigure::APPLIED, &json!({}));
    assert!(exits(&mut echo).await, "closed");
    assert!(registry.lock().await.is_empty());
}

/// The mode sent is the resume's resolved mode. The phone's ceiling refuses
/// its picks above it before any launch (`remote::permission_ceiling`).
#[test]
fn the_mode_sent_is_the_resolved_one() {
    let resume = include_str!("../commands/runs/resume.rs");
    assert!(resume.contains("sdk_mode: sdk_permission_mode(&permission_mode).to_string(),"));
    let warm = &resume[resume.find("let warm_key = ").unwrap()..resume.find("if let Some(lease) = warm").unwrap()];
    assert!(!warm.contains("permission_mode_override"), "{warm}");
    for mode in ["bypassPermissions", "dontAsk"] {
        assert!(crate::remote::permission_ceiling::refused(mode), "{mode}");
    }
    assert!(!crate::remote::permission_ceiling::refused("plan"));
}
