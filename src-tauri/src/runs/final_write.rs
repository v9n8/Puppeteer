//! A run's final status write (`drain_end::settle`). Its first try keeps the
//! short busy retry (`db_retry`). One that still fails used to be dropped: the
//! row stayed `running` until the next launch while `run:done` went out. It is
//! now handed to a background task that tries again with a capped backoff
//! until it lands, a newer turn owns the row, or a resume took it over
//! (`stale_running`). The task never takes the registry lock.
//!
//! Not flushed at quit (quit must not wait on a busy database): the next
//! launch's reconcile ends a row left `running` (`db::reconcile_interrupted_runs`).

use std::time::Duration;

use sqlx::sqlite::SqliteQueryResult;

use crate::db::Db;
use crate::runs::RunRegistry;

/// The values of one final write. The same each try, so a second landing
/// rewrites identical columns.
#[derive(Clone, Debug)]
pub(crate) struct FinalWrite {
    pub status: &'static str,
    pub finished_at: String,
    pub output_path: String,
    /// The write only lands on a turn that started by then: the next claim's
    /// time when there is one, else the tail's own start. A turn marked after
    /// it is not this drain's to end.
    pub guard_at: String,
    /// Why the run ended, when the drain knows (`drain_end::NO_RESULT`,
    /// `unattended::TIME_END_REASON` / `TURNS_END_REASON`). Never replaces a
    /// reason already on the row (a quota stop, an account switch).
    pub end_reason: Option<&'static str>,
}

/// The waits before each retry; the last one repeats for ever.
pub(crate) const BACKOFF: [Duration; 7] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// One try. A turn finishing is not user activity, so it must not float the
/// run in History: last_activity_at is only pinned to the run's existing sort
/// key (old row values) so the new finished_at can't take over the COALESCE.
pub(crate) async fn apply(db: &Db, run_id: &str, w: &FinalWrite) -> Result<SqliteQueryResult, sqlx::Error> {
    sqlx::query(
        "UPDATE runs SET status = ?, finished_at = ?, \
         last_activity_at = COALESCE(last_activity_at, finished_at, started_at, created_at, ?), \
         output_path = ?, end_reason = COALESCE(end_reason, ?) WHERE id = ? AND (started_at IS NULL OR started_at <= ?)",
    )
    .bind(w.status)
    .bind(&w.finished_at)
    .bind(&w.finished_at)
    .bind(&w.output_path)
    .bind(w.end_reason)
    .bind(run_id)
    .bind(&w.guard_at)
    .execute(db)
    .await
}

/// The tail's own try, with the short busy retry. None: it failed.
pub(crate) async fn first_try(db: &Db, run_id: &str, w: &FinalWrite) -> Option<SqliteQueryResult> {
    crate::runs::db_retry::execute_with_retry("status", run_id, || apply(db, run_id, w)).await
}

/// About log2(n) warnings over n failed tries.
fn should_log(attempt: u32) -> bool {
    attempt.is_power_of_two()
}

/// Parks `w` as the run's pending write (`finishing`), then retries it in its
/// own task. The task ends when the write lands, lands on nothing (a newer
/// turn owns the row, or it is gone), or someone else took it over. A landing
/// is announced on `bus` as a log change: a Remote replay set aside while the
/// row still read `running` waits for it (`remote::log_replay`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_retry(
    db: Db,
    registry: RunRegistry,
    table: usize,
    run_id: String,
    generation: u64,
    w: FinalWrite,
    schedule: &'static [Duration],
    bus: Option<crate::remote::RemoteBus>,
) -> tokio::task::JoinHandle<()> {
    super::finishing::park_pending(table, &run_id, generation, w.clone());
    // Moved into the task, so it clears even when the task never ran.
    let parked = Parked { table, run_id: run_id.clone(), generation };
    tokio::spawn(async move {
        // Kept for its table key (`finishing`); never locked here.
        let (_registry, _parked) = (registry, parked);
        let last = schedule.last().copied().unwrap_or(Duration::from_secs(60));
        let mut attempts: u32 = 0;
        for wait in schedule.iter().copied().chain(std::iter::repeat(last)) {
            tokio::time::sleep(wait).await;
            if !super::finishing::pending_is(table, &run_id, generation) {
                return;
            }
            attempts += 1;
            match apply(&db, &run_id, &w).await {
                Ok(r) if r.rows_affected() > 0 => {
                    tracing::info!(event = "run_final_write_landed", run_id = %run_id, attempts);
                    crate::runs::log_changed::publish(bus.as_ref(), &run_id);
                    return;
                }
                Ok(_) => {
                    tracing::info!(event = "run_final_write_superseded", run_id = %run_id, attempts);
                    return;
                }
                Err(e) if should_log(attempts) => {
                    tracing::warn!(event = "run_final_write_retry_failed", run_id = %run_id, attempts, error = %e);
                }
                Err(_) => {}
            }
        }
    })
}

