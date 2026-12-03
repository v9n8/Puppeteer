//! CO-34: a turn opened by a prompt that writes no main-thread line (a Codex
//! turn failing at once, a CLI dying at start-up) still has a key of its
//! own, so its end reaches the conductor; a prompt queued behind a running
//! turn leaves that turn its key.
// The fixtures serve the tests that need `cat` as a stand-in sidecar, which Windows does not ship.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::collections::HashMap;

use super::*;
use crate::commands::runs::{send_user_message_inner, SendUserMessagePayload};
use crate::runs::queued_turn::start_queued_prompt;
use crate::conductor::nudge_reports::{all_read, mark_read};
use crate::conductor::worker_results::{collect, WorkerResult};
use crate::db::Db;
#[cfg(unix)]
use crate::runs::bg_tasks::stop_tests::insert_live;
use crate::runs::{RunRegistry, TurnGate};

fn t(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// A conductor and its worker `worker`, both running, in a project of their
/// own folder (`send_prompt` takes a Rewind snapshot of it).
async fn fixture(conductor: &str, worker: &str, engine: &str) -> (Db, std::path::PathBuf) {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let dir = std::env::temp_dir().join(format!("puppeteer-{worker}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', ?, '2026-01-01')")
        .bind(dir.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    for (id, of) in [(conductor, None), (worker, Some(conductor))] {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, status, created_at, conductor_run_id, last_activity_at)
             VALUES (?, 'p', 'session', ?, 'running', '2026-01-01', ?, '2026-01-02T00:00:00Z')",
        )
        .bind(id)
        .bind(engine)
        .bind(of)
        .execute(&db)
        .await
        .unwrap();
    }
    (db, dir)
}

/// `session_send` (or the user's composer) hands the live worker a prompt.
async fn send(db: &Db, registry: &RunRegistry, worker: &str, text: &str) {
    let payload = SendUserMessagePayload {
        run_id: worker.into(),
        content: text.into(),
        images: Vec::new(),
        override_budget: true,
        quotes: Vec::new(),
        quote_set: None,
    };
    send_user_message_inner(db, registry, payload, false).await.unwrap();
}

/// The worker's sidecar exited at `at`, ending `status`.
async fn exited(db: &Db, registry: &RunRegistry, worker: &str, status: &str, at: &str) {
    registry.lock().await.remove(worker);
    sqlx::query("UPDATE runs SET status = ?, finished_at = ? WHERE id = ?").bind(status).bind(at).bind(worker).execute(db).await.unwrap();
}

fn ended(worker: &str, at: &str) -> WorkerResult {
    WorkerResult { id: worker.into(), title: String::new(), status: "done".into(), finished_at: at.into(), duration_ms: None, total_tokens: None, retried: None }
}

/// M1: a Codex worker's turn n is read; `session_send` resumes it, and the
/// new turn fails at once, writing only its `result` (no line the drain
/// takes for a begin), then exits. That exit is news: the wake is not
/// skipped as read, and its card is still to draw.
#[cfg(unix)]
#[tokio::test]
async fn a_turn_failing_before_any_line_after_a_read_turn_still_wakes_the_conductor() {
    let (db, dir) = fixture("c-m1", "w-m1", "codex").await;
    let registry = crate::runs::new_registry();
    turn_began_at("w-m1", t("2026-01-03T10:00:00Z"));
    exited(&db, &registry, "w-m1", "done", "2026-01-03T10:05:00Z").await;
    mark_read("w-m1", "2026-01-03T10:05:00Z");
    assert!(all_read(&collect(&db, "c-m1", &HashMap::new()).await), "turn n is read");

    // Resumed: a new sidecar, then the prompt.
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'w-m1'").execute(&db).await.unwrap();
    let _resumed = insert_live(&registry, "w-m1", TurnGate::default()).await;
    send(&db, &registry, "w-m1", "fix the build").await;
    exited(&db, &registry, "w-m1", "failed", &stamp()).await;

    let again = collect(&db, "c-m1", &HashMap::new()).await;
    assert_eq!(again.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w-m1"]);
    assert!(!all_read(&again), "the failed turn is not taken for turn n");
    assert_eq!(crate::conductor::nudge_delivery::uncarded("c-m1", &again).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An idle worker (its sidecar up after its turn, BG-04) is read, then sent
/// a prompt; its CLI dies before writing anything. The exit is news. Had no
/// prompt gone in, the same exit would be the read turn (B1).
#[cfg(unix)]
#[tokio::test]
async fn a_worker_gone_before_its_prompted_turn_wrote_a_line_still_wakes_the_conductor() {
    let (db, dir) = fixture("c-gone-prompted", "w-gone-prompted", "claude").await;
    let registry = crate::runs::new_registry();
    turn_began_at("w-gone-prompted", t("2026-01-03T10:00:00Z"));
    let idle_end = "2026-01-03T10:05:00Z";
    let gate = TurnGate { turn_ended_at: Some(idle_end.into()), ..Default::default() };
    let _live = insert_live(&registry, "w-gone-prompted", gate).await;
    mark_read("w-gone-prompted", idle_end);
    assert!(all_read(&[ended("w-gone-prompted", &stamp())]), "an exit now would be the read turn");

    send(&db, &registry, "w-gone-prompted", "and the tests").await;
    exited(&db, &registry, "w-gone-prompted", "failed", &stamp()).await;

    let again = collect(&db, "c-gone-prompted", &HashMap::new()).await;
    assert_eq!(again.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w-gone-prompted"]);
    assert!(!all_read(&again), "the prompted turn is not the read one");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A prompt sent while the worker's turn runs waits in `TurnGate`; it goes
/// in only after that turn's end is stamped, so the key that end was read
/// under (READ, CARDED) stays. The next end has a key of its own.
#[cfg(unix)]
#[tokio::test]
async fn a_prompt_queued_behind_a_turn_leaves_that_turn_its_key() {
    let (db, dir) = fixture("c-queued-prompt", "w-queued-prompt", "claude").await;
    let registry = crate::runs::new_registry();
    turn_began("w-queued-prompt");
    let _live = insert_live(&registry, "w-queued-prompt", TurnGate { busy: true, ..Default::default() }).await;
    send(&db, &registry, "w-queued-prompt", "then the docs").await;

    let end = stamp();
    let key = of("w-queued-prompt", &end);
    mark_read("w-queued-prompt", &end);
    assert_eq!(start_queued_prompt(&db, &registry, "w-queued-prompt", 0).await, (true, 0), "written as the drain does at the end");
    assert_eq!(of("w-queued-prompt", &end), key);
    assert!(all_read(&[ended("w-queued-prompt", &end)]));
    assert_ne!(of("w-queued-prompt", &stamp()), key, "the queued prompt's turn");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A run with no turn seen (a conductor, or a worker before its first line)
/// gets nothing from a prompt: each of its ends keys by its own time.
#[test]
fn a_prompt_to_a_run_with_no_turn_seen_records_nothing() {
    prompted("tk-unseen-prompted");
    let at = stamp();
    assert_eq!(of("tk-unseen-prompted", &at), TurnKey::At(at.clone()));
}
