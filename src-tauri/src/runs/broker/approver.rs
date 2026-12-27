//! Approver abstraction for the broker.
//!
//! When policy returns `Ask`, the socket handler consults an injectable
//! `Approver`: the trait, fail-closed / test implementations, and
//! `ModalApprover`, which bridges an `Ask` to the existing permission
//! modal WITHOUT touching the broker core (that is why `start_broker` takes
//! `Arc<dyn Approver>`).
//!
//! The trait is async: `ModalApprover` must `await` a oneshot resolved by
//! `respond_permission`. The fail-closed / test impls are trivially async.

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::{oneshot, watch};

use super::{ApproverResolver, BrokerRequest};
use crate::runs::permission::{BrokerPrompt, PermissionRequestEvent};
use crate::runs::generation::RegistryGen;
use crate::runs::{BrokerApprovals, BrokerRuns};
use tauri::{AppHandle, Emitter};

mod reason;
pub mod run_memory;
#[cfg(test)]
mod tests_resume;

/// Decides whether an `Ask` request should proceed. Must be `Send + Sync` so it
/// can be shared across the accept loop's spawned tasks via `Arc`.
#[async_trait]
pub trait Approver: Send + Sync {
    /// Return `true` to allow the asked operation, `false` to deny it.
    async fn approve(&self, req: &BrokerRequest, reason: &str) -> bool;
}

/// Default: deny every `Ask` (fail-closed). Used when no modal is wired.
#[allow(dead_code)] // default approver, selected once the broker is wired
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

/// Modal approver: on `Ask`, emit the existing `PermissionRequestEvent` to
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
    /// Live runs, to check the run is still this approver's before remembering.
    runs: BrokerRuns,
    /// Project path, surfaced as the request's `cwd` for the modal.
    cwd: Option<String>,
    /// The run's end signal (`BrokerRunCtx::ended`).
    ended: Option<watch::Receiver<()>>,
}

impl ModalApprover {
    pub fn new(
        app: AppHandle,
        run_id: String,
        approvals: BrokerApprovals,
        runs: BrokerRuns,
        cwd: Option<String>,
        ended: Option<watch::Receiver<()>>,
    ) -> Self {
        Self { app, run_id, approvals, runs, cwd, ended }
    }

    /// The run ended after the resolver found it (its guard dropped).
    fn run_ended(&self) -> bool {
        self.ended.as_ref().is_some_and(|e| e.has_changed().is_err())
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
        // The run ended during those lookups: no prompt nobody can answer. From
        // here to step 3 nothing awaits but the map lock; an end in between is
        // caught there.
        if self.run_ended() {
            return false;
        }
        let (tx, rx) = oneshot::channel::<run_memory::BrokerAnswer>();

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
        //    the user answers, the run ends (its `BrokerRunGuard` drops → deny,
        //    `await_answer`), or the shim disconnects (the broker drops this
        //    future). Either way the guard withdraws the prompt and its entry.
        //    The shim's own lifetime is bounded by its caller (e.g. the Bash
        //    tool timeout), so nothing waits forever unseen.
        let answer = await_answer(rx, self.ended.clone()).await;
        if answer.allow && answer.for_run {
            if let Some(key) = key {
                remember_for_run(&self.runs, &self.run_id, self.ended.as_ref(), key);
            }
        }
        answer.allow
    }
}

/// "Allow for this run", recorded only while `run_id`'s entry is still the one
/// the approver was built from. Checked and written under the `BrokerRuns` lock,
/// which `BrokerRunGuard::drop` holds while it removes the entry and forgets the
/// run, so an answer landing as the run ends cannot outlive it. Returns whether
/// it was recorded.
fn remember_for_run(
    runs: &BrokerRuns,
    run_id: &str,
    ended: Option<&watch::Receiver<()>>,
    key: run_memory::MemoryKey,
) -> bool {
    let Ok(map) = runs.lock() else { return false };
    let owned = match (map.get(run_id), ended) {
        (Some(ctx), Some(ended)) => ctx.registered_by(ended),
        // The run ended, or its context was put in the map without a guard (tests).
        _ => false,
    };
    if owned {
        run_memory::remember(run_id, key);
    }
    owned
}

