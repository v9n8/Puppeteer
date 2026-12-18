//! A worker whose start failed inside `session_spawn` (CF-03).
//!
//! The tool call already returned that error to the conductor, so no nudge,
//! worker list line or result card repeats it. Keyed by when the spawn was
//! refused: the row's start (`started_at`) is NULL when the start failed
//! before it was marked running, or this start's own when the start guard
//! (`runs::start_failed`) ended it, possibly after the tool returned. A later
//! resume writes a newer `started_at`, and that turn is reported as usual.
//! In memory, like the read reports and the cards: after a restart a refused
//! row still past the mark may be reported once (redundant, not lost).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Worker id → when its spawn was refused (RFC 3339 UTC from chrono).
static REFUSED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// `session_spawn` is returning this worker's start error to the conductor.
pub(crate) fn refused(worker_id: &str) {
    let at = chrono::Utc::now().to_rfc3339();
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).insert(worker_id.to_string(), at);
}

/// The worker's spawn was refused and the row has not started since. Both
/// times are RFC 3339 UTC from chrono, so they compare as text.
pub(crate) fn is_refused(worker_id: &str, started_at: Option<&str>) -> bool {
    let refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    refused.get(worker_id).is_some_and(|at| started_at.is_none_or(|s| s <= at.as_str()))
}

/// Forget a deleted run.
pub(crate) fn forget(run_id: &str) {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use super::*;
    use crate::conductor::worker_results::{collect, nudge_text};
    use crate::db::Db;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    /// A run row; a conductor has no `conductor`. Its `last_activity_at` is
    /// the mark `collect` falls back to.
    async fn run(db: &Db, id: &str, conductor: Option<&str>, status: &str, started: Option<&str>, finished: Option<&str>) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, status, created_at, title, role, conductor_run_id, started_at, finished_at, last_activity_at)
             VALUES (?, 'p', 'session', 'claude', ?, '2026-01-01', ?, ?, ?, ?, ?, '2026-01-02T00:00:00Z')",
        )
        .bind(id)
        .bind(status)
        .bind(format!("title {id}"))
        .bind(conductor.map(|_| "worker"))
        .bind(conductor)
        .bind(started)
        .bind(finished)
        .execute(db)
        .await
        .unwrap();
    }

    async fn collected(db: &Db, conductor: &str) -> Vec<String> {
        collect(db, conductor, &HashMap::new()).await.into_iter().map(|r| r.id).collect()
    }

    /// The start guard's flip (`runs::start_failed`): `failed`, a new
    /// `finished_at`, `started_at` kept.
    async fn guard_flip(db: &Db, id: &str) {
        sqlx::query("UPDATE runs SET status = 'failed', finished_at = ? WHERE id = ? AND status = 'running'")
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(id)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_spawn_refused_before_its_start_is_not_collected() {
        let db = db().await;
        run(&db, "c-rs-a", None, "running", None, None).await;
        run(&db, "w-rs-a", Some("c-rs-a"), "fetched", None, None).await;
        refused("w-rs-a");
        crate::conductor::worker_cleanup::release_failed_worker(&db, Path::new("/nonexistent-root"), "w-rs-a", None).await;
        let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = 'w-rs-a'").fetch_one(&db).await.unwrap();
        assert_eq!(status, "failed");
        assert!(collected(&db, "c-rs-a").await.is_empty());
    }

    #[tokio::test]
    async fn a_spawn_refused_after_its_row_ran_is_not_collected() {
        let db = db().await;
        run(&db, "c-rs-b", None, "running", None, None).await;
        let started = chrono::Utc::now().to_rfc3339();
        run(&db, "w-rs-b", Some("c-rs-b"), "running", Some(&started), None).await;
        refused("w-rs-b");
        guard_flip(&db, "w-rs-b").await;
        assert!(collected(&db, "c-rs-b").await.is_empty());
    }

    #[tokio::test]
    async fn a_mixed_nudge_names_and_cards_only_the_other_workers() {
        let db = db().await;
        run(&db, "c-rs-mix", None, "running", None, None).await;
        run(&db, "w-rsmix1", Some("c-rs-mix"), "fetched", None, None).await;
        run(&db, "w-rsmix2", Some("c-rs-mix"), "done", Some("2026-01-03T00:00:00Z"), Some("2026-01-03T00:01:00Z")).await;
        refused("w-rsmix1");
        crate::conductor::worker_cleanup::release_failed_worker(&db, Path::new("/nonexistent-root"), "w-rsmix1", None).await;
        let results = collect(&db, "c-rs-mix", &HashMap::new()).await;
        assert_eq!(results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["w-rsmix2"]);
        let text = nudge_text(&results, "");
        assert!(text.contains("w-rsmix2"), "{text}");
        assert!(!text.contains("w-rsmix1"), "{text}");
        let cards = crate::conductor::nudge_delivery::sending("c-rs-mix", &results);
        assert_eq!(cards.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["w-rsmix2"]);
    }

    #[tokio::test]
    async fn a_refused_worker_resumed_later_is_reported_again() {
        let db = db().await;
        run(&db, "c-rs-res", None, "running", None, None).await;
        run(&db, "w-rs-res", Some("c-rs-res"), "fetched", None, None).await;
        refused("w-rs-res");
        crate::conductor::worker_cleanup::release_failed_worker(&db, Path::new("/nonexistent-root"), "w-rs-res", None).await;
        assert!(collected(&db, "c-rs-res").await.is_empty());
        // A resume (a newer start) that fails later is this worker's own turn.
        // Only its end state is written: `db.rs` checks every real switch to running.
        sqlx::query("UPDATE runs SET started_at = ?, finished_at = ?, status = 'failed' WHERE id = 'w-rs-res'")
            .bind((chrono::Utc::now() + chrono::Duration::seconds(1)).to_rfc3339())
            .bind((chrono::Utc::now() + chrono::Duration::seconds(2)).to_rfc3339())
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(collected(&db, "c-rs-res").await, ["w-rs-res"]);
    }

    #[tokio::test]
    async fn a_worker_that_started_and_failed_later_is_still_collected() {
        let db = db().await;
        run(&db, "c-rs-late", None, "running", None, None).await;
        run(&db, "w-rs-late", Some("c-rs-late"), "failed", Some("2026-01-03T00:00:00Z"), Some("2026-01-03T00:05:00Z")).await;
        assert_eq!(collected(&db, "c-rs-late").await, ["w-rs-late"]);
    }

    #[test]
    fn forget_drops_the_mark() {
        refused("w-rs-forget");
        assert!(is_refused("w-rs-forget", None));
        forget("w-rs-forget");
        assert!(!is_refused("w-rs-forget", None));
    }
}
