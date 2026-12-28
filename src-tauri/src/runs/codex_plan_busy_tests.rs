//! `codex_plan_busy` against a stand-in sidecar that echoes like `cat`: the
//! answer path, the sends and the drain's calls are played in the order a
//! race delivers them.

use std::time::Duration;

use super::*;
use crate::commands::runs::{
    begin_stop, finish_stop, respond_permission_inner, send_user_message_inner, RespondPermissionPayload, StopOutcome,
    StopStart,
};
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::broker::audit::Origin;
use crate::runs::codex_plan_mode::after_answer;
use crate::runs::permission::{self, PendingPermission, PermissionRequestEvent};
use crate::runs::queued_turn::start_queued_prompt;
use crate::runs::stdin_writer::queued_tests::{gate_of, log_of, message, run_db};
use crate::runs::TurnGate;

const ENDED: &str = "2026-12-09T09:00:00+00:00";

/// The gate after a Plan turn's `result` held the session open for its review.
fn after_plan_turn() -> TurnGate {
    TurnGate { turn_ended_at: Some(ENDED.to_string()), ..Default::default() }
}

async fn live(run_id: &str, gate: TurnGate) -> (sqlx::SqlitePool, RunRegistry, Echo) {
    let db = run_db(run_id).await;
    let registry = crate::runs::new_registry();
    let echo = insert_live(&registry, run_id, gate).await;
    (db, registry, echo)
}

fn request(run_id: &str, request_id: &str, tool: &str, engine: &str) -> PermissionRequestEvent {
    PermissionRequestEvent {
        run_id: run_id.to_string(),
        request_id: request_id.to_string(),
        tool_name: tool.to_string(),
        engine: Some(engine.to_string()),
        ..Default::default()
    }
}

fn claimed(run_id: &str, request_id: &str, tool: &str, engine: &str, generation: u64) -> PendingPermission {
    PendingPermission { event: request(run_id, request_id, tool, engine), requested_at: chrono::Utc::now(), generation: Some(generation) }
}

/// The answer path after the Approve line went out (`respond_permission_inner`).
async fn approve(registry: &RunRegistry, run_id: &str) {
    after_answer(registry, &claimed(run_id, "plan-1", "ExitPlanMode", "codex", 0), "allow").await;
}

/// Answers `request_id` the way the desktop does; the line reaches the echo.
async fn answer(registry: &RunRegistry, run_id: &str, request_id: &str, decision: &str) {
    let payload = RespondPermissionPayload {
        run_id: run_id.into(),
        request_id: request_id.into(),
        decision: decision.into(),
        reason: None,
        answers: None,
        picks: None,
        response: None,
        remember: false,
        auto_rule: false,
    };
    let approvals = crate::runs::new_broker_approvals();
    respond_permission_inner(registry, &approvals, payload, Origin::Local).await.expect("the answer is delivered");
}

