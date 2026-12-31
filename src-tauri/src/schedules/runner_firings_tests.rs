//! Each slot a tick claims, and each "Run now" press, leaves one row of run
//! history (`firings`); a failed history write changes nothing else.

use super::super::get;
use super::super::tests::db;
use super::tests::{due_schedule, switch};
use super::*;
use chrono::{Duration, SubsecRound};

const T: &str = "2026-06-01T10:00:00Z";

fn now() -> DateTime<Utc> {
    parse_stamp(T).unwrap()
}

fn ok(_: Firing) -> std::future::Ready<Result<String, String>> {
    std::future::ready(Ok("run-new".to_string()))
}

fn fail(_: Firing) -> std::future::Ready<Result<String, String>> {
    std::future::ready(Err("session_no_model: no model for claude".to_string()))
}

/// A switched-on schedule whose slot came `late_secs` before [`T`].
async fn due_late(db: &Db, late_secs: i64) -> String {
    due_schedule(db, &stamp(now() - Duration::seconds(late_secs))).await
}

/// `(slot_at, fired_at, trigger, status, run_id, message_code)` of a schedule's rows, oldest id first.
type Row = (String, Option<String>, String, String, Option<String>, Option<String>);

async fn rows(db: &Db, id: &str) -> Vec<Row> {
    sqlx::query_as("SELECT slot_at, fired_at, trigger, status, run_id, message_code FROM schedule_firings WHERE schedule_id = ? ORDER BY id")
        .bind(id)
        .fetch_all(db)
        .await
        .unwrap()
}

fn row(slot: &str, fired: &str, trigger: &str, status: &str, run_id: Option<&str>, code: Option<&str>) -> Row {
    (slot.into(), Some(fired.into()), trigger.into(), status.into(), run_id.map(Into::into), code.map(Into::into))
}

async fn running(db: &Db, schedule_id: &str, run_id: &str) {
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, 'p1', 'session', 'running', 'c')")
        .bind(run_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("UPDATE schedules SET last_run_id = ? WHERE id = ?").bind(run_id).bind(schedule_id).execute(db).await.unwrap();
}

#[tokio::test]
async fn a_tick_writes_started_skipped_and_error_rows() {
    let slot = stamp(now() - Duration::seconds(10));

    let db = db().await;
    switch(&db, true).await;
    let id = due_late(&db, 10).await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().fired, [id.clone()]);
    assert_eq!(rows(&db, &id).await, [row(&slot, T, "on_time", "started", Some("run-new"), None)]);

    let db = super::super::tests::db().await;
    switch(&db, true).await;
    let id = due_late(&db, 10).await;
    running(&db, &id, "r1").await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().skipped, [id.clone()]);
    assert_eq!(rows(&db, &id).await, [row(&slot, T, "on_time", "skipped", Some("r1"), Some("schedule_last_running"))], "the run that blocked it");

    let db = super::super::tests::db().await;
    switch(&db, true).await;
    let id = due_late(&db, 10).await;
    assert_eq!(tick(&db, now(), fail).await.unwrap().failed.len(), 1);
    assert_eq!(rows(&db, &id).await, [row(&slot, T, "on_time", "error", None, Some("session_no_model"))]);
    let message: Option<String> = sqlx::query_scalar("SELECT message FROM schedule_firings").fetch_one(&db).await.unwrap();
    assert_eq!(message.as_deref(), Some("session_no_model: no model for claude"));
}

#[tokio::test]
async fn a_failed_last_session_check_writes_a_skipped_row_without_run() {
    let db = db().await;
    switch(&db, true).await;
    let id = due_late(&db, 10).await;
    running(&db, &id, "r1").await;
    // The check reads `runs.status`; the history write reads only `runs.engine`.
    sqlx::query("ALTER TABLE runs RENAME COLUMN status TO status_gone").execute(&db).await.unwrap();
    assert_eq!(tick(&db, now(), ok).await.unwrap().skipped, [id.clone()]);
    let slot = stamp(now() - Duration::seconds(10));
    assert_eq!(rows(&db, &id).await, [row(&slot, T, "on_time", "skipped", None, Some("schedule_last_check_failed"))]);
    let message: String = sqlx::query_scalar("SELECT message FROM schedule_firings").fetch_one(&db).await.unwrap();
    assert!(message.starts_with("schedule_last_check_failed: "), "{message}");
}

