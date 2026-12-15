//! A steer whose sender stopped waiting (`steer_outcome::wait_within` ran out)
//! keeps its quotes until the engine's late verdict, played the way
//! `steer_run` and the drain meet it.

use super::tests::{mixed_quotes, records};
use super::*;
use crate::runs::bg_tasks::stop_tests::insert_live;
use crate::runs::stdin_writer::queued_tests::{log_of, run_db};
use crate::runs::steer_outcome::{self, SteerVerdict};
use serde_json::json;
use std::time::Duration;

/// A busy run whose steer `id` carries quotes and whose backstop already ran out.
async fn timed_out(run_id: &str, id: &str) -> (Db, RunRegistry, crate::runs::stand_in::Echo) {
    let db = run_db(run_id).await;
    let registry = crate::runs::new_registry();
    let echo = insert_live(&registry, run_id, TurnGate { busy: true, ..Default::default() }).await;
    let cand = candidate(&db, run_id, None, mixed_quotes(run_id)).await.unwrap();
    let rx = {
        let mut reg = registry.lock().await;
        let gate = &mut reg.get_mut(run_id).unwrap().turn_gate;
        let rx = steer_outcome::expect(gate, id);
        register(gate, id, cand, &db);
        rx
    };
    let told = steer_outcome::wait_within(&registry, run_id, 0, id, rx, Duration::from_millis(10)).await;
    assert_eq!(told, SteerVerdict::Refused, "the sender gave up");
    assert_eq!(registry.lock().await.get(run_id).unwrap().turn_gate.steer_quotes.pending.len(), 1, "kept for a late verdict");
    (db, registry, echo)
}

async fn report(registry: &RunRegistry, run_id: &str, taken: bool, id: &str) -> Option<String> {
    let log_buf = registry.lock().await.get(run_id).unwrap().log_buf.clone();
    let kind = if taken { "_puppeteer_steered" } else { "_puppeteer_steer_refused" };
    let line = json!({ "type": kind, "id": id, "text": "> alpha\n\nuse tabs", "images": [] });
    steer_outcome::on_report(registry, run_id, 0, &log_buf, taken, &line).await
}

#[tokio::test]
async fn a_late_taken_steer_saves_its_quotes_and_logs_once() {
    let run = format!("sql-{}", uuid::Uuid::new_v4());
    let (db, registry, _echo) = timed_out(&run, "s1").await;
    assert_eq!(report(&registry, &run, true, "s1").await.as_deref(), Some("s1"), "the drain reports it late");
    let rows = quotes::of_run(&db, &run).await.unwrap();
    assert_eq!(rows.len(), 4);
    let logged = records(&log_of(&registry, &run).await);
    assert_eq!(logged.len(), 1);
    assert_eq!((logged[0]["steer_id"].as_str(), logged[0]["quote_set"].as_str()), (Some("s1"), Some(rows[0].quote_set.as_str())));
    assert!(logged[0].get("turn").is_none());
    assert_eq!(crate::runs::live_records::take_prompts(&run), logged, "pushed to the windows once");

    assert_eq!(report(&registry, &run, true, "s1").await, None, "a repeat is not late again");
    assert_eq!(records(&log_of(&registry, &run).await).len(), 1);
    assert_eq!(quotes::of_run(&db, &run).await.unwrap().len(), 4);
    assert!(crate::runs::live_records::take_prompts(&run).is_empty());
}

#[tokio::test]
async fn a_late_refusal_saves_nothing() {
    let run = format!("sql-{}", uuid::Uuid::new_v4());
    let (db, registry, _echo) = timed_out(&run, "s1").await;
    assert_eq!(report(&registry, &run, false, "s1").await, None);
    assert!(quotes::of_run(&db, &run).await.unwrap().is_empty());
    assert!(log_of(&registry, &run).await.is_empty());
    assert!(registry.lock().await.get(&run).unwrap().turn_gate.steer_quotes.pending.is_empty());
}
