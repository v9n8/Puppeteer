//! Database rows the automatic cleanup prunes: Remote audit entries past their
//! retention and routing decisions of runs that no longer exist. Rows only; files
//! are the categories' job. The automatic cleanup also refreshes the query
//! planner's statistics. A manual cleanup does neither.

use super::Ctx;
use crate::db::Db;
use chrono::{DateTime, Duration, Utc};

/// Remote audit entries serve security investigations: kept at least this long.
const AUDIT_MIN_DAYS: u32 = 180;

/// Delete the rows past their age at `now`; returns (audit rows, routing rows).
/// Times are RFC 3339 from `to_rfc3339()` on both sides, so a string compare
/// orders them.
pub(super) async fn prune(db: &Db, now: DateTime<Utc>, days: u32) -> Result<(u64, u64), String> {
    let audit_cut = (now - Duration::days(i64::from(days.max(AUDIT_MIN_DAYS)))).to_rfc3339();
    // The routing report and the policy update read 30 days back, purged runs
    // included (no foreign key on purpose): a shorter N must not cut into that.
    let routing_days = i64::from(days).max(crate::runs::routing::update::WINDOW_DAYS);
    let routing_cut = (now - Duration::days(routing_days)).to_rfc3339();
    let audit = sqlx::query("DELETE FROM remote_audit WHERE ts < ?")
        .bind(audit_cut)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    // A run in the Trash still has its row: its decisions are not orphans. The
    // policy update picks rows by `finished_at`, so a row finished after the cut
    // stays. The `created_at < ?1` term is implied by the COALESCE one; it stays
    // so `idx_routing_decisions_created` can narrow the scan.
    let routing = sqlx::query(
        "DELETE FROM routing_decisions WHERE run_id IS NOT NULL AND created_at < ?1 \
         AND COALESCE(finished_at, created_at) < ?1 \
         AND NOT EXISTS (SELECT 1 FROM runs WHERE runs.id = routing_decisions.run_id)",
    )
    .bind(routing_cut)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    Ok((audit, routing))
}

