//! `steer_turns` against a stand-in sidecar that echoes like `cat`: the drain's
//! calls are played in the order a race delivers them.

use super::*;
use crate::commands::runs::{respond_permission_inner, RespondPermissionPayload};
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::broker::audit::Origin;
use crate::runs::permission::{self, PermissionRequestEvent};
use crate::runs::{steer_outcome, TurnGate};

async fn busy(run_id: &str) -> (RunRegistry, Echo) {
    let registry = crate::runs::new_registry();
    let echo = insert_live(&registry, run_id, TurnGate { busy: true, ..Default::default() }).await;
    (registry, echo)
}

/// What the drain does to the gate at a turn-ending `result` before it decides
/// (`take_next` with nothing queued, the turn-end stamp).
async fn turn_ends(registry: &RunRegistry, run_id: &str) {
    let mut reg = registry.lock().await;
    let gate = &mut reg.get_mut(run_id).unwrap().turn_gate;
    gate.busy = false;
    gate.turn_ended_at = Some("2026-12-09T00:00:00Z".to_string());
}

async fn gate<T>(registry: &RunRegistry, run_id: &str, read: impl FnOnce(&crate::runs::RunHandles) -> T) -> T {
    read(registry.lock().await.get(run_id).unwrap())
}

#[test]
fn steers_are_counted_and_spent_one_per_hold() {
    let mut s = SteerTurns::default();
    assert!(!s.hold(false), "nothing pending, nothing in flight");
    s.take();
    s.take();
    assert_eq!(s.taken, 2);
    assert!(s.hold(false));
    assert_eq!((s.taken, s.is_held()), (1, true));
    assert!(s.release());
    assert_eq!((s.taken, s.is_held()), (0, false));
    assert!(!s.release());
}

// A steer taken just before the turn's `result`: the session stays open and
// busy, and the steer-turn's permission prompt gets its answer through.
#[tokio::test]
async fn a_steer_taken_at_turn_end_keeps_the_session_open_for_its_turn() {
    let (registry, mut echo) = busy("st-open").await;
    assert!(!on_taken(&registry, "st-open", 0).await, "no hold open yet");
    turn_ends(&registry, "st-open").await;
    assert!(hold_at_result(&registry, "st-open", 0, true).await);
    let (input_open, busy, turn_done) =
        gate(&registry, "st-open", |h| (h.stdin.is_some(), h.turn_gate.busy, crate::runs::bg_tasks::snapshot("st-open", h).turn_done)).await;
    assert!(input_open && busy && !turn_done);

    permission::track_pending(
        PermissionRequestEvent {
            run_id: "st-open".into(),
            request_id: "req-steer".into(),
            tool_name: "Edit".into(),
            tool_input: serde_json::json!({ "file_path": "a.rs" }),
            ..Default::default()
        },
        Some(0),
    );
    let payload = RespondPermissionPayload {
        run_id: "st-open".into(),
        request_id: "req-steer".into(),
        decision: "allow".into(),
        reason: None,
        answers: None,
        picks: None,
        response: None,
        remember: false,
        auto_rule: false,
    };
    let approvals = crate::runs::new_broker_approvals();
    respond_permission_inner(&registry, &approvals, payload, Origin::Local).await.expect("the answer is delivered");
    let line = tokio::time::timeout(Duration::from_secs(5), echo.next_line()).await.unwrap().unwrap().unwrap();
    let sent: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!((sent["type"].as_str(), sent["requestId"].as_str()), (Some("permission_response"), Some("req-steer")));

    // The steer-turn's own `result`, nothing pending: it closes as today.
    turn_ends(&registry, "st-open").await;
    assert!(!hold_at_result(&registry, "st-open", 0, true).await);
    assert!(!gate(&registry, "st-open", |h| h.turn_gate.steer_turns.is_held()).await);
}

// A follow-up in flight and a steer that jumps ahead of it: the steer-turn's
// `result` is held, the follow-up's own `result` (its turn) is not.
#[tokio::test]
async fn turns_are_counted_not_results() {
    let (registry, _echo) = busy("st-turns").await;
    on_taken(&registry, "st-turns", 0).await;
    assert!(hold_at_result(&registry, "st-turns", 0, true).await, "the steer's turn is still coming");
    assert!(!hold_at_result(&registry, "st-turns", 0, true).await, "the last turn closes");
}

// A result that keeps the session open anyway (a follow-up started) ends the
// hold but keeps what is pending for a later closing one.
#[tokio::test]
async fn a_result_that_stays_open_ends_the_hold() {
    let (registry, _echo) = busy("st-open-anyway").await;
    on_taken(&registry, "st-open-anyway", 0).await;
    on_taken(&registry, "st-open-anyway", 0).await;
    assert!(hold_at_result(&registry, "st-open-anyway", 0, true).await);
    assert!(!hold_at_result(&registry, "st-open-anyway", 0, false).await);
    let s = gate(&registry, "st-open-anyway", |h| (h.turn_gate.steer_turns.is_held(), h.turn_gate.steer_turns.taken)).await;
    assert_eq!(s, (false, 1));
    assert_eq!(release(&registry, "st-open-anyway", 0, false).await, Release::NotHeld);
}

// A leftover task's `result` before the user's turn ended is never closing:
// it never opens a hold, so the steer stays pending for the real turn end.
#[tokio::test]
async fn a_leftover_result_before_the_turn_ended_never_holds() {
    let (registry, _echo) = busy("st-leftover").await;
    on_taken(&registry, "st-leftover", 0).await;
    assert!(!hold_at_result(&registry, "st-leftover", 0, false).await);
    let s = gate(&registry, "st-leftover", |h| (h.turn_gate.steer_turns.is_held(), h.turn_gate.steer_turns.taken)).await;
    assert_eq!(s, (false, 1));
}

