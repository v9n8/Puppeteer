//! A run's last writes of a turn (its final `status`, its engine `session_id`)
//! used to be fire-and-forget: a busy database dropped them silently and left
//! the run `running`, or unable to resume its conversation, until the next
//! launch. They are retried here, and a write that still fails is logged.

use std::future::Future;
use std::time::{Duration, Instant};

/// The waits before the 2nd and 3rd attempt. Kept short (2.5 s in all): the
/// final status write delays its run's tail (a resume of that run waits for
/// it); one that still fails goes on in `final_write`'s retry task.
pub(crate) const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(2)];

/// No further try once the time spent, the tries themselves included, plus
/// the next wait would pass this. A try can block for the busy timeout (10 s)
/// or the pool's (30 s) before it fails; such a write then gets no second try
/// here and holds its run's tail no longer than it did before.
pub(crate) const RETRY_BUDGET: Duration = Duration::from_secs(3);

/// Runs `write` (which rebuilds its query each call) until it succeeds, up to
/// three times when the database is busy and within [`RETRY_BUDGET`]. Any other
/// error, or the last busy one, is logged as `run_status_write_failed` and gives None.
pub(crate) async fn execute_with_retry<T, F, Fut>(label: &str, run_id: &str, write: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, sqlx::Error>>,
{
    retry(&RETRY_DELAYS, RETRY_BUDGET, label, run_id, write).await
}

async fn retry<T, F, Fut>(delays: &[Duration], budget: Duration, label: &str, run_id: &str, mut write: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, sqlx::Error>>,
{
    let started = Instant::now();
    let mut waits = delays.iter();
    let mut attempts = 0;
    loop {
        attempts += 1;
        let error = match write().await {
            Ok(done) => return Some(done),
            Err(e) => e,
        };
        match waits.next() {
            Some(wait) if is_busy(&error) && started.elapsed() + *wait <= budget => tokio::time::sleep(*wait).await,
            _ => {
                tracing::warn!(event = "run_status_write_failed", run_id = %run_id, label, attempts, error = %error);
                return None;
            }
        }
    }
}

/// A database another writer holds (SQLITE_BUSY / SQLITE_LOCKED and their
/// extended codes), or no free pool connection in time: worth another try.
fn is_busy(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::PoolTimedOut => true,
        sqlx::Error::Database(db) => {
            let code = db.code().and_then(|c| c.parse::<i32>().ok());
            code.is_some_and(|c| matches!(c & 0xff, 5 | 6)) || {
                let message = db.message().to_ascii_lowercase();
                message.contains("database is locked") || message.contains("busy")
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NO_WAIT: [Duration; 2] = [Duration::ZERO; 2];

    /// A real "database is locked": another connection holds the write lock
    /// and this one does not wait for it.
    async fn locked_error() -> sqlx::Error {
        use sqlx::sqlite::SqliteConnectOptions;
        use sqlx::Connection;
        let path = std::env::temp_dir().join(format!("puppeteer-db-retry-{}.db", uuid::Uuid::new_v4()));
        let opts = SqliteConnectOptions::new().filename(&path).create_if_missing(true);
        let mut holder = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
        sqlx::query("CREATE TABLE t (x INTEGER)").execute(&mut holder).await.unwrap();
        sqlx::query("BEGIN IMMEDIATE").execute(&mut holder).await.unwrap();
        let mut other = sqlx::SqliteConnection::connect_with(&opts.busy_timeout(Duration::ZERO)).await.unwrap();
        let error = sqlx::query("INSERT INTO t VALUES (1)").execute(&mut other).await.unwrap_err();
        drop((holder, other));
        let _ = std::fs::remove_file(&path);
        error
    }

    #[tokio::test]
    async fn a_locked_database_and_a_pool_timeout_are_busy() {
        assert!(is_busy(&locked_error().await));
        assert!(is_busy(&sqlx::Error::PoolTimedOut));
        assert!(!is_busy(&sqlx::Error::RowNotFound));
    }

    #[tokio::test]
    async fn a_busy_write_is_tried_three_times_in_all() {
        let calls = AtomicUsize::new(0);
        let out: Option<()> = retry(&NO_WAIT, RETRY_BUDGET, "status", "r1", || {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Err(sqlx::Error::PoolTimedOut) }
        })
        .await;
        assert_eq!(out, None);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_write_that_clears_up_succeeds() {
        let calls = AtomicUsize::new(0);
        let out = retry(&NO_WAIT, RETRY_BUDGET, "status", "r1", || {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            async move { if n < 2 { Err(sqlx::Error::PoolTimedOut) } else { Ok(n) } }
        })
        .await;
        assert_eq!(out, Some(2));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn another_error_is_not_retried() {
        let calls = AtomicUsize::new(0);
        let out: Option<()> = retry(&NO_WAIT, RETRY_BUDGET, "status", "r1", || {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Err(sqlx::Error::RowNotFound) }
        })
        .await;
        assert_eq!(out, None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_waits_stay_within_three_seconds() {
        assert_eq!(RETRY_DELAYS, [Duration::from_millis(500), Duration::from_secs(2)]);
        assert!(RETRY_DELAYS.iter().sum::<Duration>() <= RETRY_BUDGET);
        assert_eq!(RETRY_BUDGET, Duration::from_secs(3));
    }

    /// A try that blocked (a busy timeout, a pool wait) and failed is not
    /// tried again once the budget is spent: 60 ms of blocking against a
    /// 50 ms budget stands for 10 s or 30 s against 3 s.
    #[tokio::test]
    async fn a_slow_failing_try_is_not_retried_past_the_budget() {
        let calls = AtomicUsize::new(0);
        let out: Option<()> = retry(&NO_WAIT, Duration::from_millis(50), "status", "r1", || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(60)).await;
                Err(sqlx::Error::PoolTimedOut)
            }
        })
        .await;
        assert_eq!(out, None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    /// The next wait counts too: a fast failure is not retried when the wait
    /// before the next try would pass the budget.
    #[tokio::test]
    async fn a_wait_past_the_budget_is_not_taken() {
        let calls = AtomicUsize::new(0);
        let waits = [Duration::from_millis(10), Duration::from_secs(60)];
        let out: Option<()> = retry(&waits, Duration::from_secs(1), "status", "r1", || {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Err(sqlx::Error::PoolTimedOut) }
        })
        .await;
        assert_eq!(out, None);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// Both last writes of a turn in the drain go through the retry; no silent
    /// `let _ =` is left on them. The status write is one statement for the
    /// tail's try and the background retry (`final_write::apply`).
    #[test]
    fn the_drain_retries_its_status_and_session_writes() {
        let sidecar = include_str!("sidecar.rs").replace("\r\n", "\n");
        let final_write = include_str!("final_write.rs").replace("\r\n", "\n");
        let at = sidecar.find("\"UPDATE runs SET session_id = ? WHERE id = ?\"").expect("session write");
        // From the end of the statement before it.
        let head = &sidecar[sidecar[..at].rfind(";\n").unwrap_or(0)..at];
        assert!(head.contains("crate::runs::db_retry::execute_with_retry("), "{head}");
        assert!(!head.contains("let _ ="), "{head}");
        let apply = &final_write[final_write.find("pub(crate) async fn apply(").expect("apply")..];
        let apply = &apply[..apply.find("\n}\n").unwrap()];
        assert!(apply.contains("\"UPDATE runs SET status = ?, finished_at = ?"), "{apply}");
        assert!(final_write.contains("crate::runs::db_retry::execute_with_retry(\"status\", run_id, || apply(db, run_id, w))"));
    }
}
