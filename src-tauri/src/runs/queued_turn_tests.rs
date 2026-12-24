//! The drain hands a queued follow-up off and never waits for its snapshot or
//! its write, so it keeps reading a sidecar that floods stdout. The handed-off
//! starts still go out in order, only to the drain's own session, and what
//! never got there is counted at the drain's end.

use super::QueuedStarts;
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::commands::runs::send_user_message_inner;
use crate::runs::stdin_writer::queued_tests::{busy_with, gate_of, log_of, message, run_db, running};
use crate::runs::stdin_writer::SidecarInput;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::timeout;

const SHORT: Duration = Duration::from_secs(1);

/// A sidecar that never reads its stdin, with the real 30 s ack: whoever
/// waits for the write's ack waits that long. The reader keeps the pipe open.
fn not_reading() -> (SidecarInput, tokio::io::DuplexStream) {
    let (writer, reader) = tokio::io::duplex(1);
    (SidecarInput::spawn(writer, Box::new(|_| {})), reader)
}

/// The text of the next prompt that reached the echo engine, if one comes soon.
async fn echoed(echo: &mut Echo) -> Option<String> {
    let line = timeout(Duration::from_millis(300), echo.next_line()).await.ok()?.ok()??;
    let v: serde_json::Value = serde_json::from_str(&line).ok()?;
    v["text"].as_str().map(str::to_string)
}

/// The sidecar fills its stdout pipe while its stdin is not read: the start at
/// the turn's end returns at once and every line is read without a stall.
#[tokio::test]
async fn a_queued_start_never_holds_up_reading_a_flooding_sidecar() {
    const LINES: usize = 10_000;
    let (input, _stdin) = not_reading();
    let (db, registry, _echo) = running("qs-flood", busy_with(&["next"]), input).await;
    let (mut stdout, drain_end) = tokio::io::duplex(4096);
    let flood = tokio::spawn(async move {
        for n in 0..LINES {
            stdout.write_all(format!("{{\"type\":\"assistant\",\"n\":{n}}}\n").as_bytes()).await.unwrap();
        }
    });
    let mut lines = BufReader::new(drain_end).lines();
    let mut starts = QueuedStarts::default();
    let mut read = 0;
    while let Some(_line) = timeout(SHORT, lines.next_line()).await.expect("a read stalled").unwrap() {
        read += 1;
        if read == 1 {
            // The turn's `result`: the drain starts the follow-up.
            let started = timeout(SHORT, starts.start_queued_turn(&db, &registry, "qs-flood", 0)).await;
            assert_eq!(started, Ok(true), "the start waited for the write");
        }
    }
    assert_eq!(read, LINES);
    timeout(SHORT, flood).await.expect("the sidecar was never blocked for long").unwrap();
}

