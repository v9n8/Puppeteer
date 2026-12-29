//! AU-37: Codex plan review and the permission mode of a live Codex session.
//!
//! * The Codex sidecar raises an `ExitPlanMode` prompt just before a Plan
//!   turn's `result` (`sidecar-codex/plan-approval.mjs`). The drain normally
//!   closes the session's input at that `result`, which would withdraw the
//!   prompt at once, so it keeps the session open while one is pending
//!   ([`holds_open`]). Approve: the sidecar starts the implementing turn, whose
//!   `result` closes as usual; the gate counts it as running from the Approve
//!   (`codex_plan_busy`). Keep planning: [`after_answer`] closes the input,
//!   the same end as any turn.
//! * The mode a session runs in is the run's selection in `RunMetaStore`
//!   (composer chip, Controller). Every Codex `prompt` line carries it
//!   ([`selected`], read by `codex_turn_state::prompt_line`, which has no
//!   `AppHandle`), so a chip change reaches a live sidecar on its next turn.
//!   The store is the only writer of the mirror ([`note_selected`]), and a
//!   paired device cannot store a refused mode there (`permission_ceiling`),
//!   nor make its turn apply one the desktop selected (`codex_mode_origin`).
//! * Approve selects Manual as soon as the answer is delivered
//!   (`codex_plan_approve`), so a message sent before the sidecar's report does
//!   not switch the session back to Plan.
//! * The sidecar reports the mode in force (`_puppeteer_mode_changed`: after an
//!   Approve, or a refused switch); [`on_mode_changed`] hands it to the broker
//!   (`set_broker_mode`: a `gh` write asks unless it is Bypass), puts it in the
//!   store and tells every window (`run:mode_applied`), so a later resume uses
//!   it. A report that only confirms the Approve's Manual is not stored again:
//!   a pick made since then stays ([`reported`]). A prompt line that leaves
//!   Bypass moves the broker before it goes out ([`tighten_broker_before_prompt`]).
//! * A collaboration mode overrides the thread's effort and instructions, so a
//!   resumed thread gets `default` (ending codex's Plan template) only when its
//!   last turn ran in Plan: [`spawned`] says so from the mode the thread last
//!   ran a turn in, kept on the run (`codex_ran_mode`, `runs.codex_ran_mode`)
//!   so an app restart keeps it. [`ran`] is the mode the live session is in.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::db::Db;
use crate::runs::codex_ran_mode;
use crate::runs::generation::RegistryGen;
use crate::runs::permission::{pending_for, PendingPermission};
use crate::runs::RunRegistry;

/// The app's permission modes; anything else from a sidecar is ignored.
pub const MODES: [&str; 6] = ["default", "acceptEdits", "plan", "auto", "bypassPermissions", "dontAsk"];

const PLAN_TOOL: &str = "ExitPlanMode";

/// Run → the permission mode selected for it (mirror of `RunMetaStore`).
static SELECTED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Run → the mode its live Codex session is in (spawn mode, then each switch).
static RAN: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// A Codex spawn of `run_id` runs in `mode` (now the mode in force, [`ran`]).
/// True when its thread last ran a turn in Plan and this spawn does not: the
/// resumed thread still holds the Plan template (`PUPPETEER_CODEX_RESUMED_FROM_PLAN`).
pub fn spawned(run_id: &str, mode: &str) -> bool {
    RAN.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), mode.to_string());
    codex_ran_mode::last(run_id).as_deref() == Some("plan") && mode != "plan"
}

/// A Codex spawn's mode: `PUPPETEER_PERMISSION_MODE`, recorded for the run,
/// and on a `resume` the [`spawned`] flag.
pub async fn spawn_env(cmd: &mut tokio::process::Command, app: &AppHandle, db: &Db, run_id: &str, mode: &str, resume: bool) {
    crate::runs::codex_plan_approve::attach(app);
    spawn_env_with(cmd, db, run_id, mode, resume).await;
}