// Folded into the running turn: no turn comes, so the hold runs out and the
// count is gone. A turn that did come is left to its own `result`.
#[tokio::test]
async fn a_folded_steer_releases_the_hold_and_is_never_stuck() {
    let (registry, _echo) = busy("st-fold").await;
    on_taken(&registry, "st-fold", 0).await;
    on_taken(&registry, "st-fold", 0).await;
    assert!(hold_at_result(&registry, "st-fold", 0, true).await);
    assert_eq!(release(&registry, "st-fold", 0, false).await, Release::Idle);
    let s = gate(&registry, "st-fold", |h| (h.turn_gate.steer_turns.taken, h.turn_gate.steer_turns.is_held(), h.stdin.is_some())).await;
    assert_eq!(s, (0, false, true), "the caller closes the input");

    on_taken(&registry, "st-fold", 0).await;
    assert!(hold_at_result(&registry, "st-fold", 0, true).await);
    assert_eq!(release(&registry, "st-fold", 0, true).await, Release::TurnRunning);
    assert!(!gate(&registry, "st-fold", |h| h.turn_gate.steer_turns.is_held()).await);
    assert_eq!(release(&registry, "st-fold", 0, false).await, Release::NotHeld);
}

// Stop wins over a steer: at the `result` nothing is held and the count goes;
// during a hold, the Stop is told and the input closed when it runs out.
#[tokio::test]
async fn stop_wins_over_a_pending_steer() {
    let (registry, _echo) = busy("st-stop").await;
    on_taken(&registry, "st-stop", 0).await;
    registry.lock().await.get_mut("st-stop").unwrap().turn_gate.stopping = true;
    assert!(!hold_at_result(&registry, "st-stop", 0, true).await);
    assert_eq!(gate(&registry, "st-stop", |h| h.turn_gate.steer_turns.taken).await, 0);

    let (registry, _echo) = busy("st-stop2").await;
    on_taken(&registry, "st-stop2", 0).await;
    assert!(hold_at_result(&registry, "st-stop2", 0, true).await);
    let (ack, acked) = tokio::sync::oneshot::channel();
    {
        let mut reg = registry.lock().await;
        let gate = &mut reg.get_mut("st-stop2").unwrap().turn_gate;
        gate.stopping = true;
        gate.stop_ack = Some(ack);
    }
    assert_eq!(release(&registry, "st-stop2", 0, false).await, Release::Stopped);
    assert!(gate(&registry, "st-stop2", |h| h.stdin.is_none()).await);
    tokio::time::timeout(Duration::from_secs(1), acked).await.expect("the Stop was told").unwrap();
}

// A steer written while the `result` was already on its way: its verdict is
// read after the `result`, so its waiter counts as pending there, and the
// verdict landing during the hold asks for more time.
#[tokio::test]
async fn a_steer_in_flight_at_the_result_holds_the_session() {
    let (registry, _echo) = busy("st-flight").await;
    let _verdict = steer_outcome::expect(&mut registry.lock().await.get_mut("st-flight").unwrap().turn_gate, "s1");
    assert!(hold_at_result(&registry, "st-flight", 0, true).await);
    assert_eq!(gate(&registry, "st-flight", |h| h.turn_gate.steer_turns.taken).await, 0);
    assert!(on_taken(&registry, "st-flight", 0).await, "re-arm the hold");
}

// Another generation's drain touches nothing of this one.
#[tokio::test]
async fn another_generation_is_left_alone() {
    let (registry, _echo) = busy("st-gen").await;
    assert!(!on_taken(&registry, "st-gen", 1).await);
    assert_eq!(gate(&registry, "st-gen", |h| h.turn_gate.steer_turns.taken).await, 0);
}

/// The drain needs an `AppHandle`, so its wiring is checked in the source.
#[test]
fn the_drain_holds_a_closing_result_for_a_claude_steer() {
    let drain = concat!(
        include_str!("sidecar.rs"),
        include_str!("sidecar/drain_line.rs"),
        include_str!("sidecar/drain_result.rs"),
        include_str!("sidecar/steer_hold.rs"),
    )
    .replace("\r\n", "\n");
    // Counted for Claude only (Codex refuses a steer on an ended turn).
    assert!(drain.contains("if taken && engine == \"claude\" && crate::runs::steer_turns::on_taken(&registry, &run_id, generation).await"));
    // Held only where the `result` would close; Stop is decided inside.
    assert!(drain.contains("let held = engine == \"claude\" && crate::runs::steer_turns::hold_at_result(registry, run_id, generation, closing).await;"));
    assert!(drain.contains("let closing = closing && !held;"));
    // An account switch waits for the steer's turn like for a queued follow-up.
    assert!(drain.contains("} else if !next_turn\n                                        && !held\n                                        && crate::runs::account_switch::stop_if_switched("));
    assert!(drain.contains("idle::turn_end(next_turn || held,"));
    // The hold's timer settles it, in the drain's own loop.
    assert!(drain.contains("_ = super::deadline::sleep_until(steer_hold) => steer_hold::on_expired(&mut steer_hold, "));
    assert!(drain.contains("crate::runs::steer_turns::release(registry, run_id, generation, turn_active).await"));
    // No Rewind turn number for the steer's turn: the hold never takes one.
    let hold = concat!(include_str!("steer_turns.rs"), include_str!("sidecar/steer_hold.rs"));
    assert!(!hold.contains("before_turn("));
}
