//! Named pool acquires for long background work.
//!
//! A "pool timed out" line names only the work that gave up waiting, never the
//! work holding the connections, and sqlx's own slow-acquire warning (over 2 s,
//! `sqlx::pool::acquire`) names nothing. Long jobs take their connection
//! through [`acquire_logged`], so a wait past [`SLOW_ACQUIRE`], or one that
//! ends in the pool's timeout, is logged as `db_acquire_slow` with the job's
//! label: the numbers to decide whether the pool itself has to change.

use crate::db::Db;
use sqlx::pool::PoolConnection;
use sqlx::Sqlite;
use std::time::{Duration, Instant};

/// A wait for a connection longer than this is logged. Well under the pool's
/// 30 s timeout, so the jobs queued behind a stall show up before it fails.
pub const SLOW_ACQUIRE: Duration = Duration::from_secs(5);

/// Startup stagger: heavy one-shot jobs wait so they do not hold connections
/// while the windows load their settings and switches (t = 0), the schedule
/// runner makes its first tick (20 s) and the storage
/// cleanup starts (120 s). The usage rebuild reads every run log once.
pub const USAGE_REBUILD_DELAY: Duration = Duration::from_secs(30);
/// Synced Codex sessions get their rollout's context reading (one filtered read per
/// rollout), between the usage rebuild and the search catch-up.
pub const CODEX_READING_BACKFILL_DELAY: Duration = Duration::from_secs(40);
/// The search index catch-up writes one transaction per changed run; a search
/// in the first minute only misses what changed while the app was closed.
pub const SEARCH_CATCH_UP_DELAY: Duration = Duration::from_secs(60);

/// `db.acquire()`, logging a wait past [`SLOW_ACQUIRE`] under `label`.
pub async fn acquire_logged(db: &Db, label: &'static str) -> Result<PoolConnection<Sqlite>, sqlx::Error> {
    acquire_past(db, label, SLOW_ACQUIRE).await
}

async fn acquire_past(db: &Db, label: &'static str, limit: Duration) -> Result<PoolConnection<Sqlite>, sqlx::Error> {
    let started = Instant::now();
    let conn = db.acquire().await;
    if let Some(elapsed_ms) = crate::runs::slow_ops::over(started, limit) {
        match &conn {
            Ok(_) => tracing::warn!(event = "db_acquire_slow", label, elapsed_ms),
            Err(e) => tracing::warn!(event = "db_acquire_slow", label, elapsed_ms, error = %e),
        }
    }
    conn
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const LIMIT: Duration = Duration::from_millis(100);

    /// A file-backed pool of one connection that gives up after 400 ms.
    async fn one_connection_pool() -> (PathBuf, Db) {
        let dir = std::env::temp_dir().join(format!("puppeteer-acquire-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let opts = SqliteConnectOptions::new().filename(dir.join("data.db")).create_if_missing(true);
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_millis(400))
            .connect_with(opts)
            .await
            .unwrap();
        (dir, db)
    }

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Lines {
        fn slow(&self) -> Vec<String> {
            String::from_utf8_lossy(&self.0.lock().unwrap())
                .lines()
                .filter(|l| l.contains("db_acquire_slow"))
                .map(str::to_string)
                .collect()
        }
    }

    /// Every event of this thread until the guard drops (a tokio test runs on one thread).
    fn capture() -> (Lines, tracing::subscriber::DefaultGuard) {
        let lines = Lines::default();
        let writer = lines.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        (lines, tracing::subscriber::set_default(subscriber))
    }

    #[tokio::test]
    async fn a_wait_that_ends_in_the_pool_timeout_is_logged_with_its_label() {
        let (dir, db) = one_connection_pool().await;
        let (lines, _guard) = capture();
        let held = db.acquire().await.unwrap();

        let err = acquire_past(&db, "test_job", LIMIT).await.unwrap_err();

        assert!(matches!(err, sqlx::Error::PoolTimedOut), "{err}");
        let slow = lines.slow();
        assert_eq!(slow.len(), 1, "{slow:?}");
        assert!(slow[0].contains("label=\"test_job\"") && slow[0].contains("elapsed_ms="), "{}", slow[0]);
        assert!(slow[0].contains("error=pool timed out"), "{}", slow[0]);
        drop(held);
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_long_wait_that_gets_a_connection_is_logged_too() {
        let (dir, db) = one_connection_pool().await;
        let (lines, _guard) = capture();
        let held = db.acquire().await.unwrap();
        let release = async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(held);
        };

        let (conn, ()) = tokio::join!(acquire_past(&db, "test_job", LIMIT), release);

        assert!(conn.is_ok());
        let slow = lines.slow();
        assert_eq!(slow.len(), 1, "{slow:?}");
        assert!(slow[0].contains("label=\"test_job\"") && !slow[0].contains("error="), "{}", slow[0]);
        drop(conn);
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_free_connection_logs_nothing() {
        let (dir, db) = one_connection_pool().await;
        let (lines, _guard) = capture();

        let conn = acquire_logged(&db, "test_job").await;

        assert!(conn.is_ok());
        assert!(lines.slow().is_empty());
        drop(conn);
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