/// [`spawn_env`] without the app handle. A start runs its first turn in
/// `mode` at once; a resume runs none until a prompt, so it records nothing.
pub async fn spawn_env_with(cmd: &mut tokio::process::Command, db: &Db, run_id: &str, mode: &str, resume: bool) {
    codex_ran_mode::attach(db);
    crate::runs::codex_plan_approve::reset(run_id);
    cmd.env("PUPPETEER_PERMISSION_MODE", mode);
    if resume {
        codex_ran_mode::restore(db, run_id).await;
    }
    if spawned(run_id, mode) && resume {
        cmd.env("PUPPETEER_CODEX_RESUMED_FROM_PLAN", "1");
    }
    if !resume {
        codex_ran_mode::record(run_id, mode).await;
    }
}

/// The run's session switched to `mode` (the sidecar reported it).
pub fn note_ran(run_id: &str, mode: &str) {
    RAN.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), mode.to_string());
    codex_ran_mode::note(run_id, mode);
}

/// The run was deleted: drop what is kept for it.
pub fn forget(run_id: &str) {
    SELECTED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
    RAN.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
    crate::runs::codex_mode_origin::forget(run_id);
    crate::runs::codex_plan_approve::reset(run_id);
    codex_ran_mode::forget(run_id);
    crate::runs::plan_review_mark::forget(run_id);
}

/// The mode `run_id`'s latest Codex turn ran in, if known.
pub fn ran(run_id: &str) -> Option<String> {
    RAN.lock().unwrap_or_else(|e| e.into_inner()).get(run_id).cloned()
}

/// `RunMetaStore::merge` stored `mode` (None: none selected yet) for `run_id`.
pub fn note_selected(run_id: &str, mode: Option<&str>) {
    let mut map = SELECTED.lock().unwrap_or_else(|e| e.into_inner());
    match mode {
        Some(m) => map.insert(run_id.to_string(), m.to_string()),
        None => map.remove(run_id),
    };
}

/// The permission mode selected for `run_id`, if any.
pub fn selected(run_id: &str) -> Option<String> {
    SELECTED.lock().unwrap_or_else(|e| e.into_inner()).get(run_id).cloned()
}

fn is_codex_plan_review(p: &PendingPermission) -> bool {
    p.event.tool_name == PLAN_TOOL && p.event.engine.as_deref() == Some("codex")
}

/// The request id of the Codex plan review of the spawn `generation` that is
/// waiting, if any.
pub fn held_review(run_id: &str, generation: u64) -> Option<String> {
    pending_for(run_id)
        .into_iter()
        .find(|p| p.generation == Some(generation) && is_codex_plan_review(p))
        .map(|p| p.event.request_id)
}

/// Whether a Codex plan review of the spawn `generation` is waiting, so the
/// turn's `result` must leave the session open for its answer.
pub fn holds_open(run_id: &str, generation: u64) -> bool {
    held_review(run_id, generation).is_some()
}

/// A permission answer was delivered. Approve (`allow`) on a Codex plan review
/// counts as a running turn ([`codex_plan_busy::approved`](crate::runs::codex_plan_busy::approved))
/// and selects Manual at once ([`codex_plan_approve::approved`](crate::runs::codex_plan_approve::approved)).
/// Keep planning (`deny`) ends the session the drain held open for it, unless something
/// else keeps it busy (a turn, a queued follow-up, a background task, another prompt).
pub async fn after_answer(registry: &RunRegistry, answered: &PendingPermission, decision: &str) {
    let Some(generation) = answered.generation else {
        return;
    };
    if !is_codex_plan_review(answered) {
        return;
    }
    let run_id = answered.event.run_id.as_str();
    if decision == "allow" {
        // The implementing turn runs from now: a message sent before its first
        // event waits for it instead of going out as a turn of its own (RV-09).
        crate::runs::codex_plan_busy::approved(registry, run_id, generation, &answered.event.request_id).await;
        // The sidecar implements the plan in Manual: select it now, so a message
        // sent before its report does not switch the session back to Plan (AU-51).
        crate::runs::codex_plan_approve::approved(run_id, &answered.event.request_id);
        return;
    }
    if decision != "deny" {
        return;
    }
    if pending_for(run_id).iter().any(|p| p.generation == Some(generation)) {
        return;
    }
    let mut reg = registry.lock().await;
    if let Some(h) = reg.own_mut(run_id, generation) {
        let gate = &h.turn_gate;
        if !gate.busy && gate.queued.is_empty() && gate.bg_tasks.is_empty() {
            h.stdin.take();
        }
    }
}

