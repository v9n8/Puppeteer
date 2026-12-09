//! Steers no one waits for, played the way the drain and `steer_run` meet
//! them: a waiter registered (`steer_outcome::expect`), a backstop that ran out
//! (`gave_up`), the sidecar's verdict (`steer_outcome::on_report`).

use super::*;
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::steer_outcome::{self, SteerVerdict};
use crate::runs::steer_turns::{self, Release};
use serde_json::{json, Value};
use std::time::Duration;

async fn busy(run_id: &str) -> (RunRegistry, Echo) {
    let registry = crate::runs::new_registry();
    let echo = insert_live(&registry, run_id, TurnGate { busy: true, ..Default::default() }).await;
    (registry, echo)
}

async fn expect(registry: &RunRegistry, run_id: &str, id: &str) -> tokio::sync::oneshot::Receiver<SteerVerdict> {
    steer_outcome::expect(&mut registry.lock().await.get_mut(run_id).unwrap().turn_gate, id)
}

/// The drain of `generation` reads the sidecar's verdict on steer `id`.
async fn report(registry: &RunRegistry, run_id: &str, generation: u64, taken: bool, id: &str) -> Option<String> {
    let log_buf = registry.lock().await.get(run_id).unwrap().log_buf.clone();
    let kind = if taken { "_puppeteer_steered" } else { "_puppeteer_steer_refused" };
    let line = json!({ "type": kind, "id": id, "text": "use tabs", "images": [] });
    steer_outcome::on_report(registry, run_id, generation, &log_buf, taken, &line).await
}

async fn unwaited<T>(registry: &RunRegistry, run_id: &str, read: impl FnOnce(&SteerUnwaited) -> T) -> T {
    read(&registry.lock().await.get(run_id).unwrap().turn_gate.steer_unwaited)
}

#[tokio::test]
async fn a_timed_out_steer_taken_later_is_reported_once() {
    let (registry, _echo) = busy("su-late").await;
    let _rx = expect(&registry, "su-late", "s1").await;
    gave_up(&registry, "su-late", 0, "s1").await;
    assert!(registry.lock().await.get("su-late").unwrap().turn_gate.steer_waiters.is_empty());
    assert_eq!(report(&registry, "su-late", 0, true, "s1").await.as_deref(), Some("s1"));
    assert_eq!(report(&registry, "su-late", 0, true, "s1").await, None, "settled once");
}

#[tokio::test]
async fn a_late_refusal_changes_nothing() {
    let (registry, _echo) = busy("su-refused").await;
    let _rx = expect(&registry, "su-refused", "s1").await;
    gave_up(&registry, "su-refused", 0, "s1").await;
    assert_eq!(report(&registry, "su-refused", 0, false, "s1").await, None);
    assert!(unwaited(&registry, "su-refused", |u| u.timed_out.is_empty()).await, "forgotten");
    assert_eq!(report(&registry, "su-refused", 0, true, "s1").await, None);
}

#[tokio::test]
async fn an_answer_in_time_is_not_late() {
    let (registry, _echo) = busy("su-in-time").await;
    for (id, taken, verdict) in [("s1", true, SteerVerdict::Taken), ("s2", false, SteerVerdict::Refused)] {
        let rx = expect(&registry, "su-in-time", id).await;
        assert_eq!(report(&registry, "su-in-time", 0, taken, id).await, None);
        let told = steer_outcome::wait_within(&registry, "su-in-time", 0, id, rx, Duration::from_secs(5)).await;
        assert_eq!(told, verdict);
        gave_up(&registry, "su-in-time", 0, id).await;
        assert!(unwaited(&registry, "su-in-time", |u| u.timed_out.is_empty()).await, "{id}: nothing to remember");
    }
}

/// The verdict lands between the backstop running out and its cleanup: it is
/// the answer, and nothing is left to report late.
#[tokio::test]
async fn a_verdict_racing_the_backstop_is_returned() {
    let (registry, _echo) = busy("su-race").await;
    let rx = expect(&registry, "su-race", "s1").await;
    // The drain holds the registry while the backstop runs out, then answers.
    let mut held = registry.clone().lock_owned().await;
    let drain = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let tx = held.get_mut("su-race").unwrap().turn_gate.steer_waiters.remove("s1").unwrap();
        let _ = tx.send(SteerVerdict::Taken);
    });
    let verdict = steer_outcome::wait_within(&registry, "su-race", 0, "s1", rx, Duration::from_millis(10)).await;
    drain.await.unwrap();
    assert_eq!(verdict, SteerVerdict::Taken);
    assert!(unwaited(&registry, "su-race", |u| u.timed_out.is_empty()).await);
    assert_eq!(report(&registry, "su-race", 0, true, "s1").await, None);
}

