//! Approver abstraction for the broker (GĐ2 + GĐ3).
//!
//! When policy returns `Ask`, the socket handler consults an injectable
//! `Approver`. GĐ2 shipped the trait plus fail-closed / test implementations;
//! GĐ3 adds `ModalApprover`, which bridges an `Ask` to the existing permission
//! modal WITHOUT touching the broker core (that is why `start_broker` takes
//! `Arc<dyn Approver>`).
//!
//! The trait is async (GĐ3): `ModalApprover` must `await` a oneshot resolved by
//! `respond_permission`. The GĐ2 fail-closed / test impls are trivially async.

use std::sync::Arc;

use async_trait::async_trait;

use super::{ApproverResolver, BrokerRequest};
use crate::runs::permission::{BrokerPrompt, PermissionRequestEvent};
use crate::runs::generation::RegistryGen;
use crate::runs::{BrokerApprovals, BrokerRuns};
use tauri::{AppHandle, Emitter};

mod reason;
pub mod run_memory;

/// Decides whether an `Ask` request should proceed. Must be `Send + Sync` so it
/// can be shared across the accept loop's spawned tasks via `Arc`.
#[async_trait]
pub trait Approver: Send + Sync {
    /// Return `true` to allow the asked operation, `false` to deny it.
    async fn approve(&self, req: &BrokerRequest, reason: &str) -> bool;
}

/// GĐ2 default: deny every `Ask` (fail-closed). Used when no modal is wired.
#[allow(dead_code)] // default approver, selected once the broker is wired (GĐ3)
pub struct DenyAllApprover;

#[async_trait]
impl Approver for DenyAllApprover {
    async fn approve(&self, _req: &BrokerRequest, _reason: &str) -> bool {
        false
    }
}

/// Test-only fixed-decision approver, used to exercise both branches of the
/// socket round-trip.
#[allow(dead_code)]
pub struct FixedApprover(pub bool);

#[async_trait]
impl Approver for FixedApprover {
    async fn approve(&self, _req: &BrokerRequest, _reason: &str) -> bool {
        self.0
    }
}

/// Approves every `Ask` of a run the user started in Bypass permissions, which
/// promises no prompts. Policy `Deny`s (printing a token, changing auth) never
/// reach an approver, so they still hold.
pub struct BypassApprover;

#[async_trait]
impl Approver for BypassApprover {
    async fn approve(&self, req: &BrokerRequest, _reason: &str) -> bool {
        // No person saw the prompt: an unknown terraform provider it named is
        // not trusted from now on.
        req.exec.tf_pending.mark_unattended();
        true
    }
}

fn asks_skipped(permission_mode: &str) -> bool {
    permission_mode == "bypassPermissions"
}

/// GĐ3 modal approver: on `Ask`, emit the existing `PermissionRequestEvent` to
/// the frontend and await the user's decision. The decision arrives back through
/// the unchanged `respond_permission` command, which resolves the oneshot we
/// register in `BrokerApprovals` (keyed by a fresh `request_id`).
///
/// Reuses the modal end-to-end: same event topic, same payload shape, same
/// frontend handler. No new command / modal is introduced.
pub struct ModalApprover {
    app: AppHandle,
    run_id: String,
    approvals: BrokerApprovals,
    /// Project path, surfaced as the request's `cwd` for the modal.
    cwd: Option<String>,
}

impl ModalApprover {
    pub fn new(
        app: AppHandle,
        run_id: String,
        approvals: BrokerApprovals,
        cwd: Option<String>,
    ) -> Self {
        Self { app, run_id, approvals, cwd }
    }
}

