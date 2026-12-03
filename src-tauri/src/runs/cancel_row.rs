//! The `cancelled` row of a Stop, written once the run is no longer live:
//! right away, or up to twice `STOP_GRACE` later when the Stop waits for the
//! turn to end (`commands::runs::cancel_run_inner` / `cancel_run_detached`).
//! A resume sent meanwhile (the user writes right after Stop) can mark a new
//! turn running before then; that turn is not the Stop's to cancel.

/// Marks the run cancelled unless its turn started after the Stop began
/// (`since`; both RFC 3339 UTC from chrono, so they compare as text).
/// `stamp_activity`: counts as user activity (floats the run in History).
pub(crate) async fn mark_cancelled(db: &sqlx::SqlitePool, run_id: &str, stamp_activity: bool, since: &str) -> Result<(), String> {
    let cancelled_at = crate::conductor::turn_key::stamp();
    let sql = if stamp_activity {
        "UPDATE runs SET status = 'cancelled', finished_at = ?, last_activity_at = ? \
         WHERE id = ? AND (started_at IS NULL OR started_at <= ?)"
    } else {
        "UPDATE runs SET status = 'cancelled', finished_at = ?, last_activity_at = COALESCE(last_activity_at, ?) \
         WHERE id = ? AND (started_at IS NULL OR started_at <= ?)"
    };
    sqlx::query(sql)
        .bind(&cancelled_at)
        .bind(&cancelled_at)
        .bind(run_id)
        .bind(since)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db_with_turn(started_at: &str) -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, started_at, created_at) \
             VALUES ('cr1', 'p1', 'session', 'running', 'claude', ?, 'c')",
        )
        .bind(started_at)
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn row(db: &sqlx::SqlitePool) -> (String, Option<String>) {
        sqlx::query_as("SELECT status, finished_at FROM runs WHERE id = 'cr1'").fetch_one(db).await.unwrap()
    }

    fn now() -> String {
        chrono::Utc::now().to_rfc3339()
    }

    async fn later() -> String {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        now()
    }

    #[tokio::test]
    async fn a_stop_cancels_its_own_turn() {
        for stamp_activity in [true, false] {
            let db = db_with_turn(&now()).await;
            let since = later().await;
            mark_cancelled(&db, "cr1", stamp_activity, &since).await.unwrap();
            let (status, finished_at) = row(&db).await;
            assert_eq!(status, "cancelled");
            assert!(finished_at.is_some());
        }
    }

    /// The Stop waited for its turn to end; a resume marked a new turn
    /// running meanwhile: it stays running.
    #[tokio::test]
    async fn a_turn_started_after_the_stop_stays_running() {
        for stamp_activity in [true, false] {
            let since = now();
            let db = db_with_turn(&later().await).await;
            mark_cancelled(&db, "cr1", stamp_activity, &since).await.unwrap();
            assert_eq!(row(&db).await, ("running".to_string(), None));
        }
    }
}
