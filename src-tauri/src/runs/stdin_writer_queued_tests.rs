//! A send whose ack times out is queued, not failed: every caller of
//! `write_run_stdin` carries on as if the line were written. A dead input
//! still fails as before.

use super::{SidecarInput, StallHook};
use crate::commands::runs::{
    respond_permission_inner, send_user_message_inner, steer_run_inner, RespondPermissionPayload,
    SendUserMessagePayload, SteerOutcome,
};
use crate::runs::broker::audit::{capture, Origin};
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::permission::{self, PermissionRequestEvent};
use crate::runs::queued_turn::start_queued_prompt;
use crate::runs::{QueuedPrompt, RunRegistry, TurnGate};
use std::time::Duration;

fn no_hook() -> StallHook {
    Box::new(|_| {})
}

/// A sidecar that never reads: the 1-byte pipe fills on the first line, so
/// no write completes and no ack comes. The reader is returned so the pipe
/// stays open (a write error would be a failure, not a stall).
pub(crate) fn stalled() -> (SidecarInput, tokio::io::DuplexStream) {
    let (writer, reader) = tokio::io::duplex(1);
    let input = SidecarInput::spawn(writer, no_hook()).with_ack_timeout(Duration::from_millis(100));
    (input, reader)
}

/// A sidecar that exited: its pipe is closed, so the write fails.
pub(crate) fn dead() -> SidecarInput {
    let (writer, reader) = tokio::io::duplex(64);
    drop(reader);
    SidecarInput::spawn(writer, no_hook()).with_ack_timeout(Duration::from_millis(100))
}

/// A live run `run_id` (DB row + registry entry) whose input is `input`.
/// The echo child behind the entry is killed on drop, so a failing test
/// leaves no process behind.
pub(crate) async fn running(run_id: &str, gate: TurnGate, input: SidecarInput) -> (sqlx::SqlitePool, RunRegistry, Echo) {
    let db = run_db(run_id).await;
    let registry = crate::runs::new_registry();
    let echo = insert_live(&registry, run_id, gate).await;
    registry.lock().await.get_mut(run_id).unwrap().stdin = Some(input);
    (db, registry, echo)
}

