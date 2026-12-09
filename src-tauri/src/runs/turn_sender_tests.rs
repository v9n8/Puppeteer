//! The Conductor turn origin against stand-in sidecars: a paired device's turn
//! is in flight (origin remote) and the desktop sends. Only a prompt line that
//! reaches the sidecar as the desktop's turn makes it local.

use super::*;
use crate::commands::runs::send_user_message_inner;
use crate::conductor::relay_origin::{mark, remote_turn};
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::codex_mode_origin::{from_remote, sent};
use crate::runs::queued_turn::start_queued_prompt;
use crate::runs::stdin_writer::queued_tests::{busy_with, dead, message, run_db, running, stalled};
use crate::runs::{QueuedPrompt, RunRegistry, TurnGate};

/// Run `run_id` live behind a sidecar that reads like `cat` (writes complete),
/// with a paired device's turn in flight.
async fn live(run_id: &str, gate: TurnGate) -> (sqlx::SqlitePool, RunRegistry, Echo) {
    let db = run_db(run_id).await;
    let registry = crate::runs::new_registry();
    let echo = insert_live(&registry, run_id, gate).await;
    mark(run_id, true).await;
    (db, registry, echo)
}

async fn desktop_send(db: &sqlx::SqlitePool, registry: &RunRegistry, run_id: &str, text: &str) -> Result<Option<i64>, String> {
    sent(false, run_id, send_user_message_inner(db, registry, message(run_id, text), true)).await
}

async fn remote(db: &sqlx::SqlitePool, run_id: &str) -> bool {
    remote_turn(db, run_id).await
}

fn waiting(text: &str, sender: Option<Sender>) -> QueuedPrompt {
    QueuedPrompt { text: text.into(), images: Vec::new(), quote_set: None, sender }
}

#[test]
fn origin_after_table() {
    use SendOutcome::{Queued, Written};
    assert_eq!(origin_after(Some(Sender::Desktop), Written, false), Some(false));
    assert_eq!(origin_after(Some(Sender::Desktop), Written, true), Some(false));
    assert_eq!(origin_after(Some(Sender::Desktop), Queued, false), None, "not written yet");
    assert_eq!(origin_after(Some(Sender::Desktop), Queued, true), None);
    assert_eq!(origin_after(Some(Sender::Device), Written, true), Some(true));
    assert_eq!(origin_after(Some(Sender::Device), Queued, true), Some(true), "the strict side needs no confirmation");
    assert_eq!(origin_after(Some(Sender::Device), Written, false), None, "marked when sent");
    for outcome in [Written, Queued] {
        for queued_start in [false, true] {
            assert_eq!(origin_after(None, outcome, queued_start), None, "the app's own turn");
        }
    }
}

#[tokio::test]
async fn a_written_desktop_send_marks_local() {
    let (db, registry, _echo) = live("ts-written", TurnGate::default()).await;
    assert!(remote(&db, "ts-written").await);
    assert!(desktop_send(&db, &registry, "ts-written", "hi").await.is_ok());
    assert!(!remote(&db, "ts-written").await);
}

#[tokio::test]
async fn a_failed_desktop_send_leaves_the_origin() {
    let (db, registry, _echo) = running("ts-failed", TurnGate::default(), dead()).await;
    mark("ts-failed", true).await;
    let err = desktop_send(&db, &registry, "ts-failed", "gone").await.unwrap_err();
    assert!(err.starts_with("write stdin:"), "{err}");
    assert!(remote(&db, "ts-failed").await, "the write failed");

    let (db, registry, _echo) = live("ts-empty", TurnGate::default()).await;
    assert_eq!(desktop_send(&db, &registry, "ts-empty", "  ").await, Err("empty message".into()));
    assert!(remote(&db, "ts-empty").await);

    let db = run_db("ts-gone").await;
    mark("ts-gone", true).await;
    assert!(desktop_send(&db, &crate::runs::new_registry(), "ts-gone", "hi").await.is_err());
    assert!(remote(&db, "ts-gone").await, "the session is not active");
}

