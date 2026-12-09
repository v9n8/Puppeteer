//! AU-51: Approve on a Codex plan review switches the run to Manual at once.
//!
//! The sidecar starts the implementing turn in Manual and reports it
//! (`_puppeteer_mode_changed`) only once codex took the turn. Until then the
//! run's selection still said `plan`, so a message sent in that window queued
//! behind the implementing turn and switched the session back to Plan. So the
//! host writes Manual to the selection as soon as the answer is delivered
//! ([`approved`]), and the report that confirms it is not stored again
//! ([`confirms`]): a pick the user made since then stays.
//!
//! AU-54: a marker no report will ever confirm would swallow a later report
//! that happens to say Manual (a refused switch). So none is set when the
//! report came first ([`ran`](crate::runs::codex_plan_mode::ran) already
//! says Manual), and the sidecar's withdraw of the review drops it
//! ([`withdrawn`]), whichever of the two the host handles first.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};

use tauri::{AppHandle, Emitter, Manager};

/// The mode the sidecar implements an approved plan in (`TARGET_MODE` in
/// `sidecar-codex/plan-approval.mjs`).
pub const APPROVED_MODE: &str = "default";

/// Set by the first Codex spawn (`codex_plan_mode::spawn_env`); a Codex plan
/// review only comes from one, so it is there before any Approve. Not in tests.
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Per run, the plan review (request id) in each state. One lock, so an
/// Approve and a withdraw handled at once cannot both miss each other.
#[derive(Default)]
struct Marks {
    /// Approved by the host, until the sidecar reports the mode.
    approved: HashMap<String, String>,
    /// Withdrawn by the sidecar after an answer claimed it, for an
    /// [`approved`] still to run.
    withdrawn: HashMap<String, String>,
}

static MARKS: LazyLock<Mutex<Marks>> = LazyLock::new(|| Mutex::new(Marks::default()));

fn marks() -> std::sync::MutexGuard<'static, Marks> {
    MARKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keep the app handle for [`approved`]'s fan-out (the answer path has none).
pub fn attach(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// The handle [`attach`] kept: the answer path's own emits (`codex_plan_busy`).
pub(crate) fn app() -> Option<&'static AppHandle> {
    APP.get()
}

/// Approve was delivered for `run_id`'s plan review `request_id`: select Manual
/// now, on the desktop composer, the Controller and every window, as the report would.
pub fn approved(run_id: &str, request_id: &str) {
    {
        let mut marks = marks();
        let withdrawn = marks.withdrawn.remove(run_id).as_deref() == Some(request_id);
        let reported = crate::runs::codex_plan_mode::ran(run_id).as_deref() == Some(APPROVED_MODE);
        if !withdrawn && !reported {
            marks.approved.insert(run_id.to_string(), request_id.to_string());
        }
    }
    let mode = Some(APPROVED_MODE.to_string());
    let Some(app) = APP.get() else {
        crate::runs::codex_plan_mode::note_selected(run_id, mode.as_deref());
        return;
    };
    match (app.try_state::<crate::remote::RunMetaStore>(), app.try_state::<crate::remote::RemoteBus>()) {
        (Some(store), Some(bus)) => {
            crate::remote::apply_run_meta(app, &store, &bus, run_id, None, None, mode);
        }
        _ => crate::runs::codex_plan_mode::note_selected(run_id, mode.as_deref()),
    }
    let _ = app.emit("run:mode_applied", serde_json::json!({ "run_id": run_id, "mode": APPROVED_MODE }));
}

/// The sidecar reports `mode`: true when it only confirms the Approve the host
/// already applied. Clears the marker either way.
pub fn confirms(run_id: &str, mode: &str) -> bool {
    marks().approved.remove(run_id).is_some() && mode == APPROVED_MODE
}

/// The sidecar withdrew `request_id` of `run_id` after an answer claimed it:
/// it saw no answer, so it reports nothing for an Approve of it.
pub fn withdrawn(run_id: &str, request_id: &str) {
    let mut marks = marks();
    if marks.approved.get(run_id).map(String::as_str) == Some(request_id) {
        marks.approved.remove(run_id);
    } else {
        marks.withdrawn.insert(run_id.to_string(), request_id.to_string());
    }
}

