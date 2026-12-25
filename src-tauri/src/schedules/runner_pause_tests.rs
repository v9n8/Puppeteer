//! A schedule that fails three ticks in a row switches itself off (`pause`).

use super::super::pause::{count_failure, PAUSE_AFTER_FAILURES, REPEATED_FAILURES};
use super::super::tests::db;
use super::super::{get, set_enabled};
use super::tests::{due_schedule, switch};
use super::*;

const PAST: &str = "2020-01-01T00:00:00Z";

fn fail(_: Firing) -> std::future::Ready<Result<String, String>> {
    std::future::ready(Err("project_folder_missing: the project folder '/gone' no longer exists.".to_string()))
}

fn ok(_: Firing) -> std::future::Ready<Result<String, String>> {
    std::future::ready(Ok("run-ok".to_string()))
}

/// One tick with the schedule's slot put back in the past first.
async fn tick_due(db: &Db, id: &str, fire: fn(Firing) -> std::future::Ready<Result<String, String>>) -> TickResult {
    sqlx::query("UPDATE schedules SET next_run_at = ? WHERE id = ? AND enabled = 1").bind(PAST).bind(id).execute(db).await.unwrap();
    tick(db, Local::now(), fire).await.unwrap()
}

#[tokio::test]
async fn three_failed_ticks_in_a_row_switch_the_schedule_off() {
    let db = db().await;
    switch(&db, true).await;
    let id = due_schedule(&db, PAST).await;
    for n in 1..PAUSE_AFTER_FAILURES {
        let r = tick_due(&db, &id, fail).await;
        assert_eq!(r.failed.len(), 1);
        assert!(!r.failed[0].paused, "failure {n} only counts");
        let s = get(&db, &id).await.unwrap();
        assert!(s.enabled && s.paused_reason.is_none());
        assert_eq!(s.consecutive_failures, n);
    }
    let r = tick_due(&db, &id, fail).await;
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].paused, "the third failure's notification says it paused");
    let s = get(&db, &id).await.unwrap();
    assert!(!s.enabled);
    assert_eq!(s.paused_reason.as_deref(), Some(REPEATED_FAILURES));
    assert_eq!(s.next_run_at, None);
    assert_eq!(s.consecutive_failures, PAUSE_AFTER_FAILURES);
    assert_eq!(s.last_status.as_deref(), Some("error"), "the reason stays on the row");
    // Off now: the next tick fires nothing.
    assert!(tick(&db, Local::now(), fail).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_started_session_counts_again_from_zero() {
    let db = db().await;
    switch(&db, true).await;
    let id = due_schedule(&db, PAST).await;
    tick_due(&db, &id, fail).await;
    tick_due(&db, &id, fail).await;
    assert_eq!(tick_due(&db, &id, ok).await.fired, [id.clone()]);
    assert_eq!(get(&db, &id).await.unwrap().consecutive_failures, 0);
    tick_due(&db, &id, fail).await;
    let r = tick_due(&db, &id, fail).await;
    assert!(!r.failed[0].paused);
    let s = get(&db, &id).await.unwrap();
    assert!(s.enabled && s.paused_reason.is_none());
    assert_eq!(s.consecutive_failures, 2);
}

#[tokio::test]
async fn switching_a_paused_schedule_on_clears_the_count_and_the_reason() {
    let db = db().await;
    switch(&db, true).await;
    let id = due_schedule(&db, PAST).await;
    for _ in 0..PAUSE_AFTER_FAILURES {
        tick_due(&db, &id, fail).await;
    }
    let off = set_enabled(&db, &id, false, &Local::now()).await.unwrap();
    assert_eq!(off.paused_reason.as_deref(), Some(REPEATED_FAILURES), "switching off keeps the reason");
    let s = set_enabled(&db, &id, true, &Local::now()).await.unwrap();
    assert!(s.enabled && s.next_run_at.is_some());
    assert_eq!(s.consecutive_failures, 0);
    assert_eq!(s.paused_reason, None);
}

#[tokio::test]
async fn run_now_resets_the_count_on_a_start_and_does_not_count_a_failure() {
    let db = db().await;
    let id = due_schedule(&db, "2099-01-01T00:00:00+00:00").await;
    count_failure(&db, &id).await.unwrap();
    count_failure(&db, &id).await.unwrap();
    assert!(run_now_with(&db, &id, fail).await.is_err());
    assert_eq!(get(&db, &id).await.unwrap().consecutive_failures, 2, "the person saw the error: no pause under their hands");
    run_now_with(&db, &id, ok).await.unwrap();
    assert_eq!(get(&db, &id).await.unwrap().consecutive_failures, 0);
}

#[tokio::test]
async fn a_schedule_already_off_is_not_counted() {
    let db = db().await;
    let id = due_schedule(&db, PAST).await;
    set_enabled(&db, &id, false, &Local::now()).await.unwrap();
    assert!(!count_failure(&db, &id).await.unwrap());
    assert_eq!(get(&db, &id).await.unwrap().consecutive_failures, 0);
}