#[tokio::test]
async fn run_now_writes_manual_started_and_error_rows_but_none_while_running() {
    let db = db().await;
    let id = due_schedule(&db, "2099-01-01T00:00:00Z").await;
    let before = Utc::now().trunc_subsecs(0);
    assert_eq!(run_now_with(&db, &id, ok).await.unwrap(), RunNowOutcome::Started { run_id: "run-new".into() });
    let after = Utc::now();
    let written = rows(&db, &id).await;
    assert_eq!(written.len(), 1);
    let (slot, fired, trigger, status, run_id, _) = written[0].clone();
    assert_eq!((fired.as_deref(), trigger.as_str(), status.as_str(), run_id.as_deref()), (Some(slot.as_str()), "manual", "started", Some("run-new")));
    let pressed = parse_stamp(&slot).unwrap();
    assert!(before <= pressed && pressed <= after, "the press time");

    running(&db, &id, "run-new").await;
    assert!(matches!(run_now_with(&db, &id, ok).await.unwrap(), RunNowOutcome::StillRunning { .. }));
    assert_eq!(rows(&db, &id).await.len(), 1, "nothing fired, nothing written");

    sqlx::query("UPDATE runs SET status = 'done'").execute(&db).await.unwrap();
    let over_budget = |_: Firing| std::future::ready(Err::<String, _>("over budget".to_string()));
    assert_eq!(run_now_with(&db, &id, over_budget).await, Err("schedule_start_failed: over budget".to_string()));
    let written = rows(&db, &id).await;
    assert_eq!(written.len(), 2);
    let code = Some("schedule_start_failed".to_string());
    assert_eq!((written[1].2.as_str(), written[1].3.as_str(), &written[1].4, &written[1].5), ("manual", "error", &None, &code));

    // A tick on the same schedule adds its own row beside the presses.
    switch(&db, true).await;
    sqlx::query("UPDATE schedules SET next_run_at = ? WHERE id = ?").bind(stamp(now())).bind(&id).execute(&db).await.unwrap();
    tick(&db, now(), ok).await.unwrap();
    let triggers: Vec<String> = rows(&db, &id).await.into_iter().map(|r| r.2).collect();
    assert_eq!(triggers, ["manual", "manual", "on_time"]);
}

#[tokio::test]
async fn a_slot_claimed_30_s_late_is_on_time_and_61_s_late_is_catch_up() {
    let db = db().await;
    switch(&db, true).await;
    let soon = due_late(&db, 30).await;
    let late = due_late(&db, 61).await;
    assert_eq!(tick(&db, now(), ok).await.unwrap().fired.len(), 2);
    assert_eq!(rows(&db, &soon).await[0].2, "on_time");
    assert_eq!(rows(&db, &late).await[0].2, "catch_up");
}

/// Lines of the failed-write warning that name `status` (quoted or not, as the formatter writes a `&str`).
fn failed_writes(text: &str, status: &str) -> usize {
    let (plain, quoted) = (format!("status={status}"), format!("status=\"{status}\""));
    text.lines()
        .filter(|l| l.contains("schedule_firing_record_failed") && (l.contains(&plain) || l.contains(&quoted)))
        .count()
}

#[tokio::test(flavor = "current_thread")]
async fn a_failing_firing_write_changes_neither_the_tick_nor_last_columns() {
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();
    let db = db().await;
    switch(&db, true).await;
    let id = due_late(&db, 10).await;
    sqlx::query("DROP TABLE schedule_firings").execute(&db).await.unwrap();
    let r = tick(&db, now(), ok).await.unwrap();
    assert_eq!((r.fired, r.skipped.len(), r.failed.len()), (vec![id.clone()], 0, 0));
    let s = get(&db, &id).await.unwrap();
    assert_eq!((s.last_status.as_deref(), s.last_run_id.as_deref(), s.last_run_at.as_deref()), (Some("started"), Some("run-new"), Some(T)));
    assert_eq!(failed_writes(&lines.text(), "started"), 1, "{}", lines.text());

    let pressed = |_: Firing| std::future::ready(Ok::<_, String>("run-2".to_string()));
    assert_eq!(run_now_with(&db, &id, pressed).await.unwrap(), RunNowOutcome::Started { run_id: "run-2".into() });
    assert_eq!(get(&db, &id).await.unwrap().last_run_id.as_deref(), Some("run-2"));
    let over_budget = |_: Firing| std::future::ready(Err::<String, _>("over budget".to_string()));
    assert_eq!(run_now_with(&db, &id, over_budget).await, Err("schedule_start_failed: over budget".to_string()));
    let s = get(&db, &id).await.unwrap();
    assert_eq!((s.last_status.as_deref(), s.last_message.as_deref()), (Some("error"), Some("schedule_start_failed: over budget")));
    let text = lines.text();
    assert_eq!((failed_writes(&text, "started"), failed_writes(&text, "error")), (2, 1), "{text}");
}
