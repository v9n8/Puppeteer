//! QO-08 cost: what one % point of a plan window is worth in USD at list
//! price, per engine, account and window (`k`), for showing a cost per
//! accepted result as a share of a window. Display only: the cost gate never
//! reads it.
//!
//! From the plan-window history (`plan_usage_samples`, QO-T30): the samples
//! of one window cycle share its reset; the cycle's cost is what the
//! account's runs cost between its first and last sample (`run_usage`).
//! A cycle counts when the window moved ≥ 5 points (whole-percent rounding
//! stays under ±20 %) and cost something; `k` is the median of the last 10.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::db::Db;

/// Resets this close are one cycle (as `plan_usage_order`'s same window).
const SAME_CYCLE_SLACK_SECS: i64 = 300;
/// A cycle counts when its window moved at least this many points …
const MIN_POINTS: f64 = 5.0;
/// … and `k` is the median of this many latest counted cycles …
const LAST_CYCLES: usize = 10;
/// … of which at least this many are needed.
const MIN_CYCLES: usize = 3;
/// Cycles further apart than this (max / min) make `k` uncertain: a likely
/// sign of use outside the app.
const MAX_SPREAD: f64 = 2.0;
/// The history read (the samples' own retention).
const DAYS: i64 = 45;

/// One plan-usage sample of a window, in time order.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub utilization: f64,
    pub resets_at: Option<String>,
    pub fetched_at: String,
}