/// Clears the task's pending write however it ends (an abort included).
struct Parked {
    table: usize,
    run_id: String,
    generation: u64,
}

impl Drop for Parked {
    fn drop(&mut self) {
        super::finishing::clear_pending(self.table, &self.run_id, self.generation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::busy_db_tests::{busy_db, install_status_switch, refuse_status_writes, running_row};
    use crate::runs::new_registry;

    const FAST: [Duration; 1] = [Duration::from_millis(5)];

    fn write(guard_at: &str) -> FinalWrite {
        FinalWrite { status: "done", finished_at: "2026-12-08T00:00:01+00:00".into(), output_path: "/tmp/fw.log".into(), guard_at: guard_at.into(), end_reason: None }
    }

    fn later() -> String {
        (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339()
    }

    async fn row(db: &Db, run_id: &str) -> (String, Option<String>, Option<String>) {
        sqlx::query_as("SELECT status, finished_at, output_path FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    async fn table(registry: &RunRegistry) -> usize {
        crate::runs::claim::table_of(&*registry.lock().await)
    }

    #[test]
    fn retry_logs_on_powers_of_two() {
        assert!([1, 2, 4, 8, 16].into_iter().all(should_log));
        assert!(![3, 5, 6, 7, 9].into_iter().any(should_log));
    }

    #[test]
    fn the_backoff_is_capped_at_a_minute() {
        assert_eq!(BACKOFF.first(), Some(&Duration::from_secs(1)));
        assert_eq!(BACKOFF.iter().max(), BACKOFF.last());
        assert_eq!(BACKOFF.last(), Some(&Duration::from_secs(60)));
    }

    /// The write fails for a while (any error is retried, not only "busy"),
    /// then lands with its values, and the pending write is gone. The landing
    /// is a log change for Remote (a replay set aside on `running` waits for it).
    #[tokio::test]
    async fn a_failed_final_write_is_retried_until_it_lands() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let db = busy.db.clone();
        running_row(&db, "fw-retry").await;
        install_status_switch(&db).await;
        refuse_status_writes(&db, true).await;
        let registry = new_registry();
        let t = table(&registry).await;
        let bus = crate::remote::RemoteBus::new();
        let mut events = bus.subscribe();
        let task = spawn_retry(db.clone(), registry.clone(), t, "fw-retry".into(), 1, write(&later()), &FAST, Some(bus));
        assert!(crate::runs::finishing::pending_is(t, "fw-retry", 1), "parked before the first wait");
        // Several 5 ms periods, every try refused.
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(row(&db, "fw-retry").await.0, "running");
        assert!(crate::runs::finishing::pending_is(t, "fw-retry", 1));
        assert!(!task.is_finished(), "still retrying");
        assert!(events.try_recv().is_err(), "nothing until it lands");
        refuse_status_writes(&db, false).await;
        tokio::time::timeout(Duration::from_secs(1), task).await.expect("lands").unwrap();
        assert_eq!(row(&db, "fw-retry").await, ("done".into(), Some("2026-12-08T00:00:01+00:00".into()), Some("/tmp/fw.log".into())));
        assert!(!crate::runs::finishing::pending_is(t, "fw-retry", 1));
        match events.try_recv() {
            Ok(crate::remote::RemoteRunEvent::LogChanged { run_id }) => assert_eq!(run_id, "fw-retry"),
            other => panic!("expected the log change, got {other:?}"),
        }
    }

    async fn end_reason(db: &Db, run_id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT end_reason FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    /// The drain's reason lands only on a row without one: a quota stop's or an
    /// app close's reason, written first, is kept; no reason keeps the column.
    #[tokio::test]
    async fn the_end_reason_lands_only_on_a_row_without_one() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let db = busy.db.clone();
        let cut = FinalWrite { end_reason: Some("no_result"), ..write(&later()) };
        for (run_id, before, w, after) in [
            ("fw-er-none", None, &cut, Some("no_result")),
            ("fw-er-quota", Some("quota"), &cut, Some("quota")),
            ("fw-er-closed", Some("app_closed"), &cut, Some("app_closed")),
            ("fw-er-keep", Some("quota"), &write(&later()), Some("quota")),
        ] {
            running_row(&db, run_id).await;
            sqlx::query("UPDATE runs SET end_reason = ? WHERE id = ?").bind(before).bind(run_id).execute(&db).await.unwrap();
            assert_eq!(apply(&db, run_id, w).await.unwrap().rows_affected(), 1, "{run_id}");
            assert_eq!(end_reason(&db, run_id).await.as_deref(), after, "{run_id}");
        }
    }

    /// The background retry replays the reason with the status.
    #[tokio::test]
    async fn a_retried_final_write_carries_its_end_reason() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let db = busy.db.clone();
        running_row(&db, "fw-er-retry").await;
        install_status_switch(&db).await;
        refuse_status_writes(&db, true).await;
        let registry = new_registry();
        let t = table(&registry).await;
        let w = FinalWrite { status: "failed", end_reason: Some("no_result"), ..write(&later()) };
        let task = spawn_retry(db.clone(), registry.clone(), t, "fw-er-retry".into(), 8, w, &FAST, None);
        tokio::time::sleep(Duration::from_millis(30)).await;
        refuse_status_writes(&db, false).await;
        tokio::time::timeout(Duration::from_secs(1), task).await.expect("lands").unwrap();
        assert_eq!(row(&db, "fw-er-retry").await.0, "failed");
        assert_eq!(end_reason(&db, "fw-er-retry").await.as_deref(), Some("no_result"));
    }

    /// Another connection holds the write lock past the busy timeout: the
    /// retry outlasts it.
    #[tokio::test]
    async fn a_held_write_lock_is_outlasted() {
        let mut busy = busy_db(Duration::ZERO).await;
        let db = busy.db.clone();
        running_row(&db, "fw-held").await;
        busy.hold().await;
        let registry = new_registry();
        let t = table(&registry).await;
        static TEN_MS: [Duration; 1] = [Duration::from_millis(10)];
        let task = spawn_retry(db.clone(), registry.clone(), t, "fw-held".into(), 2, write(&later()), &TEN_MS, None);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!task.is_finished(), "held: not landed");
        busy.release().await;
        tokio::time::timeout(Duration::from_secs(1), task).await.expect("lands").unwrap();
        assert_eq!(row(&db, "fw-held").await.0, "done");
    }

    /// A turn marked after the guard owns the row: the retry ends and leaves it.
    #[tokio::test]
    async fn the_retry_stops_when_a_newer_turn_owns_the_row() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let db = busy.db.clone();
        running_row(&db, "fw-newer").await;
        let guard_at = chrono::Utc::now().to_rfc3339();
        tokio::time::sleep(Duration::from_millis(5)).await;
        sqlx::query("UPDATE runs SET started_at = ? WHERE id = 'fw-newer'").bind(chrono::Utc::now().to_rfc3339()).execute(&db).await.unwrap();
        let registry = new_registry();
        let t = table(&registry).await;
        let bus = crate::remote::RemoteBus::new();
        let mut events = bus.subscribe();
        let task = spawn_retry(db.clone(), registry.clone(), t, "fw-newer".into(), 3, write(&guard_at), &FAST, Some(bus));
        tokio::time::timeout(Duration::from_secs(1), task).await.expect("ends").unwrap();
        assert!(events.try_recv().is_err(), "the newer turn announces its own end");
        assert_eq!(row(&db, "fw-newer").await, ("running".into(), None, None));
        assert!(!crate::runs::finishing::pending_is(t, "fw-newer", 3));
    }