/// The user's answer, or a deny once the run ended (its guard dropped the end
/// signal's sender). Both ready at once → deny: a run that ended starts no tool.
async fn await_answer(
    rx: oneshot::Receiver<run_memory::BrokerAnswer>,
    ended: Option<watch::Receiver<()>>,
) -> run_memory::BrokerAnswer {
    let Some(mut ended) = ended else { return rx.await.unwrap_or_default() };
    // Nothing is ever sent on the channel, so `changed` only returns (Err)
    // once the sender is gone.
    tokio::select! {
        biased;
        _ = ended.changed() => run_memory::BrokerAnswer::default(),
        answer = rx => answer.unwrap_or_default(),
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

/// Resolver for the app-wide singleton broker. Given a request's `run_id`,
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
            self.runs.clone(),
            ctx.cwd,
            ctx.ended,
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
    use super::{asks_skipped, await_answer, prompt_event};
    use super::run_memory::BrokerAnswer;
    use crate::runs::broker::BrokerRequest;
    use crate::runs::permission::BrokerPrompt;
    use std::time::Duration;
    use tokio::sync::{oneshot, watch};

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

    const DENY: BrokerAnswer = BrokerAnswer { allow: false, for_run: false };
    const ALLOW: BrokerAnswer = BrokerAnswer { allow: true, for_run: false };

    /// Bounded, so a wait that never ends fails the test instead of hanging it.
    async fn within<T>(fut: impl std::future::Future<Output = T>) -> Option<T> {
        tokio::time::timeout(Duration::from_secs(2), fut).await.ok()
    }

    #[tokio::test]
    async fn a_run_end_denies_every_waiting_ask() {
        let (tx1, rx1) = oneshot::channel();
        let (tx2, rx2) = oneshot::channel();
        let (end, ended) = watch::channel(());
        let first = tokio::spawn(await_answer(rx1, Some(ended.clone())));
        let second = tokio::spawn(await_answer(rx2, Some(ended)));
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(end);
        assert_eq!(within(first).await.map(Result::unwrap), Some(DENY));
        assert_eq!(within(second).await.map(Result::unwrap), Some(DENY));
        // Nobody answered or hung up: the deny came from the run's end.
        drop((tx1, tx2));
    }

    #[tokio::test]
    async fn an_answer_before_the_end_wins() {
        let (end, ended) = watch::channel(());
        let (tx, rx) = oneshot::channel();
        tx.send(ALLOW).unwrap();
        assert_eq!(within(await_answer(rx, Some(ended.clone()))).await, Some(ALLOW));
        // Answered while waiting.
        let (tx, rx) = oneshot::channel();
        let waiting = tokio::spawn(await_answer(rx, Some(ended)));
        tokio::time::sleep(Duration::from_millis(50)).await;
        tx.send(ALLOW).unwrap();
        assert_eq!(within(waiting).await.map(Result::unwrap), Some(ALLOW));
        drop(end);
    }

    /// An answer and the run's end both ready: a run that ended starts no tool.
    #[tokio::test]
    async fn an_answer_racing_the_end_is_denied() {
        let (end, ended) = watch::channel(());
        let (tx, rx) = oneshot::channel();
        tx.send(ALLOW).unwrap();
        drop(end);
        assert_eq!(within(await_answer(rx, Some(ended))).await, Some(DENY));
    }

    #[tokio::test]
    async fn without_an_end_signal_only_the_answer_counts() {
        let (tx, rx) = oneshot::channel();
        tx.send(ALLOW).unwrap();
        assert_eq!(within(await_answer(rx, None)).await, Some(ALLOW));
        let (tx, rx) = oneshot::channel::<BrokerAnswer>();
        drop(tx);
        assert_eq!(within(await_answer(rx, None)).await, Some(DENY));
    }

    #[tokio::test]
    async fn dropping_the_run_guard_closes_its_end_signal() {
        use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard};
        let runs = new_broker_runs();
        let id = format!("ap-end-{}", uuid::Uuid::new_v4().simple());
        let guard = BrokerRunGuard::register(runs.clone(), id.clone(), BrokerRunCtx::default());
        let ended = runs.lock().unwrap()[&id].ended.clone();
        assert!(ended.is_some(), "register gives the run an end signal");
        let mut ended = ended.unwrap();
        assert!(matches!(ended.has_changed(), Ok(false)), "open while the run lives");
        drop(guard);
        assert!(!runs.lock().unwrap().contains_key(&id));
        assert!(within(ended.changed()).await.expect("woken by the drop").is_err());
    }
}
