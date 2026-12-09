//! `steer_run` against a stand-in sidecar that echoes like `cat`: what reaches
//! the engine comes back on its stdout, and the test plays the sidecar's
//! verdict through the drain's handler (`steer_outcome::on_report`).

use super::*;
use crate::runs::bg_tasks::stop_tests::insert_live;
use crate::runs::stand_in::Echo;
use crate::runs::stdin_writer::queued_tests::{dead, log_of, message, run_db, running};
use std::time::Duration;
use tokio::task::JoinHandle;

async fn live(busy: bool) -> (Db, RunRegistry, Echo) {
    let db = run_db("r1").await;
    let registry = crate::runs::new_registry();
    let out = insert_live(&registry, "r1", TurnGate { busy, ..Default::default() }).await;
    (db, registry, out)
}

fn steer(db: &Db, registry: &RunRegistry, text: &str) -> JoinHandle<Result<SteerOutcome, String>> {
    let (db, registry, payload) = (db.clone(), registry.clone(), message("r1", text));
    tokio::spawn(async move { steer_run_inner(&db, &registry, payload).await })
}

async fn next_line(out: &mut Echo) -> Option<serde_json::Value> {
    let line = tokio::time::timeout(Duration::from_millis(300), out.next_line()).await.ok()?.ok()??;
    serde_json::from_str(&line).ok()
}

async fn log_buf(registry: &RunRegistry) -> Arc<TokioMutex<LogBuf>> {
    registry.lock().await.get("r1").unwrap().log_buf.clone()
}

/// The sidecar's verdict on the steer `sent`, as the drain of `generation` gets it.
async fn report(registry: &RunRegistry, generation: u64, taken: bool, sent: &serde_json::Value) {
    let kind = if taken { "_puppeteer_steered" } else { "_puppeteer_steer_refused" };
    let line = serde_json::json!({ "type": kind, "id": sent["id"], "text": sent["text"], "images": sent["images"] });
    steer_outcome::on_report(registry, "r1", generation, &log_buf(registry).await, taken, &line).await;
}

async fn outcome(task: JoinHandle<Result<SteerOutcome, String>>) -> Result<SteerOutcome, String> {
    tokio::time::timeout(Duration::from_secs(5), task).await.expect("the steer got its verdict").unwrap()
}

// The sidecar decides whether a steer lands (Codex refuses one with no turn
// to steer), so handing it over logs nothing yet: the drain logs it when the
// sidecar reports `_puppeteer_steered`, and only then does the sender hear it landed.
#[tokio::test]
async fn a_steer_reaches_the_engine_but_is_not_logged_until_it_takes_it() {
    let (db, registry, mut out) = live(true).await;
    let task = steer(&db, &registry, "use tabs");
    let sent = next_line(&mut out).await.expect("the steer reached the engine");
    assert_eq!((sent["type"].as_str(), sent["text"].as_str()), (Some("steer"), Some("use tabs")));
    assert!(uuid::Uuid::parse_str(sent["id"].as_str().unwrap()).is_ok());
    assert!(log_of(&registry, "r1").await.is_empty());
    assert!(!task.is_finished());

    report(&registry, 0, true, &sent).await;
    assert_eq!(outcome(task).await, Ok(SteerOutcome::Steered));
    assert_eq!(log_of(&registry, "r1").await, steer_log_line("use tabs", &[]));
}

#[tokio::test]
async fn a_refused_steer_is_told_to_its_sender_and_nothing_follows() {
    let (db, registry, mut out) = live(true).await;
    let task = steer(&db, &registry, "use tabs");
    let sent = next_line(&mut out).await.unwrap();
    report(&registry, 0, false, &sent).await;
    assert_eq!(outcome(task).await, Ok(SteerOutcome::Refused));
    assert!(log_of(&registry, "r1").await.is_empty());
    assert!(registry.lock().await.get("r1").unwrap().turn_gate.queued.is_empty());
    assert!(next_line(&mut out).await.is_none());
}

#[tokio::test]
async fn each_steer_gets_its_own_verdict() {
    let (db, registry, mut out) = live(true).await;
    let (first, second) = (steer(&db, &registry, "first"), steer(&db, &registry, "second"));
    let mut sent = [next_line(&mut out).await.unwrap(), next_line(&mut out).await.unwrap()];
    sent.sort_by_key(|s| s["text"].as_str().unwrap().to_string());
    report(&registry, 0, true, &sent[0]).await;
    report(&registry, 0, false, &sent[1]).await;
    assert_eq!((outcome(first).await, outcome(second).await), (Ok(SteerOutcome::Steered), Ok(SteerOutcome::Refused)));
    assert_eq!(log_of(&registry, "r1").await, steer_log_line("first", &[]));
}

#[tokio::test]
async fn a_session_gone_before_the_verdict_reads_as_refused() {
    let (db, registry, mut out) = live(true).await;
    let task = steer(&db, &registry, "use tabs");
    next_line(&mut out).await.unwrap();
    registry.lock().await.remove("r1");
    assert_eq!(outcome(task).await, Ok(SteerOutcome::Refused));
}