/// A new spawn or a deleted run: no Approve of an older spawn waits any more.
pub fn reset(run_id: &str) {
    let mut marks = marks();
    marks.approved.remove(run_id);
    marks.withdrawn.remove(run_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::codex_plan_mode::{after_answer, forget, note_ran, note_selected, ran, reported, selected};
    use crate::runs::codex_turn_state::{prompt_line, track};
    use crate::runs::permission::{PendingPermission, PermissionRequestEvent};

    fn answered(run_id: &str, tool: &str, engine: &str) -> PendingPermission {
        PendingPermission {
            event: PermissionRequestEvent {
                run_id: run_id.to_string(),
                request_id: "plan-1".to_string(),
                tool_name: tool.to_string(),
                engine: Some(engine.to_string()),
                ..Default::default()
            },
            requested_at: chrono::Utc::now(),
            generation: Some(0),
        }
    }

    async fn answer(run_id: &str, tool: &str, engine: &str, decision: &str) {
        note_selected(run_id, Some("plan"));
        after_answer(&crate::runs::new_registry(), &answered(run_id, tool, engine), decision).await;
    }

    async fn line_mode(run_id: &str) -> Option<String> {
        let line = prompt_line(run_id, 0, "x", vec![]).await;
        serde_json::from_str::<serde_json::Value>(line.trim_end()).unwrap()["mode"].as_str().map(str::to_string)
    }

    /// AC-1: once Approve is delivered, a message sent before the sidecar's
    /// report carries Manual, not Plan.
    #[tokio::test]
    async fn approve_writes_default_before_the_report() {
        track("au51-a", 0, std::env::temp_dir());
        answer("au51-a", "ExitPlanMode", "codex", "allow").await;
        assert_eq!(selected("au51-a").as_deref(), Some("default"));
        assert_eq!(line_mode("au51-a").await.as_deref(), Some("default"));

        // FR-3: Claude's plan review, a Codex tool prompt and Keep planning select nothing.
        answer("au51-a-claude", "ExitPlanMode", "claude", "allow").await;
        assert_eq!(selected("au51-a-claude").as_deref(), Some("plan"));
        answer("au51-a-bash", "Bash", "codex", "allow").await;
        assert_eq!(selected("au51-a-bash").as_deref(), Some("plan"));
        answer("au51-a-deny", "ExitPlanMode", "codex", "deny").await;
        assert_eq!(selected("au51-a-deny").as_deref(), Some("plan"));
        assert!(reported("au51-a-deny", "default"), "no Approve: the report is stored");
    }

    /// AC-2: a chip pick after Approve is not overwritten by the late report
    /// that confirms the Approve; any other report is stored as before.
    #[tokio::test]
    async fn a_pick_after_approve_survives_the_late_report() {
        track("au51-b", 0, std::env::temp_dir());
        answer("au51-b", "ExitPlanMode", "codex", "allow").await;
        crate::remote::RunMetaStore::default().merge("au51-b", None, None, Some("acceptEdits".into()));
        assert!(!reported("au51-b", "default"), "the report confirms the Approve");
        assert_eq!(selected("au51-b").as_deref(), Some("acceptEdits"));
        assert_eq!(ran("au51-b").as_deref(), Some("default"));
        assert_eq!(line_mode("au51-b").await.as_deref(), Some("acceptEdits"));
        assert!(reported("au51-b", "plan"), "a later report (a refused switch) is stored");

        // A report other than the Approve's mode is stored, and ends the marker.
        answer("au51-b2", "ExitPlanMode", "codex", "allow").await;
        assert!(reported("au51-b2", "plan"));
        assert!(reported("au51-b2", "default"));

        // A deleted run or a new spawn drops the marker.
        answer("au51-b3", "ExitPlanMode", "codex", "allow").await;
        forget("au51-b3");
        assert!(reported("au51-b3", "default"));
        answer("au51-b4", "ExitPlanMode", "codex", "allow").await;
        let db = crate::runs::codex_ran_mode::test_support::db(&[]).await;
        let _attached = crate::runs::codex_ran_mode::test_support::Attached;
        crate::runs::codex_ran_mode::test_support::spawn(&db, "au51-b4", "default", true).await;
        assert!(reported("au51-b4", "default"));
    }

    /// AU-54: the `default` report reached the drain before the Approve's
    /// fan-out ran. Nothing confirms that Approve any more, so a later refused
    /// switch that reports `default` is stored, not swallowed.
    #[tokio::test]
    async fn no_marker_when_the_report_came_first() {
        track("au54-a", 0, std::env::temp_dir());
        note_ran("au54-a", "plan");
        assert!(reported("au54-a", "default"), "the implementing turn's report");
        answer("au54-a", "ExitPlanMode", "codex", "allow").await;
        assert_eq!(selected("au54-a").as_deref(), Some("default"));
        assert!(reported("au54-a", "default"), "a refused switch later reports default");
    }

    /// AU-54: Approve raced a withdrawn plan review: the sidecar found no
    /// waiter and never reports. The withdraw drops the marker whichever of
    /// the two the host handles first; another request's withdraw does not.
    #[tokio::test]
    async fn a_withdrawn_plan_review_drops_the_marker() {
        note_ran("au54-b", "plan");
        answer("au54-b", "ExitPlanMode", "codex", "allow").await;
        withdrawn("au54-b", "plan-1");
        assert!(reported("au54-b", "default"), "answer, then withdraw");

        note_ran("au54-c", "plan");
        withdrawn("au54-c", "plan-1");
        answer("au54-c", "ExitPlanMode", "codex", "allow").await;
        assert_eq!(selected("au54-c").as_deref(), Some("default"), "the pick is still applied");
        assert!(reported("au54-c", "default"), "withdraw, then answer");

        note_ran("au54-d", "plan");
        withdrawn("au54-d", "bash-7");
        answer("au54-d", "ExitPlanMode", "codex", "allow").await;
        withdrawn("au54-d", "bash-8");
        assert!(!reported("au54-d", "default"), "another request's withdraw keeps the marker");

        // A new spawn drops a withdraw nobody answered.
        withdrawn("au54-e", "plan-1");
        reset("au54-e");
        note_ran("au54-e", "plan");
        answer("au54-e", "ExitPlanMode", "codex", "allow").await;
        assert!(!reported("au54-e", "default"));
    }

    /// The fan-out with an app (`apply_run_meta` + `run:mode_applied`) needs a
    /// Wry `AppHandle`, which a unit test has none of, so it is pinned in the
    /// source: the same store write and event the sidecar's report makes
    /// (`codex_plan_mode::on_mode_changed`). Also pins the drain's withdraw hook.
    #[test]
    fn the_fan_out_and_the_withdraw_are_wired() {
        let src = include_str!("codex_plan_approve.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub fn approved(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        for line in [
            "let Some(app) = APP.get() else {",
            "match (app.try_state::<crate::remote::RunMetaStore>(), app.try_state::<crate::remote::RemoteBus>()) {",
            "crate::remote::apply_run_meta(app, &store, &bus, run_id, None, None, mode);",
            "_ => crate::runs::codex_plan_mode::note_selected(run_id, mode.as_deref()),",
            "let _ = app.emit(\"run:mode_applied\", serde_json::json!({ \"run_id\": run_id, \"mode\": APPROVED_MODE }));",
        ] {
            assert!(body.contains(line), "approved() lost: {line}");
        }
        let report = include_str!("codex_plan_mode.rs").replace("\r\n", "\n");
        assert!(report.contains("let _ = app.emit(\"run:mode_applied\", serde_json::json!({ \"run_id\": run_id, \"mode\": mode }));"));
        let drain = include_str!("sidecar/drain_line.rs").replace("\r\n", "\n");
        let cancel = &drain[drain.find("(Some(v), \"_puppeteer_permission_cancelled\") => {").unwrap()..];
        let cancel = &cancel[..cancel.find("(Some(v), \"_puppeteer_permission_request\")").unwrap()];
        assert!(cancel.contains(
            "if !was_pending && engine.as_str() == \"codex\" {\n                                    // Claimed by an answer the sidecar never saw (AU-54).\n                                    crate::runs::codex_plan_approve::withdrawn(&run_id, &request_id);"
        ));
    }

    #[test]
    fn approve_mode_matches_the_sidecar() {
        let sidecar = include_str!("../../../sidecar-codex/plan-approval.mjs");
        assert!(sidecar.contains(&format!("const TARGET_MODE = '{APPROVED_MODE}'")));
    }
}