#[tokio::test]
async fn a_queued_desktop_send_marks_local_only_when_it_starts() {
    let (db, registry, _echo) = live("ts-queued", busy_with(&[])).await;
    assert_eq!(desktop_send(&db, &registry, "ts-queued", "next").await, Ok(None));
    assert!(remote(&db, "ts-queued").await, "the paired device's turn still runs");
    assert_eq!(start_queued_prompt(&db, &registry, "ts-queued", 0).await, (true, 0));
    assert!(!remote(&db, "ts-queued").await, "the desktop's turn started");
}

#[tokio::test]
async fn queued_prompts_start_with_their_own_sender() {
    let (db, registry, _echo) = live("ts-order", busy_with(&[])).await;
    mark("ts-order", false).await;
    assert_eq!(desktop_send(&db, &registry, "ts-order", "desktop").await, Ok(None));
    let phone = from_remote("ts-order", send_user_message_inner(&db, &registry, message("ts-order", "phone"), true)).await;
    assert_eq!(phone, Ok(None));
    assert!(remote(&db, "ts-order").await, "a paired device's send is marked at once");

    assert_eq!(start_queued_prompt(&db, &registry, "ts-order", 0).await, (true, 0));
    assert!(!remote(&db, "ts-order").await, "the desktop's prompt started");
    assert_eq!(start_queued_prompt(&db, &registry, "ts-order", 0).await, (true, 0));
    assert!(remote(&db, "ts-order").await, "the paired device's prompt started");
}

#[tokio::test]
async fn a_queued_prompt_that_never_starts_changes_nothing() {
    let (db, registry, _echo) = live("ts-never", busy_with(&[])).await;
    assert_eq!(desktop_send(&db, &registry, "ts-never", "later").await, Ok(None));
    assert_eq!(start_queued_prompt(&db, &registry, "ts-never", 1).await, (false, 0), "another generation");
    assert!(remote(&db, "ts-never").await);

    let mut gate = busy_with(&[]);
    gate.queued.push_back(waiting("lost", Some(Sender::Desktop)));
    let (db, registry, _echo) = running("ts-never-dead", gate, dead()).await;
    mark("ts-never-dead", true).await;
    assert_eq!(start_queued_prompt(&db, &registry, "ts-never-dead", 0).await, (false, 1), "the session ended");
    assert!(remote(&db, "ts-never-dead").await);
}

#[tokio::test]
async fn an_ack_timeout_does_not_mark_local() {
    let (input, _reader) = stalled();
    let (db, registry, _echo) = running("ts-stall", TurnGate::default(), input).await;
    mark("ts-stall", true).await;
    assert!(desktop_send(&db, &registry, "ts-stall", "slow").await.is_ok());
    assert!(remote(&db, "ts-stall").await, "not written yet");

    let (input, _reader) = stalled();
    let mut gate = busy_with(&[]);
    gate.queued.push_back(waiting("slow start", Some(Sender::Desktop)));
    let (db, registry, _echo) = running("ts-stall-queued", gate, input).await;
    mark("ts-stall-queued", true).await;
    assert_eq!(start_queued_prompt(&db, &registry, "ts-stall-queued", 0).await, (true, 0));
    assert!(remote(&db, "ts-stall-queued").await, "its start is not written yet");
}

#[tokio::test]
async fn the_apps_own_turns_change_nothing() {
    let (db, registry, _echo) = live("ts-app", TurnGate::default()).await;
    send_user_message_inner(&db, &registry, message("ts-app", "wake"), false).await.unwrap();
    assert!(remote(&db, "ts-app").await, "a direct send");
    send_user_message_inner(&db, &registry, message("ts-app", "report"), false).await.unwrap();
    assert!(remote(&db, "ts-app").await, "queued behind its own turn");
    assert_eq!(start_queued_prompt(&db, &registry, "ts-app", 0).await, (true, 0));
    assert!(remote(&db, "ts-app").await, "and started");

    let (db, registry, _echo) = live("ts-app-local", busy_with(&[])).await;
    mark("ts-app-local", false).await;
    let phone = from_remote("ts-app-local", send_user_message_inner(&db, &registry, message("ts-app-local", "x"), true)).await;
    assert_eq!(phone, Ok(None));
    assert!(remote(&db, "ts-app-local").await, "a paired device's send still marks remote at once");
}