/// What the turn-end decisions read is settled before the start returns: the
/// follow-up is taken and the gate held for it; its write is still pending.
#[tokio::test]
async fn a_start_hands_off_before_the_snapshot_and_the_write() {
    let (input, _stdin) = not_reading();
    let (db, registry, _echo) = running("qs-handoff", busy_with(&["a", "b"]), input).await;
    let mut starts = QueuedStarts::default();
    let started = timeout(SHORT, starts.start_queued_turn(&db, &registry, "qs-handoff", 0)).await;
    assert_eq!(started, Ok(true), "the start waited for the write");
    assert_eq!(gate_of(&registry, "qs-handoff").await, (true, 1, false));
    // The mark comes after a DB read and the prompt build, which can be slow on a loaded machine.
    let marked = timeout(Duration::from_secs(5), async {
        while !gate_of(&registry, "qs-handoff").await.2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert!(marked.await.is_ok(), "the turn's mark is set before the write");
    assert!(log_of(&registry, "qs-handoff").await.is_empty(), "its write has no ack yet");

    // Nothing waits: no turn comes, the gate is free.
    let (input, _stdin) = not_reading();
    let (db, registry, _echo) = running("qs-none", busy_with(&[]), input).await;
    assert!(!QueuedStarts::default().start_queued_turn(&db, &registry, "qs-none", 0).await);
    assert_eq!(gate_of(&registry, "qs-none").await, (false, 0, false));

    // A Stop waits: nothing starts, the follow-up is left for the lost count.
    let (input, _stdin) = not_reading();
    let (db, registry, _echo) = running("qs-stopping", busy_with(&["a"]), input).await;
    registry.lock().await.get_mut("qs-stopping").unwrap().turn_gate.stopping = true;
    assert!(!QueuedStarts::default().start_queued_turn(&db, &registry, "qs-stopping", 0).await);
    assert_eq!(gate_of(&registry, "qs-stopping").await, (true, 1, false));

    // Another generation's entry is not the drain's to start.
    let (input, _stdin) = not_reading();
    let (db, registry, _echo) = running("qs-other", busy_with(&["a"]), input).await;
    registry.lock().await.get_mut("qs-other").unwrap().generation = 1;
    assert!(!QueuedStarts::default().start_queued_turn(&db, &registry, "qs-other", 0).await);
    assert_eq!(gate_of(&registry, "qs-other").await, (true, 1, false));
}

/// Two starts handed off close together reach the engine and the log in the
/// order they were taken: the second waits for the first's delivery.
#[tokio::test]
async fn back_to_back_starts_reach_the_engine_in_pop_order() {
    let db = run_db("qs-order").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-order", busy_with(&["a", "b"])).await;
    let log_buf = registry.lock().await.get("qs-order").unwrap().log_buf.clone();
    // The first delivery stops at its log line until this is released.
    let held = log_buf.lock().await;
    let mut starts = QueuedStarts::default();
    for _ in ["a", "b"] {
        let started = timeout(SHORT, starts.start_queued_turn(&db, &registry, "qs-order", 0)).await;
        assert_eq!(started, Ok(true), "the start waited for the delivery");
    }
    assert_eq!(echoed(&mut echo).await.as_deref(), Some("a"));
    assert_eq!(echoed(&mut echo).await, None, "b waits for a's delivery");
    drop(held);
    assert_eq!(echoed(&mut echo).await.as_deref(), Some("b"));
    assert_eq!(timeout(SHORT, starts.finish()).await, Ok(0));
    let log = log_of(&registry, "qs-order").await;
    let texts: Vec<_> = log
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["message"]["content"].clone())
        .collect();
    assert_eq!(texts, ["a", "b"]);
}

/// A turn ends (a wake turn's `result`) while a chained follow-up is not in
/// the input yet, with nothing more queued: its turn is still coming, so the
/// session stays open and the gate held. A message sent now waits behind it
/// instead of overtaking it.
#[tokio::test]
async fn a_turn_end_before_a_chained_start_is_written_keeps_the_session_for_it() {
    let db = run_db("qs-inflight").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-inflight", busy_with(&["a1", "a2"])).await;
    let log_buf = registry.lock().await.get("qs-inflight").unwrap().log_buf.clone();
    // `a1` is written but its delivery stops at its log line; `a2` waits for it.
    let held = log_buf.lock().await;
    let mut starts = QueuedStarts::default();
    assert!(starts.start_queued_turn(&db, &registry, "qs-inflight", 0).await);
    assert_eq!(echoed(&mut echo).await.as_deref(), Some("a1"));
    assert!(starts.start_queued_turn(&db, &registry, "qs-inflight", 0).await);
    let coming = timeout(SHORT, starts.start_queued_turn(&db, &registry, "qs-inflight", 0)).await;
    assert_eq!(coming, Ok(true), "a2's turn is still coming: the session stays open");
    assert!(gate_of(&registry, "qs-inflight").await.0, "the gate stays held for a2");
    let sent = send_user_message_inner(&db, &registry, message("qs-inflight", "later"), false).await;
    assert_eq!(sent, Ok(None), "queued behind a2, not sent beside it");
    drop(held);
    assert_eq!(echoed(&mut echo).await.as_deref(), Some("a2"));
    assert_eq!(timeout(SHORT, starts.finish()).await, Ok(0));
    assert_eq!(echoed(&mut echo).await, None);
    assert!(registry.lock().await.get("qs-inflight").unwrap().stdin.is_some());
    assert_eq!(gate_of(&registry, "qs-inflight").await, (true, 1, true));
    assert_eq!(log_of(&registry, "qs-inflight").await.lines().count(), 2);
}

/// Once the follow-up is in the input, a turn end may be its own (a slash
/// command answered at once, a refused Codex turn): with nothing queued it
/// frees the gate, so the session can close or take the next message.
#[tokio::test]
async fn a_turn_end_after_the_start_was_written_takes_the_normal_path() {
    let db = run_db("qs-written").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-written", busy_with(&["a1"])).await;
    let log_buf = registry.lock().await.get("qs-written").unwrap().log_buf.clone();
    // `a1` is written; its task has not finished (held at its log line).
    let held = log_buf.lock().await;
    let mut starts = QueuedStarts::default();
    assert!(starts.start_queued_turn(&db, &registry, "qs-written", 0).await);
    assert_eq!(echoed(&mut echo).await.as_deref(), Some("a1"));
    let ended = timeout(SHORT, starts.start_queued_turn(&db, &registry, "qs-written", 0)).await;
    assert_eq!(ended, Ok(false), "no turn is coming after a1's own end");
    assert!(!gate_of(&registry, "qs-written").await.0, "the gate is free");
    drop(held);
    assert_eq!(timeout(SHORT, starts.finish()).await, Ok(0));
    assert_eq!(log_of(&registry, "qs-written").await.lines().count(), 1);
}

/// The session's input closed between the hand-off and the write: the
/// follow-up never went out, the gate is freed, the drain's end counts it.
#[tokio::test]
async fn a_start_whose_input_closed_meanwhile_is_lost_at_the_end() {
    let db = run_db("qs-closed").await;
    let registry = crate::runs::new_registry();
    let _echo = insert_live(&registry, "qs-closed", busy_with(&["late"])).await;
    let mut starts = QueuedStarts::default();
    assert!(starts.start_queued_turn(&db, &registry, "qs-closed", 0).await);
    registry.lock().await.get_mut("qs-closed").unwrap().stdin.take();
    assert_eq!(timeout(SHORT, starts.finish()).await, Ok(1));
    assert_eq!(gate_of(&registry, "qs-closed").await, (false, 0, false));
    assert!(log_of(&registry, "qs-closed").await.is_empty());
}

/// A newer session took the run's entry before the delivery: it gets neither
/// the older drain's prompt nor its log line, and its gate is left alone.
#[tokio::test]
async fn a_newer_session_gets_nothing_from_an_older_drains_start() {
    let db = run_db("qs-newer").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-newer", busy_with(&["old"])).await;
    let mut starts = QueuedStarts::default();
    assert!(starts.start_queued_turn(&db, &registry, "qs-newer", 0).await);
    registry.lock().await.get_mut("qs-newer").unwrap().generation = 1;
    assert_eq!(timeout(SHORT, starts.finish()).await, Ok(1));
    assert_eq!(echoed(&mut echo).await, None);
    assert!(log_of(&registry, "qs-newer").await.is_empty());
    assert_eq!(gate_of(&registry, "qs-newer").await, (true, 0, false));
}

/// A Stop came while the start was on its way: it is told the turn ended, the
/// session's input closes, and the follow-up never goes out.
#[tokio::test]
async fn a_stop_during_the_start_ends_the_session_and_sends_nothing() {
    let db = run_db("qs-stop").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-stop", busy_with(&["after"])).await;
    let mut starts = QueuedStarts::default();
    assert!(starts.start_queued_turn(&db, &registry, "qs-stop", 0).await);
    let (ack, acked) = tokio::sync::oneshot::channel();
    {
        let mut reg = registry.lock().await;
        let gate = &mut reg.get_mut("qs-stop").unwrap().turn_gate;
        gate.stopping = true;
        gate.stop_ack = Some(ack);
    }
    assert_eq!(timeout(SHORT, starts.finish()).await, Ok(1));
    assert_eq!(timeout(SHORT, acked).await, Ok(Ok(())), "the Stop learns the turn ended");
    assert!(registry.lock().await.get("qs-stop").unwrap().stdin.is_none());
    assert_eq!(echoed(&mut echo).await, None);
    assert!(!gate_of(&registry, "qs-stop").await.0);
}

/// Both turn ends in the drain only hand the follow-up off; the one wait for
/// the deliveries is at the drain's end, before the lost count and `run:done`.
#[test]
fn the_drain_hands_queued_turns_off_and_awaits_them_only_at_its_end() {
    let src = include_str!("sidecar.rs").replace("\r\n", "\n");
    let b = &src[src.find("pub async fn drain_sidecar(").expect("drain_sidecar")..];
    let b = &b[..b.find("\n}\n").expect("end of drain_sidecar")];
    let b = &format!("{b}{}", concat!(include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n"));
    let start = "queued_starts.start_queued_turn(&db_pool, &registry, &run_id, generation)";
    assert_eq!(b.matches(start).count(), 2, "the `result` and `_puppeteer_turn_failed` arms");
    for inline in ["async fn start_queued_turn(", "start_queued_prompt(", "send_prompt(", "write_run_stdin("] {
        assert!(!b.contains(inline), "the drain delivers inline: {inline}");
    }
    let finish = b.find("queued_starts.finish().await").expect("the drain's end awaits the deliveries");
    assert!(finish < b.find("super::drain_end::lost_follow_ups(").unwrap());
    assert!(finish < b.find("run:done:").unwrap());
}

/// A queued Codex turn gets this moment's `<current_state>` like any other
/// Codex turn (`codex_turn_state`); a Claude one's line is the same bytes as
/// before.
#[tokio::test]
async fn a_queued_codex_turn_carries_the_state_and_a_claude_one_is_unchanged() {
    let db = run_db("qs-codex").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-codex", busy_with(&["codex next"])).await;
    crate::runs::codex_turn_state::track("qs-codex", 0, std::env::temp_dir());
    assert!(QueuedStarts::default().start_queued_turn(&db, &registry, "qs-codex", 0).await);
    let line = timeout(SHORT, echo.next_line()).await.unwrap().unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["text"], "codex next");
    assert!(v["state"].as_str().is_some_and(|s| s.starts_with("<current_state>\nToday: ")), "{line}");

    let db = run_db("qs-claude").await;
    let registry = crate::runs::new_registry();
    let mut echo = insert_live(&registry, "qs-claude", busy_with(&["claude next"])).await;
    assert!(QueuedStarts::default().start_queued_turn(&db, &registry, "qs-claude", 0).await);
    let line = timeout(SHORT, echo.next_line()).await.unwrap().unwrap().unwrap();
    let old = serde_json::json!({ "type": "prompt", "text": "claude next", "images": [] }).to_string();
    assert_eq!(line, old);
}
