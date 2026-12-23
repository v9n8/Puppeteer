//! When the policy recomputes on its own, for the line of Settings › Routing:
//! the inputs of the gate in [`super::run`] and its thresholds, read by one
//! function so the line and the gate never disagree.

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::{finished_since, setting, should_recompute, CHECK_EVERY_HOURS, LAST_SETTING, MIN_HOURS_BETWEEN, MIN_NEW_RESULTS};
use crate::db::Db;
use crate::runs::routing::report::{self, Outcome};

/// The gate's inputs: the last recompute (None = never, or not RFC 3339) and
/// the counted results finished since (all of them when never).
pub(super) async fn gate_inputs(db: &Db) -> Result<(Option<DateTime<Utc>>, usize), String> {
    let last_raw = setting(db, LAST_SETTING).await.unwrap_or_default();
    let last = DateTime::parse_from_rfc3339(last_raw.trim()).ok().map(|t| t.with_timezone(&Utc));
    let since = last.map(|t| t.to_rfc3339()).unwrap_or_default();
    let new_results = finished_since(db, &since).await?.iter().filter(|r| report::outcome(r) != Outcome::NotCounted).count();
    Ok((last, new_results))
}

/// The automatic recompute as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Schedule {
    /// RFC 3339; None = never recomputed (or the stored time is unreadable).
    pub last_recompute_at: Option<String>,
    pub counted_since: usize,
    /// Both gates are met: the next check recomputes.
    pub due: bool,
    pub check_every_hours: u64,
    pub min_hours_between: i64,
    pub min_new_results: usize,
}

/// Read without the recompute lock: during a recompute the line may show the
/// count from before it until the next refresh, which is fine for a display.
pub(super) async fn status(db: &Db, now: DateTime<Utc>) -> Result<Schedule, String> {
    let (last, counted_since) = gate_inputs(db).await?;
    Ok(Schedule {
        last_recompute_at: last.map(|t| t.to_rfc3339()),
        counted_since,
        due: should_recompute(last, counted_since, now, false),
        check_every_hours: CHECK_EVERY_HOURS,
        min_hours_between: MIN_HOURS_BETWEEN,
        min_new_results: MIN_NEW_RESULTS,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{db, results_at};
    use super::super::{run, set, Recomputed};
    use super::*;
    use crate::runs::routing::tier::{Effort, Model, Tier};
    use chrono::Duration;

    const HERE: Tier = Tier { model: Model::Sonnet, effort: Effort::Medium };

    /// `n` worker rows finished at `at` with no check: not counted.
    async fn not_counted(db: &Db, n: usize, at: DateTime<Utc>) {
        let at = at.to_rfc3339();
        for _ in 0..n {
            sqlx::query(
                "INSERT INTO routing_decisions (id, created_at, finished_at, kind, decided_by, task_kind, requested_model, requested_effort, status) \
                 VALUES (?, ?, ?, 'worker', 'agent', 'test', 'sonnet', 'medium', 'completed')",
            )
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&at)
            .bind(&at)
            .execute(db)
            .await
            .unwrap();
        }
    }

    fn last() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-23T01:56:23Z").unwrap().with_timezone(&Utc)
    }

    /// The stored time, the counted results after it only, and the gates.
    #[tokio::test]
    async fn the_status_counts_counted_results_since_the_last_recompute() {
        let db = db().await;
        set(&db, LAST_SETTING, "2026-12-23T01:56:23Z").await.unwrap();
        results_at(&db, "test", HERE, 3, 2, last() + Duration::hours(1)).await;
        not_counted(&db, 4, last() + Duration::hours(1)).await;
        results_at(&db, "test", HERE, 5, 5, last() - Duration::hours(1)).await;
        let s = status(&db, last() + Duration::hours(2)).await.unwrap();
        assert_eq!(
            s,
            Schedule {
                last_recompute_at: Some("2026-12-23T01:56:23+00:00".into()),
                counted_since: 3,
                due: false,
                check_every_hours: 6,
                min_hours_between: 24,
                min_new_results: 20,
            }
        );
        assert_eq!(s.check_every_hours, CHECK_EVERY_HOURS);
    }

    /// Never recomputed, or a time that does not parse: every counted result.
    #[tokio::test]
    async fn with_no_readable_last_time_every_counted_result_counts() {
        let db = db().await;
        results_at(&db, "test", HERE, 5, 5, last() - Duration::days(3)).await;
        not_counted(&db, 2, last()).await;
        for _ in 0..2 {
            let s = status(&db, last()).await.unwrap();
            assert_eq!((s.last_recompute_at, s.counted_since), (None, 5));
            set(&db, LAST_SETTING, "garbage").await.unwrap();
        }
    }

    /// The line says "due" exactly when the gate lets a recompute through.
    #[tokio::test]
    async fn the_status_and_the_gate_agree() {
        let db = db().await;
        set(&db, LAST_SETTING, &last().to_rfc3339()).await.unwrap();
        results_at(&db, "test", HERE, 19, 19, last() + Duration::hours(1)).await;
        let now = last() + Duration::hours(25);
        let s = status(&db, now).await.unwrap();
        assert_eq!((s.counted_since, s.due), (19, false));
        assert_eq!(run(&db, false, now).await.unwrap(), Recomputed::Skipped);
        results_at(&db, "test", HERE, 1, 1, last() + Duration::hours(2)).await;
        let s = status(&db, now).await.unwrap();
        assert_eq!((s.counted_since, s.due), (20, true));
        assert_ne!(run(&db, false, now).await.unwrap(), Recomputed::Skipped);
    }

    /// Both gates: hours since the last time (none when never) and results.
    #[tokio::test]
    async fn due_needs_the_hours_and_the_results() {
        let now = last();
        for (ago, n, due) in [(Some(30), 25, true), (Some(10), 25, false), (None, 25, true), (None, 5, false)] {
            let db = db().await;
            if let Some(h) = ago {
                set(&db, LAST_SETTING, &(now - Duration::hours(h)).to_rfc3339()).await.unwrap();
            }
            results_at(&db, "test", HERE, n, n, now - Duration::hours(1)).await;
            assert_eq!(status(&db, now).await.unwrap().due, due, "{ago:?} hours ago, {n} results");
        }
    }

    /// "Update now" restarts both: the time is now and nothing counted since.
    #[tokio::test]
    async fn a_forced_recompute_resets_the_status() {
        let db = db().await;
        results_at(&db, "test", HERE, 4, 4, last() - Duration::hours(1)).await;
        run(&db, true, last()).await.unwrap();
        let s = status(&db, last()).await.unwrap();
        assert_eq!((s.last_recompute_at, s.counted_since), (Some(last().to_rfc3339()), 0));
    }
}