/// The mode of a `_puppeteer_mode_changed` line, when it is one of the app's.
pub fn applied_mode(v: &Value) -> Option<&str> {
    v.get("mode").and_then(Value::as_str).filter(|m| MODES.contains(m))
}

/// The sidecar reports `mode` in force for `run_id`: note it, and say whether
/// the run's selection needs it. Not when it only confirms the Approve the host
/// already selected: a pick made since then is newer and stays.
pub(crate) fn reported(run_id: &str, mode: &str) -> bool {
    note_ran(run_id, mode);
    !crate::runs::codex_plan_approve::confirms(run_id, mode)
}

/// The sidecar reports the mode now in force: store it as the run's selection
/// (desktop composer + Controller) and tell every window.
pub fn on_mode_changed(app: &AppHandle, run_id: &str, v: &Value) {
    let Some(mode) = applied_mode(v) else {
        return;
    };
    // The broker gates `gh` writes by the mode in force, the confirming report included.
    if let Some(runs) = app.try_state::<crate::runs::BrokerRuns>() {
        crate::runs::set_broker_mode(runs.inner(), run_id, mode);
    }
    if !reported(run_id, mode) {
        return;
    }
    if let (Some(store), Some(bus)) = (
        app.try_state::<crate::remote::RunMetaStore>(),
        app.try_state::<crate::remote::RemoteBus>(),
    ) {
        crate::remote::apply_run_meta(app, &store, &bus, run_id, None, None, Some(mode.to_string()));
    }
    let _ = app.emit("run:mode_applied", serde_json::json!({ "run_id": run_id, "mode": mode }));
}

/// The mode a Codex prompt line switches to, when it is not Bypass.
fn leaves_bypass(line: &str) -> Option<String> {
    let v: Value = serde_json::from_str(line.trim_end()).ok()?;
    applied_mode(&v).filter(|m| *m != "bypassPermissions").map(str::to_string)
}

/// Before a prompt line goes out: a line that switches the session to any mode
/// but Bypass puts the broker in that mode now. Codex asks nothing for
/// `puppeteer_github`, and the report [`on_mode_changed`] waits for is not
/// ordered with the turn's first `gh` call (none at all when `turn/start` times
/// out). Asking more is the safe side: a refused or failed switch reports the
/// old mode back. Into Bypass still waits for the report.
fn tighten_broker(runs: &crate::runs::BrokerRuns, run_id: &str, line: &str) {
    if let Some(mode) = leaves_bypass(line) {
        crate::runs::set_broker_mode(runs, run_id, &mode);
    }
}

