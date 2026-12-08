//! AU-37: Codex plan review and the permission mode of a live Codex session.
//!
//! * The Codex sidecar raises an `ExitPlanMode` prompt just before a Plan
//!   turn's `result` (`sidecar-codex/plan-approval.mjs`). The drain normally
//!   closes the session's input at that `result`, which would withdraw the
//!   prompt at once, so it keeps the session open while one is pending
//!   ([`holds_open`]). Approve: the sidecar starts the implementing turn, whose
//!   `result` closes as usual. Keep planning: [`after_answer`] closes the input,
//!   the same end as any turn.
//! * The mode a session runs in is the run's selection in `RunMetaStore`
//!   (composer chip, Controller). Every Codex `prompt` line carries it
//!   ([`selected`], read by `codex_turn_state::prompt_line`, which has no
//!   `AppHandle`), so a chip change reaches a live sidecar on its next turn.
//!   The store is the only writer of the mirror ([`note_selected`]), and a
//!   paired device cannot store a refused mode there (`permission_ceiling`),
//!   nor make its turn apply one the desktop selected (`codex_mode_origin`).
//! * The sidecar reports the mode in force (`_puppeteer_mode_changed`: after an
//!   Approve, or a refused switch); [`on_mode_changed`] puts it in the store and
//!   tells every window (`run:mode_applied`), so a later resume uses it.
//! * A collaboration mode overrides the thread's effort and instructions, so a
//!   resumed thread gets `default` (ending codex's Plan template) only when its
//!   last turn ran in Plan: [`spawned`] says so from the mode each Codex spawn
//!   and each reported switch of the run ran in ([`note_ran`]), kept in memory
//!   (an app restart forgets it, as it does the selection).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::runs::generation::RegistryGen;
use crate::runs::permission::{pending_for, PendingPermission};
use crate::runs::RunRegistry;

/// The app's permission modes; anything else from a sidecar is ignored.
pub const MODES: [&str; 6] = ["default", "acceptEdits", "plan", "auto", "bypassPermissions", "dontAsk"];

const PLAN_TOOL: &str = "ExitPlanMode";

/// Run → the permission mode selected for it (mirror of `RunMetaStore`).
static SELECTED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Run → the mode its latest Codex turn ran in (spawn mode, then each switch).
static RAN: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// A Codex spawn of `run_id` runs in `mode`. True when the run last ran in
/// Plan and this spawn does not: its resumed thread still holds the Plan
/// template (`PUPPETEER_CODEX_RESUMED_FROM_PLAN`).
pub fn spawned(run_id: &str, mode: &str) -> bool {
    let before = RAN.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), mode.to_string());
    before.as_deref() == Some("plan") && mode != "plan"
}

/// A Codex spawn's mode: `PUPPETEER_PERMISSION_MODE`, recorded for the run,
/// and on a `resume` the [`spawned`] flag.
pub fn spawn_env(cmd: &mut tokio::process::Command, run_id: &str, mode: &str, resume: bool) {
    cmd.env("PUPPETEER_PERMISSION_MODE", mode);
    if spawned(run_id, mode) && resume {
        cmd.env("PUPPETEER_CODEX_RESUMED_FROM_PLAN", "1");
    }
}

/// The run's session switched to `mode` (the sidecar reported it).
pub fn note_ran(run_id: &str, mode: &str) {
    RAN.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string(), mode.to_string());
}

