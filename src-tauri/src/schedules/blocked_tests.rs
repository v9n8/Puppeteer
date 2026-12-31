//! A schedule its last session keeps blocking notifies once per streak of
//! skips, and `list_schedules` names that session while it runs.

use super::*;
use crate::schedules::runner::{run_now_with, tick, Firing, RunNowOutcome, TickResult};
use crate::schedules::tests::{db, input};
use crate::schedules::{list, save, set_enabled, stamp, Timing};
use chrono::{DateTime, Duration, Local, SubsecRound, Utc};

fn started(_: Firing) -> std::future::Ready<Result<String, String>> {
    std::future::ready(Ok("run-new".to_string()))
}

/// `h` hours from now: the slots of a test, apart from a "Run now" press,
/// which is stamped with the real clock.
fn hours(h: i64) -> DateTime<Utc> {
    Utc::now().trunc_subsecs(0) + Duration::hours(h)
}

/// A switched-on schedule whose last session `r1` is still running.
async fn blocked_schedule(db: &Db) -> String {
    crate::commands::settings::set_setting(db, "feature.orchestration.schedules", "true").await.unwrap();
    let every_30 = Timing::Interval { every_minutes: 30, anchor: None };
    let id = save(db, input(None, every_30), &Local::now()).await.unwrap().id;
    set_enabled(db, &id, true, &Local::now()).await.unwrap();
    block(db, &id, "r1").await;
    id
}

/// A running session `run_id` that the schedule opened last.
async fn block(db: &Db, id: &str, run_id: &str) {
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, 'p1', 'session', 'running', 'c')")
        .bind(run_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE schedules SET last_run_id = ? WHERE id = ?").bind(run_id).bind(id).execute(db).await.unwrap();
}

async fn end(db: &Db, run_id: &str) {
    sqlx::query("UPDATE runs SET status = 'done' WHERE id = ?").bind(run_id).execute(db).await.unwrap();
}

/// A tick at `now` with the schedule's slot 10 s before it (on time).
async fn tick_at(db: &Db, id: &str, now: DateTime<Utc>) -> TickResult {
    sqlx::query("UPDATE schedules SET next_run_at = ? WHERE id = ?")
        .bind(stamp(now - Duration::seconds(10)))
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    tick(db, now, started).await.unwrap()
}

fn notice(id: &str, run_id: &str) -> Vec<BlockedSchedule> {
    vec![BlockedSchedule { schedule_id: id.into(), project_id: "p1".into(), name: "Review PRs".into(), run_id: run_id.into() }]
}

async fn blocked_by(db: &Db, id: &str) -> Option<String> {
    let mut all = list(db).await.unwrap();
    mark(db, &mut all).await.unwrap();
    all.into_iter().find(|s| s.id == id).unwrap().blocked_by_run_id
}

#[tokio::test]
async fn one_skip_does_not_notify_the_second_does_the_third_does_not() {
    let db = db().await;
    let id = blocked_schedule(&db).await;
    let first = tick_at(&db, &id, hours(1)).await;
    assert_eq!(first.skipped, [id.clone()]);
    assert!(first.blocked.is_empty());
    let second = tick_at(&db, &id, hours(2)).await;
    assert_eq!(second.skipped, [id.clone()]);
    assert_eq!(second.blocked, notice(&id, "r1"));
    let third = tick_at(&db, &id, hours(3)).await;
    assert_eq!(third.skipped, [id.clone()]);
    assert!(third.blocked.is_empty(), "once per streak");
}

#[tokio::test]
async fn a_started_firing_breaks_the_streak_and_two_new_skips_notify_again() {
    let db = db().await;
    let id = blocked_schedule(&db).await;
    tick_at(&db, &id, hours(1)).await;
    assert_eq!(tick_at(&db, &id, hours(2)).await.blocked, notice(&id, "r1"));
    end(&db, "r1").await;
    assert_eq!(tick_at(&db, &id, hours(3)).await.fired, [id.clone()]);
    block(&db, &id, "r2").await;
    assert!(tick_at(&db, &id, hours(4)).await.blocked.is_empty());
    assert_eq!(tick_at(&db, &id, hours(5)).await.blocked, notice(&id, "r2"));
}

#[tokio::test]
async fn a_manual_run_breaks_the_streak() {
    let db = db().await;
    let id = blocked_schedule(&db).await;
    // Before the press: its row sorts after this slot.
    assert!(tick_at(&db, &id, hours(-1)).await.blocked.is_empty());
    end(&db, "r1").await;
    assert_eq!(run_now_with(&db, &id, started).await.unwrap(), RunNowOutcome::Started { run_id: "run-new".into() });
    block(&db, &id, "r2").await;
    assert!(tick_at(&db, &id, hours(1)).await.blocked.is_empty(), "the press ended the first streak");
    assert_eq!(tick_at(&db, &id, hours(2)).await.blocked, notice(&id, "r2"));
}

#[tokio::test]
async fn blocked_by_run_id_names_the_running_blocker_and_clears_when_it_ends() {
    let db = db().await;
    let id = blocked_schedule(&db).await;
    assert_eq!(blocked_by(&db, &id).await, None, "running, but no slot skipped yet");
    tick_at(&db, &id, hours(1)).await;
    assert_eq!(blocked_by(&db, &id).await.as_deref(), Some("r1"));
    end(&db, "r1").await;
    assert_eq!(blocked_by(&db, &id).await, None);
    assert_eq!(tick_at(&db, &id, hours(2)).await.fired, [id.clone()]);
    block(&db, &id, "run-new").await;
    assert_eq!(blocked_by(&db, &id).await, None, "the last slot started, it was not skipped");
}

#[tokio::test]
async fn run_now_whose_last_session_check_fails_returns_the_coded_error() {
    let db = db().await;
    let id = blocked_schedule(&db).await;
    sqlx::query("ALTER TABLE runs RENAME TO runs_gone").execute(&db).await.unwrap();
    let err = run_now_with(&db, &id, |_| -> std::future::Ready<Result<String, String>> { panic!("must not fire") })
        .await
        .unwrap_err();
    assert!(err.starts_with("schedule_last_check_failed: "), "{err}");
    assert!(!err.contains("runs"), "no raw DB error in the toast: {err}");
}