/// A window cycle that moved enough: its first and last sample's time and
/// how many points it moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Cycle {
    pub from: String,
    pub to: String,
    pub points: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WindowK {
    pub window: String,
    /// `None` = not calibrated (fewer than 3 cycles).
    pub dollars_per_point: Option<f64>,
    /// Counted cycles.
    pub cycles: u32,
    pub uncertain: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AccountK {
    pub engine: String,
    /// `None` = the engine's shared / legacy login.
    pub account_id: Option<String>,
    /// `""` for the legacy login.
    pub label: String,
    pub is_default: bool,
    pub windows: Vec<WindowK>,
}

fn reset_secs(s: &Sample) -> Option<i64> {
    Some(DateTime::parse_from_rfc3339(s.resets_at.as_deref()?).ok()?.timestamp())
}

/// Pure: the cycles of one window's `samples` (time order) that moved
/// ≥ 5 points. A sample with no reset belongs to no cycle.
pub fn cycles(samples: &[Sample]) -> Vec<Cycle> {
    let mut groups: Vec<(i64, &Sample, &Sample)> = Vec::new();
    for (s, reset) in samples.iter().filter_map(|s| Some((s, reset_secs(s)?))) {
        match groups.last_mut() {
            Some((at, _, last)) if (reset - *at).abs() <= SAME_CYCLE_SLACK_SECS => *last = s,
            _ => groups.push((reset, s, s)),
        }
    }
    groups
        .into_iter()
        .map(|(_, first, last)| Cycle { from: first.fetched_at.clone(), to: last.fetched_at.clone(), points: last.utilization - first.utilization })
        .filter(|c| c.points >= MIN_POINTS)
        .collect()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    if v.len() % 2 == 0 { (v[mid - 1] + v[mid]) / 2.0 } else { v[mid] }
}

/// Pure (QO-AC97): `k` of one window from its cycles (oldest first) and what
/// each cost. A cycle that cost nothing does not count.
pub fn window_k(window: &str, cycles: &[(Cycle, f64)]) -> WindowK {
    let k: Vec<f64> = cycles.iter().filter(|(_, cost)| *cost > 0.0).map(|(c, cost)| cost / c.points).collect();
    let last = &k[k.len().saturating_sub(LAST_CYCLES)..];
    let calibrated = last.len() >= MIN_CYCLES;
    let (min, max) = last.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    WindowK {
        window: window.to_string(),
        dollars_per_point: calibrated.then(|| median(last.to_vec())),
        cycles: k.len() as u32,
        uncertain: calibrated && max > MAX_SPREAD * min,
    }
}

/// What the runs of one account cost in `(from, to]`: Claude by the usage
/// row's account, Codex by its run's current account. `None` = the legacy
/// login (NULL). `TOTAL`, not `COALESCE(SUM(..), 0)`: an empty span must
/// still be a REAL, which is all sqlx decodes into `f64`.
async fn interval_cost(db: &Db, engine: &str, account: Option<&str>, from: &str, to: &str) -> Result<f64, String> {
    let sql = if engine == "codex" {
        "SELECT TOTAL(u.cost_usd) FROM run_usage u JOIN runs r ON r.id = u.run_id \
         WHERE u.engine = 'codex' AND r.codex_account_id IS ? AND u.created_at > ? AND u.created_at <= ?"
    } else {
        "SELECT TOTAL(cost_usd) FROM run_usage \
         WHERE engine = 'claude' AND claude_account_id IS ? AND created_at > ? AND created_at <= ?"
    };
    sqlx::query_scalar(sql).bind(account).bind(from).bind(to).fetch_one(db).await.map_err(|e| e.to_string())
}

async fn account_info(db: &Db, engine: &str, account: Option<&str>) -> Result<(String, bool), String> {
    let Some(id) = account else { return Ok((String::new(), false)) };
    let table = if engine == "codex" { "codex_accounts" } else { "claude_accounts" };
    let row: Option<(String, i64)> = sqlx::query_as(&format!("SELECT label, is_default FROM {table} WHERE id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(row.map_or_else(|| (id.to_string(), false), |(label, d)| (label, d != 0)))
}

type Key = (String, Option<String>);

/// `k` of every account and window with samples in the last 45 days.
pub async fn load(db: &Db, now: DateTime<Utc>) -> Result<Vec<AccountK>, String> {
    let since = (now - chrono::Duration::days(DAYS)).to_rfc3339();
    let rows: Vec<(String, Option<String>, String, f64, Option<String>, String)> = sqlx::query_as(
        "SELECT engine, account_id, window, utilization, resets_at, fetched_at FROM plan_usage_samples \
         WHERE fetched_at >= ? ORDER BY engine, account_id, window, fetched_at",
    )
    .bind(since)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut by_account: BTreeMap<Key, BTreeMap<String, Vec<Sample>>> = BTreeMap::new();
    for (engine, account_id, window, utilization, resets_at, fetched_at) in rows {
        by_account.entry((engine, account_id)).or_default().entry(window).or_default().push(Sample { utilization, resets_at, fetched_at });
    }
    let mut out = Vec::new();
    for ((engine, account_id), windows) in by_account {
        let mut ks = Vec::new();
        for (window, samples) in windows {
            let mut costed = Vec::new();
            for c in cycles(&samples) {
                let cost = interval_cost(db, &engine, account_id.as_deref(), &c.from, &c.to).await?;
                costed.push((c, cost));
            }
            ks.push(window_k(&window, &costed));
        }
        let (label, is_default) = account_info(db, &engine, account_id.as_deref()).await?;
        out.push(AccountK { engine, account_id, label, is_default, windows: ks });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(utilization: f64, reset: &str, at: &str) -> Sample {
        Sample { utilization, resets_at: Some(reset.into()), fetched_at: at.into() }
    }

    fn cycle(points: f64) -> Cycle {
        Cycle { from: "a".into(), to: "b".into(), points }
    }

    /// Resets a few seconds apart are one cycle; one that moved under 5
    /// points does not count; a sample with no reset is skipped.
    #[test]
    fn samples_group_into_cycles_by_their_reset() {
        let samples = [
            sample(10.0, "2026-12-01T10:00:00.4+00:00", "2026-12-01T05:10:00+00:00"),
            Sample { resets_at: None, ..sample(90.0, "", "2026-12-01T06:00:00+00:00") },
            sample(25.0, "2026-12-01T09:59:59.9+00:00", "2026-12-01T09:00:00+00:00"),
            sample(3.0, "2026-12-01T15:00:00+00:00", "2026-12-01T10:30:00+00:00"),
            sample(7.0, "2026-12-01T15:00:00+00:00", "2026-12-01T14:00:00+00:00"),
        ];
        assert_eq!(
            cycles(&samples),
            vec![Cycle { from: "2026-12-01T05:10:00+00:00".into(), to: "2026-12-01T09:00:00+00:00".into(), points: 15.0 }]
        );
    }

    /// QO-AC97: 3 cycles → their median; under 3 → not calibrated; max / min
    /// over 2 → uncertain; a cycle that cost nothing does not count.
    #[test]
    fn k_is_the_median_of_three_or_more_cycles() {
        // $ per point: 0.125, 0.1875, 0.25 (max / min exactly 2: still certain).
        let three = [(cycle(8.0), 1.0), (cycle(16.0), 3.0), (cycle(8.0), 2.0), (cycle(8.0), 0.0)];
        assert_eq!(
            window_k("five_hour", &three),
            WindowK { window: "five_hour".into(), dollars_per_point: Some(0.1875), cycles: 3, uncertain: false }
        );
        let two = &three[..2];
        assert_eq!(window_k("five_hour", two).dollars_per_point, None);
        assert!(!window_k("five_hour", two).uncertain);
        // 0.10 … 0.25: max / min 2.5.
        let spread = [(cycle(10.0), 1.0), (cycle(10.0), 1.5), (cycle(10.0), 2.5), (cycle(10.0), 1.2)];
        let k = window_k("seven_day", &spread);
        assert_eq!((k.dollars_per_point.map(|v| (v * 1000.0).round()), k.uncertain), (Some(135.0), true));
    }

    /// Only the last 10 counted cycles make `k`.
    #[test]
    fn k_reads_the_last_ten_cycles() {
        let mut all: Vec<(Cycle, f64)> = (0..5).map(|_| (cycle(10.0), 10.0)).collect();
        all.extend((0..10).map(|_| (cycle(10.0), 1.0)));
        let k = window_k("five_hour", &all);
        assert_eq!((k.dollars_per_point, k.cycles, k.uncertain), (Some(0.1), 15, false));
    }

    /// The loader: an account's cycles priced on its own usage in each
    /// cycle's span, with its label.
    #[tokio::test]
    async fn load_prices_each_cycle_on_the_accounts_usage() {
        let db = crate::runs::routing::policy::tests::db().await;
        sqlx::query(
            "INSERT INTO claude_accounts (id, label, config_dir, is_default, created_at) VALUES ('a1', 'Work', '/w', 1, 'x')",
        )
        .execute(&db)
        .await
        .unwrap();
        let now = Utc::now();
        let at = |h: i64| (now - chrono::Duration::hours(h)).to_rfc3339();
        for day in 0..3i64 {
            let reset = (now - chrono::Duration::days(day) + chrono::Duration::hours(2)).to_rfc3339();
            let (first, last) = (day * 24 + 4, day * 24 + 1);
            for (u, h) in [(10.0, first), (20.0, last)] {
                sqlx::query(
                    "INSERT INTO plan_usage_samples (engine, account_id, window, utilization, resets_at, fetched_at, source) \
                     VALUES ('claude', 'a1', 'five_hour', ?, ?, ?, 'run')",
                )
                .bind(u)
                .bind(&reset)
                .bind(at(h))
                .execute(&db)
                .await
                .unwrap();
            }
            // $2 inside the cycle, $5 of another account, $7 outside it.
            for (account, cost, h) in [("a1", 2.0, day * 24 + 2), ("a2", 5.0, day * 24 + 2), ("a1", 7.0, day * 24 + 10)] {
                sqlx::query("INSERT INTO run_usage (id, engine, cost_usd, created_at, claude_account_id) VALUES (?, 'claude', ?, ?, ?)")
                    .bind(uuid::Uuid::new_v4().to_string())
                    .bind(cost)
                    .bind(at(h))
                    .bind(account)
                    .execute(&db)
                    .await
                    .unwrap();
            }
        }
        let k = load(&db, now).await.unwrap();
        assert_eq!(
            k,
            vec![AccountK {
                engine: "claude".into(),
                account_id: Some("a1".into()),
                label: "Work".into(),
                is_default: true,
                windows: vec![WindowK { window: "five_hour".into(), dollars_per_point: Some(0.2), cycles: 3, uncertain: false }],
            }]
        );
    }

    async fn claude_usage(db: &Db, account: Option<&str>, cost: f64, at: &str) {
        sqlx::query("INSERT INTO run_usage (id, engine, cost_usd, created_at, claude_account_id) VALUES (?, 'claude', ?, ?, ?)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(cost)
            .bind(at)
            .bind(account)
            .execute(db)
            .await
            .unwrap();
    }

    const FROM: &str = "2026-12-01T05:00:00+00:00";
    const TO: &str = "2026-12-01T10:00:00+00:00";

    /// A cycle no run used costs 0, not an error: SQLite's empty sum must
    /// still decode as a float.
    #[tokio::test]
    async fn a_claude_cycle_with_no_usage_costs_nothing() {
        let db = crate::runs::routing::policy::tests::db().await;
        assert_eq!(interval_cost(&db, "claude", Some("a1"), FROM, TO).await, Ok(0.0));
        assert_eq!(interval_cost(&db, "claude", None, FROM, TO).await, Ok(0.0));
    }

    /// Codex prices by the run's account: usage of another account or outside
    /// the span leaves the cycle at 0.
    #[tokio::test]
    async fn a_codex_cycle_with_no_usage_of_its_account_costs_nothing() {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('c1', 'c', '/c', 'c'), ('c2', 'd', '/d', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, codex_account_id, status, created_at) \
             VALUES ('x', 'p1', 'session', 'codex', 'c1', 'done', 'c'), ('y', 'p1', 'session', 'codex', 'c2', 'done', 'c')",
        )
        .execute(&db)
        .await
        .unwrap();
        for (run, at) in [("y", "2026-12-01T06:00:00+00:00"), ("x", "2026-12-01T11:00:00+00:00")] {
            sqlx::query("INSERT INTO run_usage (id, run_id, engine, cost_usd, created_at) VALUES (?, ?, 'codex', 3.0, ?)")
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(run)
                .bind(at)
                .execute(&db)
                .await
                .unwrap();
        }
        assert_eq!(interval_cost(&db, "codex", Some("c1"), FROM, TO).await, Ok(0.0));
    }

    /// Only the account's rows in `(from, to]` add up.
    #[tokio::test]
    async fn a_cycle_sums_only_its_accounts_usage_in_its_span() {
        let db = crate::runs::routing::policy::tests::db().await;
        claude_usage(&db, Some("a1"), 2.0, "2026-12-01T06:00:00+00:00").await;
        claude_usage(&db, Some("a1"), 0.5, TO).await;
        claude_usage(&db, Some("a1"), 7.0, FROM).await;
        claude_usage(&db, Some("a2"), 5.0, "2026-12-01T06:00:00+00:00").await;
        assert_eq!(interval_cost(&db, "claude", Some("a1"), FROM, TO).await, Ok(2.5));
    }

    /// One cycle with no usage does not fail the loader; it is skipped like
    /// any cycle that cost nothing.
    #[tokio::test]
    async fn load_skips_a_cycle_with_no_usage() {
        let db = crate::runs::routing::policy::tests::db().await;
        let now = Utc::now();
        let at = |h: i64| (now - chrono::Duration::hours(h)).to_rfc3339();
        for day in 0..4i64 {
            let reset = (now - chrono::Duration::days(day) + chrono::Duration::hours(2)).to_rfc3339();
            for (u, h) in [(10.0, day * 24 + 4), (20.0, day * 24 + 1)] {
                sqlx::query(
                    "INSERT INTO plan_usage_samples (engine, account_id, window, utilization, resets_at, fetched_at, source) \
                     VALUES ('claude', 'a1', 'five_hour', ?, ?, ?, 'run')",
                )
                .bind(u)
                .bind(&reset)
                .bind(at(h))
                .execute(&db)
                .await
                .unwrap();
            }
            // The oldest cycle had no run at all.
            if day < 3 {
                claude_usage(&db, Some("a1"), 2.0, &at(day * 24 + 2)).await;
            }
        }
        let k = load(&db, now).await.unwrap();
        assert_eq!(
            k.iter().map(|a| a.windows.clone()).collect::<Vec<_>>(),
            vec![vec![WindowK { window: "five_hour".into(), dollars_per_point: Some(0.2), cycles: 3, uncertain: false }]]
        );
    }
}