#[tokio::test]
async fn a_report_that_names_no_waiting_steer_settles_nothing() {
    let (db, registry, mut out) = live(true).await;
    let task = steer(&db, &registry, "use tabs");
    let sent = next_line(&mut out).await.unwrap();

    // No id: logged when taken, nothing settled.
    let no_id = serde_json::json!({ "type": "_puppeteer_steered", "text": "wrap up" });
    steer_outcome::on_report(&registry, "r1", 0, &log_buf(&registry).await, true, &no_id).await;
    assert_eq!(log_of(&registry, "r1").await, steer_log_line("wrap up", &[]));
    // An unknown id, or a report from another spawn of the run.
    report(&registry, 0, false, &serde_json::json!({ "id": "not-a-steer" })).await;
    report(&registry, 1, false, &sent).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!task.is_finished());

    report(&registry, 0, true, &sent).await;
    assert_eq!(outcome(task).await, Ok(SteerOutcome::Steered));
}

// A live session whose turn is over: nothing goes to the engine (Claude would
// start an untracked turn, Codex would refuse it); the sender sends a follow-up.
#[tokio::test]
async fn with_no_turn_in_flight_nothing_is_written() {
    let (db, registry, mut out) = live(false).await;
    assert_eq!(steer_run_inner(&db, &registry, message("r1", "use tabs")).await, Ok(SteerOutcome::NoTurn));
    assert!(next_line(&mut out).await.is_none());
    assert!(log_of(&registry, "r1").await.is_empty());
    let reg = registry.lock().await;
    let gate = &reg.get("r1").unwrap().turn_gate;
    assert!(!gate.busy && gate.steer_waiters.is_empty());
}

// The session is over (its input closed, or the run no longer registered):
// nothing is written, and the sender resumes it with a follow-up.
#[tokio::test]
async fn a_session_that_is_over_reads_as_ended() {
    let (db, registry, mut out) = live(true).await;
    registry.lock().await.get_mut("r1").unwrap().stdin = None;
    assert_eq!(steer_run_inner(&db, &registry, message("r1", "use tabs")).await, Ok(SteerOutcome::Ended));
    assert!(next_line(&mut out).await.is_none());
    registry.lock().await.remove("r1");
    assert_eq!(steer_run_inner(&db, &registry, message("r1", "use tabs")).await, Ok(SteerOutcome::Ended));
}

// The sidecar exited mid-turn but `drain_end` has not removed its entry yet:
// the write fails on the dead pipe. That is a session over, not a failed send.
#[tokio::test]
async fn a_steer_to_an_input_that_died_reads_as_ended() {
    let gate = TurnGate { busy: true, ..Default::default() };
    let (db, registry, _echo) = running("r1", gate, dead()).await;
    assert_eq!(steer_run_inner(&db, &registry, message("r1", "use tabs")).await, Ok(SteerOutcome::Ended));
    assert!(registry.lock().await.get("r1").unwrap().turn_gate.steer_waiters.is_empty());
    assert!(log_of(&registry, "r1").await.is_empty());
}

// The window names its steer, so a late `run:steer_late` finds its held copy;
// anything but a UUID is replaced.
#[tokio::test]
async fn a_steer_id_from_the_window_is_used() {
    let (db, registry, mut out) = live(true).await;
    let chosen = uuid::Uuid::new_v4().to_string();
    for (given, kept) in [(Some(chosen.as_str()), true), (Some("not-a-uuid"), false), (None, false)] {
        let (db2, registry2, given_owned) = (db.clone(), registry.clone(), given.map(str::to_string));
        let task = tokio::spawn(async move { steer_run_as(&db2, &registry2, message("r1", "use tabs"), given_owned.as_deref()).await });
        let sent = next_line(&mut out).await.unwrap();
        let id = sent["id"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok(), "{given:?}");
        assert_eq!(id == chosen, kept, "{given:?}");
        report(&registry, 0, true, &sent).await;
        assert_eq!(outcome(task).await, Ok(SteerOutcome::Steered));
    }
}

// A repeated window id must not replace the first steer's waiter: the repeat
// is sent under a fresh id and each sender hears its own verdict.
#[tokio::test]
async fn a_steer_id_given_twice_keeps_the_first_waiter() {
    let (db, registry, mut out) = live(true).await;
    let chosen = uuid::Uuid::new_v4().to_string();
    let spawn = |text: &'static str| {
        let (db, registry, chosen) = (db.clone(), registry.clone(), chosen.clone());
        tokio::spawn(async move { steer_run_as(&db, &registry, message("r1", text), Some(chosen.as_str())).await })
    };
    let first = spawn("use tabs");
    let sent1 = next_line(&mut out).await.unwrap();
    let second = spawn("use spaces");
    let sent2 = next_line(&mut out).await.unwrap();
    assert_eq!(sent1["id"].as_str(), Some(chosen.as_str()));
    assert_ne!(sent2["id"], sent1["id"]);
    assert!(uuid::Uuid::parse_str(sent2["id"].as_str().unwrap()).is_ok());

    report(&registry, 0, true, &sent1).await;
    report(&registry, 0, false, &sent2).await;
    assert_eq!(outcome(first).await, Ok(SteerOutcome::Steered));
    assert_eq!(outcome(second).await, Ok(SteerOutcome::Refused));
}