#[async_trait]
impl Approver for ModalApprover {
    async fn approve(&self, req: &BrokerRequest, reason: &str) -> bool {
        let request_id = uuid::Uuid::new_v4().to_string();
        let key = run_memory::key_for(&req.tool, &req.argv, reason);
        let mut evt = prompt_event(&self.run_id, &request_id, self.cwd.clone(), req, reason, key.is_some());
        // Same shape already allowed for this run: no prompt, but still audited.
        if key.as_ref().is_some_and(|k| run_memory::contains(&self.run_id, k)) {
            super::audit::tool_decision(&evt, "allow", super::audit::Origin::RunMemory);
            return true;
        }
        // Every lookup that awaits runs here, before step 1: once the approval
        // is registered, nothing awaits until `_guard` owns its cleanup, so a
        // dropped future cannot leave it behind.
        use tauri::Manager;
        let generation = match self.app.try_state::<crate::runs::RunRegistry>() {
            Some(reg) => reg.lock().await.generation_of(&self.run_id),
            None => None,
        };
        // A side chat's prompt notifies as its main session (and stays off the phone).
        if let Some(db) = self.app.try_state::<crate::db::Db>() {
            evt.side_of_run_id = crate::runs::side_of::main_of_side(&db, &self.run_id).await;
        }
        let (tx, rx) = tokio::sync::oneshot::channel::<run_memory::BrokerAnswer>();

        // 1. Register the pending approval so respond_permission can resolve it.
        {
            let mut pending = self.approvals.lock().await;
            pending.insert(request_id.clone(), tx);
        }

        // 2. Emit the SAME event the sidecar permission flow uses, so the same
        //    modal renders it; `broker` adds what it needs to name the action.
        let topic = format!("run:permission_request:{}", self.run_id);
        // Track it like a sidecar request: the emit is lost when no webview
        // listener is attached yet, and a (re)attached listener recovers it from
        // the pending store instead of the prompt never showing up. It also puts
        // the prompt under the run watchdog's "still waiting" reminders.
        // Stamped with the run's live sidecar (read before step 1), so an older
        // one's drain ending does not withdraw it.
        crate::runs::permission::track_pending(evt.clone(), generation);
        // From here on, however this future ends — answered, expired, or DROPPED
        // because the shim hung up (e.g. its Bash call timed out) — the prompt is
        // withdrawn everywhere. Never leave a prompt nobody can act on.
        let _guard = PendingPromptGuard {
            app: self.app.clone(),
            run_id: self.run_id.clone(),
            request_id: request_id.clone(),
            approvals: self.approvals.clone(),
        };
        // A paired phone may answer it too (full-trust model, once only): put it
        // on the bus like a sidecar prompt.
        publish_remote(
            &self.app,
            crate::remote::RemoteRunEvent::PermissionRequest {
                run_id: self.run_id.clone(),
                request_id: request_id.clone(),
                tool: evt.tool_name.clone(),
                input: evt.tool_input.clone(),
                cwd: evt.cwd.clone(),
                once_only: true,
            },
        );
        if self.app.emit(&topic, evt).is_err() {
            // Emit failed → fail-closed deny (the guard cleans up).
            return false;
        }

        // 3. Await the user's decision — with no deadline. The prompt stays
        //    visible (the run watchdog re-alerts the user while it waits) until
        //    the user answers, the run ends (sender dropped → deny), or the shim
        //    disconnects (the broker drops this future; the guard withdraws the
        //    prompt). The shim's own lifetime is bounded by its caller (e.g. the
        //    Bash tool timeout), so nothing waits forever unseen.
        let answer = rx.await.unwrap_or_default();
        if answer.allow && answer.for_run {
            if let Some(key) = key {
                run_memory::remember(&self.run_id, key);
            }
        }
        answer.allow
    }
}

/// The permission event for a broker `Ask`. A broker prompt is once-only: there
/// is no standing Always for a credential use.
fn prompt_event(
    run_id: &str,
    request_id: &str,
    cwd: Option<String>,
    req: &BrokerRequest,
    reason: &str,
    allow_for_run: bool,
) -> PermissionRequestEvent {
    let cmd_display = format!("{} {}", req.tool, req.argv.join(" "));
    PermissionRequestEvent {
        run_id: run_id.to_string(),
        request_id: request_id.to_string(),
        tool_name: req.tool.clone(),
        tool_input: serde_json::json!({ "command": cmd_display.trim() }),
        cwd,
        description: Some(reason.to_string()),
        once_only: true,
        requested_at: Some(chrono::Utc::now()),
        broker: Some(BrokerPrompt {
            argv: req.argv.clone(),
            reason: reason::reason_parts(reason, &req.argv),
            allow_for_run,
        }),
        ..Default::default()
    }
}

/// Tap an event to a paired Controller; a no-op with Remote Control off.
fn publish_remote(app: &AppHandle, ev: crate::remote::RemoteRunEvent) {
    use tauri::Manager;
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(ev);
    }
}

/// Withdraws a broker prompt when its `approve` future ends for any reason,
/// including being dropped mid-await (the shim's connection closed). Drop must
/// be synchronous, so the async approvals map is cleaned up on a spawned task.
struct PendingPromptGuard {
    app: AppHandle,
    run_id: String,
    request_id: String,
    approvals: BrokerApprovals,
}

impl Drop for PendingPromptGuard {
    fn drop(&mut self) {
        // Only while it is still pending: once the run has ended its teardown
        // cleared the store, and nothing may be emitted for it after `run:done`.
        if crate::runs::permission::resolve_pending(&self.run_id, &self.request_id) {
            let _ = self.app.emit(
                &format!("run:permission_resolved:{}", self.run_id),
                serde_json::json!({ "request_id": self.request_id }),
            );
            publish_remote(
                &self.app,
                crate::remote::RemoteRunEvent::PermissionResolved {
                    run_id: self.run_id.clone(),
                    request_id: self.request_id.clone(),
                },
            );
        }
        let approvals = self.approvals.clone();
        let request_id = std::mem::take(&mut self.request_id);
        tauri::async_runtime::spawn(async move {
            approvals.lock().await.remove(&request_id);
        });
    }
}