/// A DB holding the running session `run_id` of a project.
pub(crate) async fn run_db(run_id: &str) -> sqlx::SqlitePool {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let dir = std::env::temp_dir().join(format!("puppeteer-queued-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(dir.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, 'p1', 'session', 'running', 'c')")
        .bind(run_id)
        .execute(&db)
        .await
        .unwrap();
    db
}

pub(crate) fn busy_with(queued: &[&str]) -> TurnGate {
    let mut gate = TurnGate { busy: true, ..Default::default() };
    for text in queued {
        gate.queued.push_back(QueuedPrompt { text: text.to_string(), images: Vec::new(), quote_set: None, sender: None });
    }
    gate
}

pub(crate) fn message(run_id: &str, text: &str) -> SendUserMessagePayload {
    SendUserMessagePayload {
        run_id: run_id.into(),
        content: text.into(),
        images: Vec::new(),
        override_budget: true,
        quotes: Vec::new(),
        quote_set: None,
    }
}

pub(crate) async fn log_of(registry: &RunRegistry, run_id: &str) -> String {
    let buf = registry.lock().await.get(run_id).unwrap().log_buf.clone();
    let log = buf.lock().await.pending().to_owned();
    log
}

pub(crate) async fn gate_of(registry: &RunRegistry, run_id: &str) -> (bool, usize, bool) {
    let reg = registry.lock().await;
    let gate = &reg.get(run_id).unwrap().turn_gate;
    (gate.busy, gate.queued.len(), gate.prompt_at.is_some())
}

#[tokio::test]
async fn a_follow_up_whose_ack_times_out_is_sent() {
    let (input, _reader) = stalled();
    let (db, registry, _echo) = running("aq-follow", TurnGate::default(), input).await;
    send_user_message_inner(&db, &registry, message("aq-follow", "slow"), false).await.unwrap();
    assert!(log_of(&registry, "aq-follow").await.contains("slow"), "logged as sent");
    let (busy, _, prompt_at) = gate_of(&registry, "aq-follow").await;
    assert!(busy, "its turn holds the gate: the next follow-up waits for it");
    assert!(prompt_at);
}

#[tokio::test]
async fn a_queued_prompt_whose_ack_times_out_starts_not_lost() {
    let (input, _reader) = stalled();
    let (db, registry, _echo) = running("aq-queued", busy_with(&["first", "second"]), input).await;
    assert_eq!(start_queued_prompt(&db, &registry, "aq-queued", 0).await, (true, 0));
    assert!(log_of(&registry, "aq-queued").await.contains("first"));
    // "second" still waits for "first"'s turn to end.
    assert_eq!(gate_of(&registry, "aq-queued").await, (true, 1, true));
}

#[tokio::test]
async fn a_follow_up_to_a_dead_input_fails_and_frees_the_turn() {
    let (db, registry, _echo) = running("aq-dead-follow", TurnGate::default(), dead()).await;
    let err = send_user_message_inner(&db, &registry, message("aq-dead-follow", "gone"), false)
        .await
        .unwrap_err();
    assert!(err.starts_with("write stdin:"), "{err}");
    assert!(!gate_of(&registry, "aq-dead-follow").await.0, "busy released");
    assert!(log_of(&registry, "aq-dead-follow").await.is_empty());
}

#[tokio::test]
async fn a_queued_prompt_to_a_dead_input_is_lost() {
    let (db, registry, _echo) = running("aq-dead-queued", busy_with(&["late"]), dead()).await;
    assert_eq!(start_queued_prompt(&db, &registry, "aq-dead-queued", 0).await, (false, 1));
    assert!(log_of(&registry, "aq-dead-queued").await.is_empty());
}

#[tokio::test]
async fn a_permission_answer_whose_ack_times_out_is_not_shown_again() {
    let (lines, _guard) = capture::start();
    let (input, _reader) = stalled();
    let registry = crate::runs::new_registry();
    let _echo = insert_live(&registry, "aq-perm", TurnGate::default()).await;
    registry.lock().await.get_mut("aq-perm").unwrap().stdin = Some(input);
    permission::track_pending(
        PermissionRequestEvent {
            run_id: "aq-perm".into(),
            request_id: "req-1".into(),
            tool_name: "Bash".into(),
            tool_input: serde_json::json!({ "command": "ls" }),
            ..Default::default()
        },
        None,
    );
    let payload = RespondPermissionPayload {
        run_id: "aq-perm".into(),
        request_id: "req-1".into(),
        decision: "allow".into(),
        reason: None,
        answers: None,
        picks: None,
        response: None,
        remember: false,
        auto_rule: false,
    };
    let approvals = crate::runs::new_broker_approvals();
    let result = respond_permission_inner(&registry, &approvals, payload, Origin::Local).await;
    let restored = permission::peek_pending("aq-perm", "req-1").is_some();
    permission::clear_pending("aq-perm", 0);
    assert!(result.is_ok(), "{result:?}");
    assert!(!restored, "the answer is queued for delivery: the prompt is not shown again");
    assert_eq!(lines.tool_records("aq-perm").len(), 1, "audited once, as answered");
}

#[tokio::test]
async fn a_steer_whose_ack_times_out_counts_as_activity() {
    let (input, _reader) = stalled();
    let (db, registry, _echo) = running("aq-steer", busy_with(&[]), input).await;
    let (db2, registry2) = (db.clone(), registry.clone());
    // It then waits for the engine's verdict, which this sidecar never gives.
    let steer = tokio::spawn(async move { steer_run_inner(&db2, &registry2, message("aq-steer", "use tabs")).await });
    let stamped = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let at: Option<String> = sqlx::query_scalar("SELECT last_activity_at FROM runs WHERE id = 'aq-steer'")
                .fetch_one(&db)
                .await
                .unwrap();
            if at.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert!(stamped.await.is_ok(), "stamped once queued");
    // The drain logs a steer once the engine takes it, never the send.
    assert!(log_of(&registry, "aq-steer").await.is_empty());
    registry.lock().await.remove("aq-steer");
    assert_eq!(steer.await.unwrap(), Ok(SteerOutcome::Refused));
}
