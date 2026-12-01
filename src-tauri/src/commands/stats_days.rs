//! Local calendar days for the Stats page. `run_usage.created_at` is a UTC
//! instant, but the page groups and filters by the user's own day: a run at
//! 06:30 in UTC+7 (23:30 UTC the evening before) belongs to that local morning.
//! The frontend sends its offset (minutes east of UTC); without it days are UTC.

use super::stats::StatsFilter;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use sqlx::{QueryBuilder, Sqlite};

fn zone(offset_min: i32) -> FixedOffset {
    // Out of range (beyond ±24 h) → UTC rather than an error: it only shifts days.
    FixedOffset::east_opt(offset_min.saturating_mul(60)).unwrap_or(FixedOffset::east_opt(0).unwrap())
}

/// `YYYY-MM-DD` of `created_at` at `offset_min` minutes east of UTC. A
/// timestamp without an offset is read as UTC; one that does not parse keeps
/// its first 10 characters.
pub fn local_day(created_at: &str, offset_min: i32) -> String {
    let utc = DateTime::parse_from_rfc3339(created_at)
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
                .iter()
                .find_map(|f| NaiveDateTime::parse_from_str(created_at, f).ok())
                .map(|n| n.and_utc())
        });
    match utc {
        Some(t) => t.with_timezone(&zone(offset_min)).format("%Y-%m-%d").to_string(),
        None => created_at.chars().take(10).collect(),
    }
}

/// The local days `from ..= to` (`YYYY-MM-DD`, either open) as the UTC
/// half-open range `[lo, hi)`: local midnight of `from`, local midnight after `to`.
pub fn local_bounds(
    from: Option<&str>,
    to: Option<&str>,
    offset_min: i32,
) -> Result<(Option<String>, Option<String>), String> {
    let east = Duration::seconds(zone(offset_min).local_minus_utc().into());
    let midnight = |day: &str, after: i64| -> Result<String, String> {
        let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|e| format!("invalid date '{day}': {e}"))?;
        let local = (d + Duration::days(after)).and_hms_opt(0, 0, 0).unwrap_or_default();
        Ok((local - east).and_utc().to_rfc3339_opts(SecondsFormat::Secs, true))
    };
    Ok((
        from.filter(|s| !s.is_empty()).map(|f| midnight(f, 0)).transpose()?,
        to.filter(|s| !s.is_empty()).map(|t| midnight(t, 1)).transpose()?,
    ))
}