/// [`tighten_broker`] for the run's live session, at both places that write a prompt line.
pub(crate) async fn tighten_broker_before_prompt(registry: &RunRegistry, run_id: &str, line: &str) {
    let reg = registry.lock().await;
    if let Some(guard) = reg.get(run_id).and_then(|h| h.broker_run.as_ref()) {
        tighten_broker(&guard.runs, run_id, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::permission::{take_pending, track_pending, PermissionRequestEvent};

    fn request(run_id: &str, request_id: &str, tool: &str, engine: &str) -> PermissionRequestEvent {
        PermissionRequestEvent {
            run_id: run_id.to_string(),
            request_id: request_id.to_string(),
            tool_name: tool.to_string(),
            engine: Some(engine.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_pending_codex_plan_review_of_the_same_spawn_holds_the_session() {
        track_pending(request("cpm-hold", "a", "ExitPlanMode", "codex"), Some(4));
        assert!(holds_open("cpm-hold", 4));
        assert_eq!(held_review("cpm-hold", 4).as_deref(), Some("a"));
        assert!(!holds_open("cpm-hold", 5), "another spawn's review");
        assert_eq!(held_review("cpm-hold", 5), None);
        assert!(take_pending("cpm-hold", "a").is_some());
        assert!(!holds_open("cpm-hold", 4), "answered");
        assert_eq!(held_review("cpm-hold", 4), None);

        track_pending(request("cpm-claude", "b", "ExitPlanMode", "claude"), Some(4));
        assert!(!holds_open("cpm-claude", 4), "Claude's plan review never holds a session");
        track_pending(request("cpm-bash", "c", "Bash", "codex"), Some(4));
        assert!(!holds_open("cpm-bash", 4), "a tool prompt waits inside its turn");
    }

    #[test]
    fn the_mirror_follows_the_store_and_whitelists_reported_modes() {
        assert_eq!(selected("cpm-sel"), None);
        note_selected("cpm-sel", Some("plan"));
        assert_eq!(selected("cpm-sel").as_deref(), Some("plan"));
        note_selected("cpm-sel", None);
        assert_eq!(selected("cpm-sel"), None);

        // The store is the writer: a blank patch leaves the selection as it is.
        let store = crate::remote::RunMetaStore::default();
        store.merge("cpm-store", None, None, Some("acceptEdits".into()));
        assert_eq!(selected("cpm-store").as_deref(), Some("acceptEdits"));
        store.merge("cpm-store", Some("codex".into()), None, None);
        assert_eq!(selected("cpm-store").as_deref(), Some("acceptEdits"));

        assert_eq!(applied_mode(&serde_json::json!({ "mode": "default" })), Some("default"));
        assert_eq!(applied_mode(&serde_json::json!({ "mode": "rootAccess" })), None);
        assert_eq!(applied_mode(&serde_json::json!({})), None);
    }

    /// The flag follows the mode the thread last ran a turn in: a resume that
    /// runs no turn keeps it (AU-51), a turn or a reported switch moves it.
    #[tokio::test]
    async fn a_resume_is_flagged_only_after_the_run_last_ran_in_plan() {
        use crate::runs::codex_ran_mode::test_support::{db, spawn, Attached};
        let db = db(&["cpm-ran", "cpm-ran2"]).await;
        let _attached = Attached;
        let flag = || Some("1".to_string());
        assert_eq!(spawn(&db, "cpm-ran", "default", false).await, (Some("default".into()), None), "first spawn");
        assert_eq!(spawn(&db, "cpm-ran", "acceptEdits", true).await.1, None, "never in Plan");
        note_ran("cpm-ran", "plan");
        assert_eq!(spawn(&db, "cpm-ran", "plan", true).await.1, None, "Plan again: collab plan anyway");
        assert_eq!(spawn(&db, "cpm-ran", "default", true).await, (Some("default".into()), flag()), "out of Plan");
        assert_eq!(spawn(&db, "cpm-ran", "default", true).await.1, flag(), "no turn ran: still in Plan");
        note_ran("cpm-ran", "default");
        assert_eq!(spawn(&db, "cpm-ran", "default", true).await.1, None, "the sidecar already ended Plan");
        assert_eq!(ran("cpm-ran").as_deref(), Some("default"));

        // A start out of a Plan run's thread is a fresh thread: never flagged.
        assert_eq!(spawn(&db, "cpm-ran2", "plan", false).await.1, None);
        assert_eq!(spawn(&db, "cpm-ran2", "default", false).await.1, None);
        note_selected("cpm-ran2", Some("plan"));
        forget("cpm-ran2");
        assert_eq!((selected("cpm-ran2"), ran("cpm-ran2")), (None, None), "deleted run");
    }

    /// A prompt line that leaves Bypass moves the broker before it goes out;
    /// one into Bypass, with no mode, or not one of the app's, does not.
    #[test]
    fn a_prompt_line_leaving_bypass_tightens_the_broker_at_once() {
        use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard};
        let runs = new_broker_runs();
        let ctx = BrokerRunCtx { permission_mode: "bypassPermissions".into(), ..Default::default() };
        let _guard = BrokerRunGuard::register(runs.clone(), "cpm-tighten".into(), ctx);
        let mode = || runs.lock().unwrap()["cpm-tighten"].permission_mode.clone();
        let line = |m: &str| format!("{}\n", serde_json::json!({ "type": "prompt", "text": "x", "images": [], "mode": m }));
        for kept in [line("bypassPermissions"), line("yolo"), "{\"type\":\"prompt\",\"text\":\"x\"}\n".into(), "not json\n".into()] {
            tighten_broker(&runs, "cpm-tighten", &kept);
            assert_eq!(mode(), "bypassPermissions", "{kept}");
        }
        for to in ["auto", "default", "acceptEdits", "plan", "dontAsk"] {
            crate::runs::set_broker_mode(&runs, "cpm-tighten", "bypassPermissions");
            tighten_broker(&runs, "cpm-tighten", &line(to));
            assert_eq!(mode(), to);
        }
        // Into Bypass waits for the sidecar's report.
        tighten_broker(&runs, "cpm-tighten", &line("bypassPermissions"));
        assert_eq!(mode(), "dontAsk");
        tighten_broker(&runs, "cpm-gone", &line("auto"));
        assert!(!runs.lock().unwrap().contains_key("cpm-gone"), "an ended run is not re-added");
    }

    /// Both prompt-line writes tighten the broker before the line reaches the sidecar.
    #[test]
    fn both_prompt_writes_tighten_the_broker_first() {
        let send = include_str!("../commands/runs/send.rs").replace("\r\n", "\n");
        let send = &send[send.find("pub(crate) async fn send_prompt(").unwrap()..];
        let tighten = send.find("crate::runs::codex_plan_mode::tighten_broker_before_prompt(registry, run_id, &send_line).await;").unwrap();
        assert!(tighten < send.find("write_run_stdin(registry, run_id, &send_line, FOLLOW_UP_REFUSED)").unwrap());
        let queued = include_str!("queued_turn.rs").replace("\r\n", "\n");
        let queued = &queued[queued.find("async fn hand_over(").unwrap()..];
        let tighten = queued.find("crate::runs::codex_plan_mode::tighten_broker_before_prompt(registry, run_id, &line).await;").unwrap();
        assert!(tighten < queued.find("input.send(line).await?").unwrap());
    }

    /// A tracked Codex spawn's prompt line carries the selected mode; a
    /// Claude run's (never tracked) line stays as it was.
    #[tokio::test]
    async fn a_codex_prompt_line_carries_the_selected_mode() {
        use crate::runs::codex_turn_state::{prompt_line, track};
        let parse = |l: String| serde_json::from_str::<Value>(l.trim_end()).unwrap();
        track("cpm-line", 2, std::env::temp_dir());
        assert!(parse(prompt_line("cpm-line", 2, "x", vec![]).await).get("mode").is_none());
        note_selected("cpm-line", Some("acceptEdits"));
        assert_eq!(parse(prompt_line("cpm-line", 2, "x", vec![]).await)["mode"], "acceptEdits");
        note_selected("cpm-claude-line", Some("plan"));
        assert!(parse(prompt_line("cpm-claude-line", 2, "x", vec![]).await).get("mode").is_none());
    }

    /// The drain and the answer path need an `AppHandle`, so their wiring is
    /// checked in the source: a held review keeps the `result` from closing the
    /// input, the mode report is handled, and every answer (desktop, Controller)
    /// goes through [`after_answer`].
    #[test]
    fn the_drain_and_the_answer_path_are_wired() {
        let drain = concat!(include_str!("sidecar.rs"), include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n");
        assert!(drain.contains("result_should_close_stdin(v, live_bg_tasks, user_turn_ended_once)\n                                            && !super::codex_plan_mode::holds_open(&run_id, generation));"));
        assert!(drain.contains("(Some(v), \"_puppeteer_mode_changed\") => super::codex_plan_mode::on_mode_changed(&app, &run_id, v),"));
        // Every mode report reaches the broker, before the confirming one returns early.
        let own = include_str!("codex_plan_mode.rs").replace("\r\n", "\n");
        let changed = &own[own.find("pub fn on_mode_changed(").unwrap()..];
        let to_broker = changed.find("crate::runs::set_broker_mode(runs.inner(), run_id, mode);").unwrap();
        assert!(to_broker < changed.find("if !reported(run_id, mode) {").unwrap());
        let runs = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs/trash_ops.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let inner = &runs[runs.find("pub(crate) async fn respond_permission_inner(").unwrap()..];
        let inner = &inner[..inner.find("\n}\n").unwrap()];
        let answer = "audit_answer(&claimed.event, &payload, origin);\n    codex_plan_mode::after_answer(registry, &claimed, &payload.decision).await;";
        assert!(inner.contains(answer));
        // Both Codex spawns record their mode; only a resume can be flagged.
        let start = &runs[runs.find("pub(crate) async fn start_run_inner(").unwrap()..];
        assert!(start[..start.find("#[tauri::command]").unwrap()].contains("codex_plan_mode::spawn_env(&mut cmd, &app, db, &payload.run_id, &permission_mode, false).await;"));
        let resume = &runs[runs.find("pub(crate) async fn resume_run_with(").unwrap()..];
        assert!(resume[..resume.find("\n}\n").unwrap()].contains("codex_plan_mode::spawn_env(&mut cmd, &app, db.inner(), &run_id, &permission_mode, true).await;"));
        assert!(runs.contains("crate::runs::mcp_blocked::forget_skipped(run_id);\n    codex_plan_mode::forget(run_id);"));
        // Every turn the host starts records the mode it runs in (AU-51).
        let turn = include_str!("codex_turn_state.rs").replace("\r\n", "\n");
        let line = &turn[turn.find("pub async fn prompt_line(").unwrap()..];
        assert!(line[..line.find("\n}\n").unwrap()].contains("crate::runs::codex_ran_mode::record(run_id, &m).await;"));
    }

    #[cfg(unix)]
    mod answers {
        use super::*;
        use crate::runs::bg_tasks::stop_tests::insert_live;
        use crate::runs::TurnGate;

        async fn input_open(registry: &RunRegistry, run_id: &str) -> bool {
            registry.lock().await.get(run_id).is_some_and(|h| h.stdin.is_some())
        }

        fn answered(run_id: &str, tool: &str, engine: &str, generation: u64) -> PendingPermission {
            PendingPermission {
                event: request(run_id, "plan-1", tool, engine),
                requested_at: chrono::Utc::now(),
                generation: Some(generation),
            }
        }

        /// Keep planning on an idle session held open for the review ends it.
        #[tokio::test]
        async fn keep_planning_closes_the_held_session() {
            let registry = crate::runs::new_registry();
            let _live = insert_live(&registry, "cpm-deny", TurnGate::default()).await;
            after_answer(&registry, &answered("cpm-deny", "ExitPlanMode", "codex", 0), "deny").await;
            assert!(!input_open(&registry, "cpm-deny").await);
        }

        /// Approve (the sidecar starts the turn), a busy or queued session, a
        /// Claude review, another spawn: the input stays open.
        #[tokio::test]
        async fn anything_else_leaves_the_session_open() {
            let registry = crate::runs::new_registry();
            let _a = insert_live(&registry, "cpm-allow", TurnGate::default()).await;
            after_answer(&registry, &answered("cpm-allow", "ExitPlanMode", "codex", 0), "allow").await;
            assert!(input_open(&registry, "cpm-allow").await);

            let _b = insert_live(&registry, "cpm-busy", TurnGate { busy: true, ..Default::default() }).await;
            after_answer(&registry, &answered("cpm-busy", "ExitPlanMode", "codex", 0), "deny").await;
            assert!(input_open(&registry, "cpm-busy").await);

            let mut queued = TurnGate::default();
            queued.queued.push_back(crate::runs::QueuedPrompt { text: "next".into(), images: vec![], quote_set: None, sender: None });
            let _c = insert_live(&registry, "cpm-queued", queued).await;
            after_answer(&registry, &answered("cpm-queued", "ExitPlanMode", "codex", 0), "deny").await;
            assert!(input_open(&registry, "cpm-queued").await);

            let _d = insert_live(&registry, "cpm-claude-deny", TurnGate::default()).await;
            after_answer(&registry, &answered("cpm-claude-deny", "ExitPlanMode", "claude", 0), "deny").await;
            assert!(input_open(&registry, "cpm-claude-deny").await);

            let _e = insert_live(&registry, "cpm-old", TurnGate::default()).await;
            after_answer(&registry, &answered("cpm-old", "ExitPlanMode", "codex", 9), "deny").await;
            assert!(input_open(&registry, "cpm-old").await);

            let _f = insert_live(&registry, "cpm-other", TurnGate::default()).await;
            track_pending(request("cpm-other", "bash-1", "Bash", "codex"), Some(0));
            after_answer(&registry, &answered("cpm-other", "ExitPlanMode", "codex", 0), "deny").await;
            assert!(input_open(&registry, "cpm-other").await);
        }
    }
}