async fn next_line(echo: &mut Echo) -> serde_json::Value {
    let line = tokio::time::timeout(Duration::from_secs(5), echo.next_line()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
}

async fn nothing_sent(echo: &mut Echo) -> bool {
    tokio::time::timeout(Duration::from_millis(300), echo.next_line()).await.is_err()
}

async fn read<T>(registry: &RunRegistry, run_id: &str, f: impl FnOnce(&mut RunHandles) -> T) -> T {
    f(registry.lock().await.get_mut(run_id).unwrap())
}

async fn input_open(registry: &RunRegistry, run_id: &str) -> bool {
    read(registry, run_id, |h| h.stdin.is_some()).await
}

/// What the drain does at `_puppeteer_turn_failed`. True when a Stop waited.
async fn turn_failed(db: &sqlx::SqlitePool, registry: &RunRegistry, run_id: &str) -> (bool, usize) {
    let mut starts = QueuedStarts::default();
    let next = starts.start_queued_turn(db, registry, run_id, 0);
    let stopped = crate::runs::turn_refused::settle(registry, run_id, 0, 0, next).await;
    (stopped, starts.finish().await)
}

#[tokio::test]
async fn an_approve_marks_the_session_busy() {
    let (_db, registry, mut echo) = live("rv09-mark", after_plan_turn()).await;
    assert!(read(&registry, "rv09-mark", |h| crate::runs::bg_tasks::snapshot("rv09-mark", h).turn_done).await);

    permission::track_pending(request("rv09-mark", "plan-1", "ExitPlanMode", "codex"), Some(0));
    answer(&registry, "rv09-mark", "plan-1", "allow").await;
    let sent = next_line(&mut echo).await;
    assert_eq!((sent["type"].as_str(), sent["requestId"].as_str()), (Some("permission_response"), Some("plan-1")));

    let (busy, prompt_at, turn_done, emitted, input) = read(&registry, "rv09-mark", |h| {
        let turn_done = crate::runs::bg_tasks::snapshot("rv09-mark", h).turn_done;
        (h.turn_gate.busy, h.turn_gate.prompt_at.is_some(), turn_done, h.turn_gate.plan_busy.take_emitted(), h.stdin.is_some())
    })
    .await;
    assert!(busy && prompt_at, "marked as a send marks it");
    assert!(!turn_done, "the webview sees a turn running");
    assert!(emitted, "the drain's memo is stale now");
    assert!(input);
}

#[tokio::test]
async fn an_approve_leaves_a_gate_it_does_not_own_alone() {
    // The implementing turn's first event came first: its busy, no timing of ours.
    let (_db, registry, _echo) = live("rv09-first", TurnGate { busy: true, ..Default::default() }).await;
    approve(&registry, "rv09-first").await;
    let (prompt_at, own) = read(&registry, "rv09-first", |h| (h.turn_gate.prompt_at, h.turn_gate.plan_busy.own.clone())).await;
    assert_eq!((prompt_at, own), (None, None));

    // A Stop waits, or the input is closed: no turn will be waited for.
    let (_db, registry, _echo) = live("rv09-stopping", TurnGate { stopping: true, ..after_plan_turn() }).await;
    approve(&registry, "rv09-stopping").await;
    assert_eq!(gate_of(&registry, "rv09-stopping").await, (false, 0, false));
    let (_db, registry, _echo) = live("rv09-closed", after_plan_turn()).await;
    read(&registry, "rv09-closed", |h| h.stdin.take()).await;
    approve(&registry, "rv09-closed").await;
    assert_eq!(gate_of(&registry, "rv09-closed").await, (false, 0, false));

    // An older spawn's answer, or a run no longer live, changes nothing.
    let (_db, registry, _echo) = live("rv09-gen", after_plan_turn()).await;
    after_answer(&registry, &claimed("rv09-gen", "plan-1", "ExitPlanMode", "codex", 9), "allow").await;
    assert_eq!(gate_of(&registry, "rv09-gen").await, (false, 0, false));
    approve(&crate::runs::new_registry(), "rv09-gone").await;
}

#[tokio::test]
async fn a_message_after_approve_is_held() {
    let (db, registry, mut echo) = live("rv09-held", after_plan_turn()).await;
    approve(&registry, "rv09-held").await;
    send_user_message_inner(&db, &registry, message("rv09-held", "also do X"), false).await.unwrap();
    assert_eq!(gate_of(&registry, "rv09-held").await, (true, 1, true));
    assert!(nothing_sent(&mut echo).await, "held for the implementing turn");
    assert_eq!(log_of(&registry, "rv09-held").await, "", "logged when it starts");
}

#[tokio::test]
async fn the_held_message_runs_after_the_implementing_turn_with_its_prompts_asked() {
    let (db, registry, mut echo) = live("rv09-after", after_plan_turn()).await;
    approve(&registry, "rv09-after").await;
    send_user_message_inner(&db, &registry, message("rv09-after", "also do X"), false).await.unwrap();

    // The implementing turn's `result`: the drain starts what waited for it.
    assert_eq!(start_queued_prompt(&db, &registry, "rv09-after", 0).await, (true, 0));
    let prompt = next_line(&mut echo).await;
    assert!(prompt.to_string().contains("also do X"), "{prompt}");
    assert!(input_open(&registry, "rv09-after").await);
    assert_eq!(gate_of(&registry, "rv09-after").await, (true, 0, true));

    // Its command prompt is asked and answered, not declined.
    permission::track_pending(request("rv09-after", "bash-1", "Bash", "codex"), Some(0));
    answer(&registry, "rv09-after", "bash-1", "allow").await;
    let sent = next_line(&mut echo).await;
    assert_eq!((sent["type"].as_str(), sent["requestId"].as_str()), (Some("permission_response"), Some("bash-1")));
}

#[tokio::test]
async fn a_refused_implementing_turn_frees_the_gate() {
    let (db, registry, _echo) = live("rv09-refused", after_plan_turn()).await;
    approve(&registry, "rv09-refused").await;
    assert_eq!(turn_failed(&db, &registry, "rv09-refused").await, (false, 0));
    assert!(!read(&registry, "rv09-refused", |h| h.turn_gate.busy).await);
    assert!(!input_open(&registry, "rv09-refused").await, "settled as any refused prompt");

    // A message held behind it starts instead.
    let (db, registry, mut echo) = live("rv09-refused2", after_plan_turn()).await;
    approve(&registry, "rv09-refused2").await;
    send_user_message_inner(&db, &registry, message("rv09-refused2", "also do Y"), false).await.unwrap();
    assert_eq!(turn_failed(&db, &registry, "rv09-refused2").await, (false, 0));
    assert!(next_line(&mut echo).await.to_string().contains("also do Y"));
    assert!(input_open(&registry, "rv09-refused2").await);
    assert!(read(&registry, "rv09-refused2", |h| h.turn_gate.busy).await);
}

#[tokio::test]
async fn a_withdrawn_approve_leaves_no_busy_of_its_own() {
    let mut starts = QueuedStarts::default();

    // (a) Approve, then its withdraw, no turn began: the gate is free again.
    let (db, registry, _echo) = live("rv09-wa", after_plan_turn()).await;
    approve(&registry, "rv09-wa").await;
    assert!(withdrawn(&db, &registry, "rv09-wa", 0, "plan-1", false, &mut starts).await);
    assert_eq!(gate_of(&registry, "rv09-wa").await, (false, 0, false));

    // (b) The withdraw first: the Approve marks nothing, and the slot is spent.
    let (db, registry, _echo) = live("rv09-wb", after_plan_turn()).await;
    assert!(!withdrawn(&db, &registry, "rv09-wb", 0, "plan-1", false, &mut starts).await);
    approve(&registry, "rv09-wb").await;
    assert_eq!(gate_of(&registry, "rv09-wb").await, (false, 0, false));
    approved(&registry, "rv09-wb", 0, "plan-2").await;
    assert_eq!(gate_of(&registry, "rv09-wb").await, (true, 0, true), "a later review's Approve marks");

    // (c) A message went first: busy and timing follow its turn.
    let at = std::time::Instant::now();
    let gate = TurnGate { busy: true, prompt_at: Some(at), ..after_plan_turn() };
    let (db, registry, _echo) = live("rv09-wc", gate).await;
    approve(&registry, "rv09-wc").await;
    assert!(!withdrawn(&db, &registry, "rv09-wc", 0, "plan-1", false, &mut starts).await);
    assert_eq!(read(&registry, "rv09-wc", |h| (h.turn_gate.busy, h.turn_gate.prompt_at)).await, (true, Some(at)));

    // (d) Another request's withdraw keeps it; the Approve's own still frees it.
    let (db, registry, _echo) = live("rv09-wd", after_plan_turn()).await;
    approve(&registry, "rv09-wd").await;
    assert!(!withdrawn(&db, &registry, "rv09-wd", 0, "bash-7", false, &mut starts).await);
    assert_eq!(gate_of(&registry, "rv09-wd").await, (true, 0, true));
    assert!(withdrawn(&db, &registry, "rv09-wd", 0, "plan-1", false, &mut starts).await);
    assert_eq!(gate_of(&registry, "rv09-wd").await, (false, 0, false));

    // (e) A turn already marked the gate: its `result` frees it.
    let (db, registry, _echo) = live("rv09-we", after_plan_turn()).await;
    approve(&registry, "rv09-we").await;
    assert!(!withdrawn(&db, &registry, "rv09-we", 0, "plan-1", true, &mut starts).await);
    assert!(read(&registry, "rv09-we", |h| h.turn_gate.busy).await);

    // (f) A message held behind the Approve starts instead of waiting for nothing.
    let (db, registry, mut echo) = live("rv09-wf", after_plan_turn()).await;
    approve(&registry, "rv09-wf").await;
    send_user_message_inner(&db, &registry, message("rv09-wf", "also do Z"), false).await.unwrap();
    let mut starts = QueuedStarts::default();
    assert!(withdrawn(&db, &registry, "rv09-wf", 0, "plan-1", false, &mut starts).await);
    assert_eq!(starts.finish().await, 0);
    assert!(next_line(&mut echo).await.to_string().contains("also do Z"));
    assert!(input_open(&registry, "rv09-wf").await);
    assert_eq!(gate_of(&registry, "rv09-wf").await, (true, 0, true));
}

#[tokio::test]
async fn stop_in_the_window_interrupts_and_never_hangs() {
    let (_db, registry, mut echo) = live("rv09-stop", after_plan_turn()).await;
    approve(&registry, "rv09-stop").await;
    let StopStart::Waiting(wait) = begin_stop(&registry, "rv09-stop").await else {
        panic!("the implementing turn is interrupted, not killed at once");
    };
    assert_eq!(next_line(&mut echo).await, serde_json::json!({ "type": "interrupt" }));
    assert!(read(&registry, "rv09-stop", |h| h.turn_gate.stopping).await);
    assert_eq!(finish_stop(&registry, "rv09-stop", wait, Duration::from_millis(200)).await, StopOutcome::Killed);

    // The turn was refused after the Stop: the Stop ends the session.
    let (db, registry, _echo) = live("rv09-stop2", after_plan_turn()).await;
    approve(&registry, "rv09-stop2").await;
    let StopStart::Waiting(_wait) = begin_stop(&registry, "rv09-stop2").await else {
        panic!("the implementing turn is interrupted, not killed at once");
    };
    assert_eq!(turn_failed(&db, &registry, "rv09-stop2").await, (true, 0));
    assert!(!input_open(&registry, "rv09-stop2").await);
}

#[tokio::test]
async fn claude_and_other_answers_leave_the_gate_alone() {
    let untouched = |h: &mut RunHandles| {
        (h.turn_gate.busy, h.turn_gate.prompt_at.is_some(), h.turn_gate.plan_busy.own.is_none(), h.turn_gate.plan_busy.take_emitted(), h.stdin.is_some())
    };
    let (_db, registry, _echo) = live("rv09-other", after_plan_turn()).await;
    for (tool, engine, decision) in [("ExitPlanMode", "claude", "allow"), ("ExitPlanMode", "claude", "deny"), ("Bash", "codex", "allow")] {
        after_answer(&registry, &claimed("rv09-other", "req-1", tool, engine, 0), decision).await;
        assert_eq!(read(&registry, "rv09-other", untouched).await, (false, false, true, false, true), "{tool} {engine} {decision}");
    }

    // Keep planning on a busy gate: as before, nothing changes.
    let (_db, registry, _echo) = live("rv09-keep", TurnGate { busy: true, ..after_plan_turn() }).await;
    after_answer(&registry, &claimed("rv09-keep", "plan-1", "ExitPlanMode", "codex", 0), "deny").await;
    assert_eq!(read(&registry, "rv09-keep", untouched).await, (true, false, true, false, true));
}

/// The answer path has no `AppHandle` and the drain needs one, so the wiring
/// is pinned in the source.
#[test]
fn the_publish_and_the_withdraw_are_wired() {
    let mode = include_str!("codex_plan_mode.rs").replace("\r\n", "\n");
    let allow = &mode[mode.find("if decision == \"allow\" {").unwrap()..];
    let allow = &allow[..allow.find("return;").unwrap()];
    let ours = allow.find("crate::runs::codex_plan_busy::approved(registry, run_id, generation, &answered.event.request_id).await;");
    let fan_out = allow.find("crate::runs::codex_plan_approve::approved(run_id, &answered.event.request_id);");
    assert!(ours.is_some() && fan_out.is_some() && ours < fan_out, "{allow}");

    let busy = include_str!("codex_plan_busy.rs").replace("\r\n", "\n");
    let body = &busy[busy.find("pub async fn approved(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    assert!(body.contains("if let Some(app) = crate::runs::codex_plan_approve::app() {"), "{body}");
    assert!(body.contains("let _ = app.emit(&format!(\"run:bg_tasks:{run_id}\"), &snap);"), "{body}");

    let drain = include_str!("sidecar/drain_line.rs").replace("\r\n", "\n");
    let cancel = &drain[drain.find("(Some(v), \"_puppeteer_permission_cancelled\") => {").unwrap()..];
    let cancel = &cancel[..cancel.find("(Some(v), \"_puppeteer_permission_request\")").unwrap()];
    assert!(cancel.contains(concat!(
        "                                    crate::runs::codex_plan_approve::withdrawn(&run_id, &request_id);\n",
        "                                    // No implementing turn comes for its Approve either (RV-09).\n",
        "                                    if crate::runs::codex_plan_busy::withdrawn(&db_pool, &registry, &run_id, generation, &request_id, *gate_marked, queued_starts).await {\n",
        "                                        super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;\n",
        "                                    }\n",
    )), "{cancel}");

    let bg = include_str!("bg_tasks.rs").replace("\r\n", "\n");
    let publish = &bg[bg.find("pub async fn publish(").unwrap()..];
    assert!(publish[..publish.find("\n}\n").unwrap()].contains(".and_then(|h| due(run_id, h, last))"));
}