#[tokio::test]
async fn no_answer_in_time_is_remembered_for_a_late_report() {
    let (registry, _echo) = busy("su-wait").await;
    let rx = expect(&registry, "su-wait", "s1").await;
    let verdict = steer_outcome::wait_within(&registry, "su-wait", 0, "s1", rx, Duration::from_millis(10)).await;
    assert_eq!(verdict, SteerVerdict::Refused);
    assert_eq!(report(&registry, "su-wait", 0, true, "s1").await.as_deref(), Some("s1"));
}

#[tokio::test]
async fn another_generation_settles_nothing() {
    let (registry, _echo) = busy("su-gen").await;
    let _rx = expect(&registry, "su-gen", "s1").await;
    gave_up(&registry, "su-gen", 1, "s1").await;
    assert!(unwaited(&registry, "su-gen", |u| u.timed_out.is_empty()).await, "another generation's backstop");
    gave_up(&registry, "su-gen", 0, "s1").await;
    assert_eq!(report(&registry, "su-gen", 1, true, "s1").await, None);
    // The session restarts: the new handles remember nothing.
    let _echo2 = insert_live(&registry, "su-gen", TurnGate { busy: true, ..Default::default() }).await;
    assert_eq!(report(&registry, "su-gen", 0, true, "s1").await, None);
}

#[tokio::test]
async fn a_timed_out_steer_never_holds_a_result() {
    let (registry, _echo) = busy("su-hold").await;
    let _rx = expect(&registry, "su-hold", "s1").await;
    gave_up(&registry, "su-hold", 0, "s1").await;
    assert!(!steer_turns::hold_at_result(&registry, "su-hold", 0, true).await, "not in flight");

    // Taken late: counted like an on-time one (the drain's order), the next
    // closing `result` is held and released by the grace timer.
    assert!(!steer_turns::on_taken(&registry, "su-hold", 0).await);
    assert_eq!(report(&registry, "su-hold", 0, true, "s1").await.as_deref(), Some("s1"));
    assert!(steer_turns::hold_at_result(&registry, "su-hold", 0, true).await);
    assert_eq!(steer_turns::release(&registry, "su-hold", 0, false).await, Release::Idle);
    assert!(!steer_turns::hold_at_result(&registry, "su-hold", 0, true).await);
}

#[tokio::test]
async fn the_wrap_up_steer_is_in_flight_until_its_verdict() {
    let (registry, mut echo) = busy("su-wrap").await;
    assert!(crate::runs::unattended::send_wrap_up(&registry, "su-wrap", 0).await);
    let line = tokio::time::timeout(Duration::from_secs(5), echo.next_line()).await.unwrap().unwrap().unwrap();
    let sent: Value = serde_json::from_str(&line).unwrap();
    let id = sent["id"].as_str().unwrap().to_string();
    assert!(uuid::Uuid::parse_str(&id).is_ok());
    assert!(steer_turns::hold_at_result(&registry, "su-wrap", 0, true).await, "a result in the same instant waits");
    assert_eq!(steer_turns::release(&registry, "su-wrap", 0, false).await, Release::Idle);

    assert_eq!(report(&registry, "su-wrap", 0, true, &id).await, None, "no held copy, no late event");
    assert!(!unwaited(&registry, "su-wrap", SteerUnwaited::wrap_up_in_flight).await);
    assert!(!steer_turns::hold_at_result(&registry, "su-wrap", 0, true).await);
}

/// The drain needs an `AppHandle`, so its wiring is checked in the source: the
/// late report follows RV-08's count, and goes to the log and the windows.
#[test]
fn the_drain_reports_a_late_steer() {
    let drain = include_str!("sidecar/drain_line.rs").replace("\r\n", "\n");
    let taken = drain.find("crate::runs::steer_turns::on_taken(&registry, &run_id, generation)").unwrap();
    let report = drain.find("if let Some(id) = super::steer_outcome::on_report(&registry, &run_id, generation, &log_buf, taken, v).await {").unwrap();
    assert!(taken < report);
    let arm = &drain[report..report + drain[report..].find("\n                            }\n").unwrap()];
    assert!(arm.contains("watchdog_line(&app, &log_buf, &remote_bus, &run_id, \"warn\", crate::runs::steer_unwaited::DELIVERED_LATE).await;"));
    assert!(arm.contains("crate::runs::steer_unwaited::emit_late(&app, &run_id, &id);"));
}