/// The run was deleted: drop what is kept for it.
pub fn forget(run_id: &str) {
    SELECTED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
    RAN.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
    crate::runs::codex_mode_origin::forget(run_id);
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

/// Whether a Codex plan review of the spawn `generation` is waiting, so the
/// turn's `result` must leave the session open for its answer.
pub fn holds_open(run_id: &str, generation: u64) -> bool {
    pending_for(run_id)
        .iter()
        .any(|p| p.generation == Some(generation) && is_codex_plan_review(p))
}

/// A permission answer was delivered. Keep planning (`deny`) on a Codex plan
/// review ends the session the drain held open for it, unless something else
/// keeps it busy (a turn, a queued follow-up, a background task, another prompt).
pub async fn after_answer(registry: &RunRegistry, answered: &PendingPermission, decision: &str) {
    let Some(generation) = answered.generation else {
        return;
    };
    if decision != "deny" || !is_codex_plan_review(answered) {
        return;
    }
    let run_id = answered.event.run_id.as_str();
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

/// The sidecar reports the mode now in force: store it as the run's selection
/// (desktop composer + Controller) and tell every window.
pub fn on_mode_changed(app: &AppHandle, run_id: &str, v: &Value) {
    let Some(mode) = applied_mode(v) else {
        return;
    };
    note_ran(run_id, mode);
    if let (Some(store), Some(bus)) = (
        app.try_state::<crate::remote::RunMetaStore>(),
        app.try_state::<crate::remote::RemoteBus>(),
    ) {
        crate::remote::apply_run_meta(app, &store, &bus, run_id, None, None, Some(mode.to_string()));
    }
    let _ = app.emit("run:mode_applied", serde_json::json!({ "run_id": run_id, "mode": mode }));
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
        assert!(!holds_open("cpm-hold", 5), "another spawn's review");
        assert!(take_pending("cpm-hold", "a").is_some());
        assert!(!holds_open("cpm-hold", 4), "answered");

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

    #[test]
    fn a_resume_is_flagged_only_after_the_run_last_ran_in_plan() {
        assert!(!spawned("cpm-ran", "default"), "first spawn");
        assert!(!spawned("cpm-ran", "acceptEdits"), "never in Plan");
        assert!(!spawned("cpm-ran", "plan"), "into Plan");
        assert!(!spawned("cpm-ran", "plan"), "Plan again: collab plan anyway");
        assert!(spawned("cpm-ran", "default"), "out of Plan");
        assert!(!spawned("cpm-ran", "default"), "ended once");
        // A switch reported inside a session counts as where the run last ran.
        assert!(!spawned("cpm-ran2", "plan"));
        note_ran("cpm-ran2", "default");
        assert!(!spawned("cpm-ran2", "default"), "the sidecar already ended Plan");
        note_ran("cpm-ran2", "plan");
        forget("cpm-ran2");
        assert!(!spawned("cpm-ran2", "default"), "deleted run");
        note_selected("cpm-ran2", Some("plan"));
        forget("cpm-ran2");
        assert_eq!(selected("cpm-ran2"), None);

        // The spawn env: the mode always, the flag only on a resume out of Plan.
        let env = |cmd: &tokio::process::Command, key: &str| {
            cmd.as_std().get_envs().find(|(k, _)| *k == key).and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
        };
        let mut start = tokio::process::Command::new("node");
        spawn_env(&mut start, "cpm-env", "plan", false);
        assert_eq!(env(&start, "PUPPETEER_PERMISSION_MODE").as_deref(), Some("plan"));
        let mut resume = tokio::process::Command::new("node");
        spawn_env(&mut resume, "cpm-env", "default", true);
        assert_eq!(env(&resume, "PUPPETEER_PERMISSION_MODE").as_deref(), Some("default"));
        assert_eq!(env(&resume, "PUPPETEER_CODEX_RESUMED_FROM_PLAN").as_deref(), Some("1"));
        let mut again = tokio::process::Command::new("node");
        spawn_env(&mut again, "cpm-env", "default", true);
        assert_eq!(env(&again, "PUPPETEER_CODEX_RESUMED_FROM_PLAN"), None);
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
        let runs = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let inner = &runs[runs.find("pub(crate) async fn respond_permission_inner(").unwrap()..];
        let inner = &inner[..inner.find("\n}\n").unwrap()];
        let answer = "audit_answer(&claimed.event, &payload, origin);\n    codex_plan_mode::after_answer(registry, &claimed, &payload.decision).await;";
        assert!(inner.contains(answer));
        // Both Codex spawns record their mode; only a resume can be flagged.
        let start = &runs[runs.find("pub(crate) async fn start_run_inner(").unwrap()..];
        assert!(start[..start.find("#[tauri::command]").unwrap()].contains("codex_plan_mode::spawn_env(&mut cmd, &payload.run_id, &permission_mode, false);"));
        let resume = &runs[runs.find("pub(crate) async fn resume_run_with(").unwrap()..];
        assert!(resume[..resume.find("\n}\n").unwrap()].contains("codex_plan_mode::spawn_env(&mut cmd, &run_id, &permission_mode, true);"));
        assert!(runs.contains("crate::runs::mcp_blocked::forget_skipped(run_id);\n    codex_plan_mode::forget(run_id);"));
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
            queued.queued.push_back(crate::runs::QueuedPrompt { text: "next".into(), images: vec![], quote_set: None });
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
