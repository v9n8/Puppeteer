//! AU-51: Approve on a Codex plan review switches the run to Manual at once.
//!
//! The sidecar starts the implementing turn in Manual and reports it
//! (`_puppeteer_mode_changed`) only once codex took the turn. Until then the
//! run's selection still said `plan`, so a message sent in that window queued
//! behind the implementing turn and switched the session back to Plan. So the
//! host writes Manual to the selection as soon as the answer is delivered
//! ([`approved`]), and the report that confirms it is not stored again
//! ([`confirms`]): a pick the user made since then stays.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};

use tauri::{AppHandle, Emitter, Manager};

/// The mode the sidecar implements an approved plan in (`TARGET_MODE` in
/// `sidecar-codex/plan-approval.mjs`).
pub const APPROVED_MODE: &str = "default";

/// Set by the first Codex spawn (`codex_plan_mode::spawn_env`); a Codex plan
/// review only comes from one, so it is there before any Approve. Not in tests.
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Run → the mode the host applied for its Approve, until the sidecar reports it.
static PRE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn pre() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    PRE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keep the app handle for [`approved`]'s fan-out (the answer path has none).
pub fn attach(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// Approve was delivered for `run_id`'s plan review: select Manual now, on the
/// desktop composer, the Controller and every window, as the report would.
pub fn approved(run_id: &str) {
    pre().insert(run_id.to_string(), APPROVED_MODE.to_string());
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
    pre().remove(run_id).as_deref() == Some(mode)
}

/// A new spawn or a deleted run: no Approve of an older spawn waits any more.
pub fn reset(run_id: &str) {
    pre().remove(run_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::codex_plan_mode::{after_answer, forget, note_selected, ran, reported, selected};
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

    #[test]
    fn approve_mode_matches_the_sidecar() {
        let sidecar = include_str!("../../../sidecar-codex/plan-approval.mjs");
        assert!(sidecar.contains(&format!("const TARGET_MODE = '{APPROVED_MODE}'")));
    }
}