/// Add the filter's local-day range to a query over `run_usage u`. Compared
/// with `julianday`, so stored offsets and fractional seconds do not matter.
pub fn push_bounds(qb: &mut QueryBuilder<'_, Sqlite>, filter: &StatsFilter) -> Result<(), String> {
    let (lo, hi) = local_bounds(filter.from.as_deref(), filter.to.as_deref(), filter.tz_offset_min.unwrap_or(0))?;
    if let Some(lo) = lo {
        qb.push(" AND julianday(u.created_at) >= julianday(").push_bind(lo).push(")");
    }
    if let Some(hi) = hi {
        qb.push(" AND julianday(u.created_at) < julianday(").push_bind(hi).push(")");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VN: i32 = 7 * 60;
    const NY: i32 = -5 * 60;

    #[test]
    fn local_day_follows_the_offset() {
        // 06:30 on Dec 1 in UTC+7 is 23:30 UTC on Nov 30.
        assert_eq!(local_day("2026-11-30T23:30:00.123456789+00:00", VN), "2026-12-01");
        assert_eq!(local_day("2026-11-30T23:30:00Z", 0), "2026-11-30");
        // 22:00 on Nov 30 in UTC−5 is 03:00 UTC on Dec 1.
        assert_eq!(local_day("2026-12-01T03:00:00Z", NY), "2026-11-30");
        // A stored non-UTC offset is converted, not cut.
        assert_eq!(local_day("2026-12-01T06:30:00+07:00", 0), "2026-11-30");
    }

    #[test]
    fn local_day_at_midnight() {
        assert_eq!(local_day("2026-11-30T17:00:00Z", VN), "2026-12-01");
        assert_eq!(local_day("2026-11-30T16:59:59Z", VN), "2026-11-30");
        assert_eq!(local_day("2026-12-01T05:00:00Z", NY), "2026-12-01");
        assert_eq!(local_day("2026-12-01T04:59:59Z", NY), "2026-11-30");
    }

    #[test]
    fn local_day_reads_naive_as_utc_and_keeps_junk() {
        assert_eq!(local_day("2026-11-30 23:30:00", VN), "2026-12-01");
        assert_eq!(local_day("2026-11-30T23:30:00", VN), "2026-12-01");
        assert_eq!(local_day("2026-11-30", VN), "2026-11-30");
        assert_eq!(local_day("c", VN), "c");
    }

    #[test]
    fn bounds_are_local_midnights_in_utc() {
        assert_eq!(
            local_bounds(Some("2026-12-01"), Some("2026-12-01"), VN).unwrap(),
            (Some("2026-11-30T17:00:00Z".into()), Some("2026-12-01T17:00:00Z".into()))
        );
        assert_eq!(
            local_bounds(Some("2026-12-01"), Some("2026-12-31"), NY).unwrap(),
            (Some("2026-12-01T05:00:00Z".into()), Some("2027-01-01T05:00:00Z".into()))
        );
        assert_eq!(local_bounds(None, Some(""), VN).unwrap(), (None, None));
        assert!(local_bounds(Some("12/01/2026"), None, VN).is_err());
    }

    async fn day_ids(db: &sqlx::SqlitePool, filter: &StatsFilter) -> Vec<String> {
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT u.id FROM run_usage u WHERE 1 = 1");
        push_bounds(&mut qb, filter).unwrap();
        qb.push(" ORDER BY u.id");
        qb.build_query_scalar().fetch_all(db).await.unwrap()
    }

    #[tokio::test]
    async fn filter_keeps_the_local_day_only() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE run_usage (id TEXT, created_at TEXT)").execute(&db).await.unwrap();
        for (id, at) in [
            ("a-before", "2026-11-30T16:59:59.999+00:00"),
            ("b-first", "2026-11-30T17:00:00.000000001+00:00"),
            ("c-morning", "2026-11-30T23:30:00Z"),
            ("d-last", "2026-12-01T16:59:59+00:00"),
            ("e-after", "2026-12-01T17:00:00Z"),
            ("f-junk", "c"),
        ] {
            sqlx::query("INSERT INTO run_usage (id, created_at) VALUES (?, ?)")
                .bind(id)
                .bind(at)
                .execute(&db)
                .await
                .unwrap();
        }
        let day = |tz: Option<i32>| StatsFilter {
            from: Some("2026-12-01".into()),
            to: Some("2026-12-01".into()),
            tz_offset_min: tz,
            ..Default::default()
        };
        assert_eq!(day_ids(&db, &day(Some(VN))).await, ["b-first", "c-morning", "d-last"]);
        // No offset sent: UTC days, as before.
        assert_eq!(day_ids(&db, &day(None)).await, ["d-last", "e-after"]);
        assert_eq!(day_ids(&db, &StatsFilter::default()).await.len(), 6);
    }

    #[tokio::test]
    async fn stats_group_runs_by_local_day() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for (id, at) in [("u1", "2026-11-30T23:30:00.5+00:00"), ("u2", "2026-12-01T10:00:00Z")] {
            sqlx::query("INSERT INTO run_usage (id, run_id, engine, total_tokens, created_at) VALUES (?, ?, 'claude', 10, ?)")
                .bind(id)
                .bind(id)
                .bind(at)
                .execute(&db)
                .await
                .unwrap();
        }
        let days = |f: StatsFilter| {
            let db = db.clone();
            async move {
                let r = super::super::stats::usage_stats(&db, &f).await.unwrap();
                r.daily.into_iter().map(|p| (p.date, p.runs)).collect::<Vec<_>>()
            }
        };
        let tz = |tz: Option<i32>| StatsFilter { tz_offset_min: tz, ..Default::default() };
        let dec1 = [("2026-12-01".to_string(), 2)];
        assert_eq!(days(tz(Some(VN))).await, dec1);
        assert_eq!(days(tz(None)).await, [("2026-11-30".to_string(), 1), ("2026-12-01".to_string(), 1)]);
        // "Today" in UTC+7 holds both runs.
        let today = StatsFilter { from: Some("2026-12-01".into()), to: Some("2026-12-01".into()), ..tz(Some(VN)) };
        assert_eq!(days(today).await, dec1);
    }
}