    /// Taken over (`stale_running` applied and cleared it) before the next
    /// wake: the task ends without writing.
    #[tokio::test]
    async fn the_retry_stops_when_taken_over() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let db = busy.db.clone();
        running_row(&db, "fw-taken").await;
        let registry = new_registry();
        let t = table(&registry).await;
        static SLOW: [Duration; 1] = [Duration::from_millis(100)];
        let task = spawn_retry(db.clone(), registry.clone(), t, "fw-taken".into(), 4, write(&later()), &SLOW, None);
        crate::runs::finishing::clear_pending(t, "fw-taken", 4);
        tokio::time::timeout(Duration::from_secs(1), task).await.expect("ends").unwrap();
        assert_eq!(row(&db, "fw-taken").await.0, "running", "nothing written");
    }

    /// An aborted task (an app runtime shutting down) leaves no pending write behind.
    #[tokio::test]
    async fn an_aborted_retry_clears_its_pending_write() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let registry = new_registry();
        let t = table(&registry).await;
        let task = spawn_retry(busy.db.clone(), registry.clone(), t, "fw-abort".into(), 5, write(&later()), &BACKOFF, None);
        assert!(crate::runs::finishing::pending_is(t, "fw-abort", 5));
        task.abort();
        let _ = tokio::time::timeout(Duration::from_secs(1), task).await.expect("aborted");
        assert!(!crate::runs::finishing::pending_is(t, "fw-abort", 5));
    }
}