/// GĐ7 resolver for the app-wide singleton broker. Given a request's `run_id`,
/// it looks the run up in `BrokerRuns`; if the run is alive it builds a
/// `ModalApprover` bound to that run (with its cwd for the modal), otherwise it
/// returns `None` so the broker fail-closed denies the `Ask`.
///
/// Reuses the exact same modal machinery as before — only the *lifetime* of the
/// broker changed (one socket for the whole app, not one per run).
pub struct ModalApproverResolver {
    app: AppHandle,
    approvals: BrokerApprovals,
    runs: BrokerRuns,
}

impl ModalApproverResolver {
    pub fn new(app: AppHandle, approvals: BrokerApprovals, runs: BrokerRuns) -> Self {
        Self { app, approvals, runs }
    }
}

#[async_trait]
impl ApproverResolver for ModalApproverResolver {
    async fn resolve(&self, run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        let run_id = run_id?;
        // Copy the run's context out under a short synchronous lock; None (run
        // not registered / already ended) → caller fail-closed denies.
        let ctx = self.runs.lock().ok()?.get(run_id)?.clone();
        if asks_skipped(&ctx.permission_mode) {
            return Some(Arc::new(BypassApprover));
        }
        Some(Arc::new(ModalApprover::new(
            self.app.clone(),
            run_id.to_string(),
            self.approvals.clone(),
            ctx.cwd,
        )))
    }

    fn run_project(&self, run_id: &str) -> Option<String> {
        self.runs.lock().ok()?.get(run_id)?.project_id.clone()
    }

    fn run_secret_matches(&self, run_id: &str, presented: Option<&str>) -> bool {
        super::run_secret::matches(&self.runs, run_id, presented)
    }
}

#[cfg(test)]
mod tests {
    use super::{asks_skipped, prompt_event};
    use crate::runs::broker::BrokerRequest;
    use crate::runs::permission::BrokerPrompt;

    #[test]
    fn prompt_event_carries_the_argv_and_the_reason_codes() {
        let req: BrokerRequest = serde_json::from_value(serde_json::json!({
            "project_id": "p",
            "tool": "git",
            "argv": ["push", "origin", "main"],
        }))
        .unwrap();
        let reason = "git push writes to remote — needs confirmation (as GitHub account \"me\")";
        let evt = prompt_event("run-a", "req-1", Some("/p".into()), &req, reason, false);
        assert_eq!(evt.tool_input, serde_json::json!({ "command": "git push origin main" }));
        assert_eq!(evt.description.as_deref(), Some(reason));
        assert!(evt.once_only);
        // The UI names the action itself, in the app's language.
        assert!(evt.title.is_none() && evt.display_name.is_none());
        let broker: BrokerPrompt = evt.broker.clone().expect("broker part");
        assert_eq!(broker.argv, ["push", "origin", "main"]);
        let codes: Vec<&str> = broker.reason.iter().map(|p| p.code.as_str()).collect();
        assert_eq!(codes, ["gitPush", "asAccount"]);
        assert!(!broker.allow_for_run);

        let json = serde_json::to_value(&evt).unwrap();
        assert_eq!(json["broker"]["argv"], serde_json::json!(["push", "origin", "main"]));
        assert_eq!(json["broker"]["reason"][1]["params"]["account"], "\"me\"");
        assert!(json["broker"].get("allow_for_run").is_none());
    }

    #[test]
    fn only_bypass_skips_the_ask() {
        assert!(asks_skipped("bypassPermissions"));
        for mode in ["auto", "default", "acceptEdits", "plan", "dontAsk", ""] {
            assert!(!asks_skipped(mode), "{mode}");
        }
    }

    /// A live Codex session's mode switch reaches the broker: out of Bypass a
    /// `gh` write asks again, back in Bypass it does not.
    #[test]
    fn a_live_mode_switch_moves_the_ask_with_it() {
        use crate::runs::{new_broker_runs, set_broker_mode, BrokerRunCtx, BrokerRunGuard};
        let runs = new_broker_runs();
        let ctx = BrokerRunCtx { permission_mode: "bypassPermissions".into(), ..Default::default() };
        let _guard = BrokerRunGuard::register(runs.clone(), "ap-switch".into(), ctx);
        let mode = || runs.lock().unwrap()["ap-switch"].permission_mode.clone();
        assert!(asks_skipped(&mode()));
        for to in ["auto", "default", "acceptEdits", "plan"] {
            set_broker_mode(&runs, "ap-switch", "bypassPermissions");
            set_broker_mode(&runs, "ap-switch", to);
            assert!(!asks_skipped(&mode()), "{to}");
        }
        set_broker_mode(&runs, "ap-switch", "bypassPermissions");
        assert!(asks_skipped(&mode()));
        // An ended run is not brought back.
        set_broker_mode(&runs, "ap-gone", "bypassPermissions");
        assert!(!runs.lock().unwrap().contains_key("ap-gone"));
    }
}