/// After an automatic cleanup: [`prune`], logged, then [`crate::db::optimize`];
/// a failure never fails the cleanup. `None` for a manual one.
pub(super) async fn after_cleanup(ctx: &Ctx) -> Option<(u64, u64)> {
    if ctx.manual {
        return None;
    }
    let pruned = match prune(&ctx.db, ctx.now, ctx.days).await {
        Ok((audit, routing)) => {
            tracing::info!(event = "storage_cleanup_rows_pruned", audit, routing);
            Some((audit, routing))
        }
        Err(error) => {
            tracing::warn!(event = "storage_cleanup_rows_prune_failed", %error);
            None
        }
    };
    // Statistics do not depend on the prune: a failed prune still refreshes them.
    crate::db::optimize(&ctx.db).await;
    pruned
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn bare_db() -> Db {
        sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap()
    }

    /// A migrated database with one live run, `live`.
    async fn db() -> Db {
        let db = bare_db().await;
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at, status) VALUES ('live', 'p1', 'session', 'c', 'running')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    fn ago(now: DateTime<Utc>, days: i64) -> String {
        (now - Duration::days(days)).to_rfc3339()
    }

    async fn audit(db: &Db, id: &str, ts: &str) {
        sqlx::query("INSERT INTO remote_audit (id, ts, action, result) VALUES (?, ?, 'start_run', 'accepted')")
            .bind(id)
            .bind(ts)
            .execute(db)
            .await
            .unwrap();
    }

    async fn decision(db: &Db, id: &str, run_id: Option<&str>, created_at: &str) {
        sqlx::query("INSERT INTO routing_decisions (id, run_id, created_at, kind, decided_by) VALUES (?, ?, ?, 'subagent', 'agent')")
            .bind(id)
            .bind(run_id)
            .bind(created_at)
            .execute(db)
            .await
            .unwrap();
    }

    async fn ids(db: &Db, table: &str) -> Vec<String> {
        sqlx::query_scalar(&format!("SELECT id FROM {table} ORDER BY id")).fetch_all(db).await.unwrap()
    }

    fn ctx(db: &Db, manual: bool) -> Ctx {
        Ctx { manual, ..Ctx::new(db.clone(), std::env::temp_dir(), 30, crate::runs::new_registry(), None) }
    }

    #[tokio::test]
    async fn audit_older_than_180_days_goes_at_n_30() {
        let db = db().await;
        let now = Utc::now();
        audit(&db, "a200", &ago(now, 200)).await;
        audit(&db, "a100", &ago(now, 100)).await;
        let (gone, _) = prune(&db, now, 30).await.unwrap();
        assert_eq!(gone, 1);
        assert_eq!(ids(&db, "remote_audit").await, ["a100"]);
    }

    #[tokio::test]
    async fn audit_is_kept_for_n_when_n_is_longer() {
        let db = db().await;
        let now = Utc::now();
        audit(&db, "a200", &ago(now, 200)).await;
        audit(&db, "a400", &ago(now, 400)).await;
        assert_eq!(prune(&db, now, 365).await.unwrap().0, 1);
        assert_eq!(ids(&db, "remote_audit").await, ["a200"]);
    }

    /// Only a decision of a run that is gone, and older than N, goes; usage and
    /// deleted-session rows are never touched.
    #[tokio::test]
    async fn only_old_orphan_decisions_go() {
        let db = db().await;
        let now = Utc::now();
        decision(&db, "orphan_old", Some("gone"), &ago(now, 40)).await;
        decision(&db, "orphan_new", Some("gone"), &ago(now, 10)).await;
        decision(&db, "live_old", Some("live"), &ago(now, 40)).await;
        decision(&db, "null_old", None, &ago(now, 40)).await;
        sqlx::query("INSERT INTO run_usage (id, run_id, engine, created_at) VALUES ('u1', 'gone', 'claude', ?)")
            .bind(ago(now, 400))
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO deleted_sessions (project_id, session_id, deleted_at) VALUES ('p1', 's1', ?)")
            .bind(ago(now, 400))
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(prune(&db, now, 30).await.unwrap(), (0, 1));
        assert_eq!(ids(&db, "routing_decisions").await, ["live_old", "null_old", "orphan_new"]);
        assert_eq!(ids(&db, "run_usage").await, ["u1"]);
        let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deleted_sessions").fetch_one(&db).await.unwrap();
        assert_eq!(sessions, 1);
    }

    /// The routing report and the policy update read 30 days back, purged runs
    /// included: a short N does not cut into that.
    #[tokio::test]
    async fn an_orphan_inside_the_routing_window_stays_at_a_short_n() {
        let db = db().await;
        let now = Utc::now();
        decision(&db, "orphan_20", Some("gone"), &ago(now, 20)).await;
        decision(&db, "orphan_40", Some("gone"), &ago(now, 40)).await;
        assert_eq!(prune(&db, now, 7).await.unwrap(), (0, 1));
        assert_eq!(ids(&db, "routing_decisions").await, ["orphan_20"]);
    }

    /// The policy update picks rows by `finished_at`: an orphan started before
    /// the cut but finished after it is still read, so it stays.
    #[tokio::test]
    async fn an_orphan_finished_inside_the_window_stays() {
        let db = db().await;
        let now = Utc::now();
        decision(&db, "finished_20", Some("gone"), &ago(now, 40)).await;
        decision(&db, "finished_35", Some("gone"), &ago(now, 40)).await;
        for (id, days) in [("finished_20", 20), ("finished_35", 35)] {
            sqlx::query("UPDATE routing_decisions SET finished_at = ? WHERE id = ?")
                .bind(ago(now, days))
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
        assert_eq!(prune(&db, now, 30).await.unwrap(), (0, 1));
        assert_eq!(ids(&db, "routing_decisions").await, ["finished_20"]);
    }

    #[tokio::test]
    async fn a_manual_cleanup_prunes_no_row() {
        let db = db().await;
        let now = Utc::now();
        audit(&db, "a400", &ago(now, 400)).await;
        decision(&db, "orphan_old", Some("gone"), &ago(now, 400)).await;
        assert_eq!(after_cleanup(&ctx(&db, true)).await, None);
        assert_eq!(ids(&db, "remote_audit").await, ["a400"]);
        assert_eq!(ids(&db, "routing_decisions").await, ["orphan_old"]);
        assert_eq!(after_cleanup(&ctx(&db, false)).await, Some((1, 1)));
        assert!(ids(&db, "remote_audit").await.is_empty());
        assert!(ids(&db, "routing_decisions").await.is_empty());
    }

    #[tokio::test]
    async fn only_an_automatic_cleanup_refreshes_the_statistics() {
        let db = db().await;
        let stats = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'sqlite_stat1'";
        after_cleanup(&ctx(&db, true)).await;
        assert_eq!(sqlx::query_scalar::<_, i64>(stats).fetch_one(&db).await.unwrap(), 0);
        after_cleanup(&ctx(&db, false)).await;
        assert_eq!(sqlx::query_scalar::<_, i64>(stats).fetch_one(&db).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_failed_prune_is_logged_not_raised() {
        let db = bare_db().await;
        assert!(prune(&db, Utc::now(), 30).await.is_err());
        assert_eq!(after_cleanup(&ctx(&db, false)).await, None);
    }
}
