//! QO-08 cost: the history of each plan window's %.
//!
//! The settings key `plan_usage[:<id>]` / `plan_usage_codex[:<id>]` keeps only
//! the latest snapshot, so how far a window moved while some work ran is lost.
//! The cost calibration (dollars per % point of a window) needs that history:
//! every accepted snapshot write also stores one sample per window with a %.
//! Samples are local only (never in the settings backup or the run archive)
//! and kept for 45 days, deleted at startup.

use chrono::{DateTime, Utc};
use serde_json::Value;

/// The windows a plan-usage snapshot can carry (`snapshot.windows.<w>`).
const WINDOWS: [&str; 4] = ["five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet"];

/// How long samples are kept: a calibration reads the last 30 days, plus a
/// weekly window that began before them.
const KEEP_DAYS: i64 = 45;

/// The engine and account a plan-usage key belongs to (the inverse of
/// `stats::claude_plan_usage_key` / `codex_plan_usage_key`); `None` for any
/// other key. The Codex prefix is tested first: it starts with `plan_usage`.
fn account_of(key: &str) -> Option<(&'static str, Option<String>)> {
    let split = |rest: &str| match rest {
        "" => Some(None),
        _ => rest.strip_prefix(':').filter(|id| !id.is_empty()).map(|id| Some(id.to_string())),
    };
    if let Some(rest) = key.strip_prefix("plan_usage_codex") {
        return split(rest).map(|id| ("codex", id));
    }
    key.strip_prefix("plan_usage").and_then(split).map(|id| ("claude", id))
}

/// Store one sample per window of `snapshot` with a %. Errors are logged,
/// never returned: a sample must never fail the snapshot write it follows.
pub async fn record(
    db: &sqlx::SqlitePool,
    key: &str,
    snapshot: &Value,
    source: &str,
    run_id: Option<&str>,
    fetched_at: DateTime<Utc>,
) {
    let Some((engine, account_id)) = account_of(key) else {
        tracing::warn!(event = "plan_usage_sample_failed", key = %key, error = "unknown plan-usage key");
        return;
    };
    let fetched_at = fetched_at.to_rfc3339();
    for window in WINDOWS {
        let Some(w) = snapshot.get("windows").and_then(|ws| ws.get(window)) else {
            continue;
        };
        let Some(utilization) = w.get("utilization").and_then(Value::as_f64) else {
            continue;
        };
        let written = sqlx::query(
            "INSERT INTO plan_usage_samples \
             (engine, account_id, window, utilization, resets_at, fetched_at, source, run_id) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(engine)
        .bind(account_id.as_deref())
        .bind(window)
        .bind(utilization)
        .bind(w.get("resets_at").and_then(Value::as_str))
        .bind(&fetched_at)
        .bind(source)
        .bind(run_id)
        .execute(db)
        .await;
        if let Err(e) = written {
            tracing::warn!(event = "plan_usage_sample_failed", key = %key, window, error = %e);
        }
    }
}

/// Write a Codex snapshot as the latest state of its `key` and, once written,
/// sample it (source `codex`, no run id, fetched now). False when the write failed.
pub async fn write_codex(db: &sqlx::SqlitePool, key: &str, snapshot: &Value) -> bool {
    let written = sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(snapshot.to_string())
        .execute(db)
        .await
        .is_ok();
    if written {
        record(db, key, snapshot, "codex", None, Utc::now()).await;
    }
    written
}

/// Delete the samples fetched more than 45 days before `now`.
pub async fn prune(db: &sqlx::SqlitePool, now: DateTime<Utc>) -> Result<u64, sqlx::Error> {
    let cutoff = (now - chrono::Duration::days(KEEP_DAYS)).to_rfc3339();
    let done = sqlx::query("DELETE FROM plan_usage_samples WHERE fetched_at < ?").bind(cutoff).execute(db).await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::codex_sessions::persist_codex_plan_usage;
    use crate::runs::plan_usage_order::Origin;
    use crate::runs::sidecar::persist_plan_usage;
    use serde_json::json;

    async fn db() -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    type Sample = (String, Option<String>, String, f64, Option<String>, String, String, Option<String>);

    async fn samples(db: &sqlx::SqlitePool) -> Vec<Sample> {
        sqlx::query_as(
            "SELECT engine, account_id, window, utilization, resets_at, fetched_at, source, run_id \
             FROM plan_usage_samples ORDER BY id",
        )
        .fetch_all(db)
        .await
        .unwrap()
    }

    #[test]
    fn a_key_names_its_engine_and_account() {
        assert_eq!(account_of("plan_usage"), Some(("claude", None)));
        assert_eq!(account_of("plan_usage:a1"), Some(("claude", Some("a1".into()))));
        assert_eq!(account_of("plan_usage_codex"), Some(("codex", None)));
        assert_eq!(account_of("plan_usage_codex:x1"), Some(("codex", Some("x1".into()))));
        assert_eq!(account_of("plan_usage_other"), None);
        assert_eq!(account_of("plan_usage:"), None);
        assert_eq!(account_of("routing_policy"), None);
    }

    fn claude_usage(five_hour: f64) -> Value {
        json!({
            "rate_limits_available": true,
            "rate_limits": {
                "five_hour": { "utilization": five_hour, "resets_at": "2026-12-15T10:00:00+00:00" },
                "seven_day": { "utilization": 21.0, "resets_at": "2026-12-20T00:00:00+00:00" },
                "seven_day_opus": { "utilization": 5.0, "resets_at": "2026-12-20T00:00:00+00:00" },
            },
        })
    }

    #[tokio::test]
    async fn an_accepted_claude_write_stores_a_sample_per_window_with_a_percent() {
        let db = db().await;
        let t1 = Utc::now() - chrono::Duration::seconds(10);
        let run = Origin { source: "run", id: Some("r1"), fetched_at: t1 };
        assert!(persist_plan_usage(&db, "plan_usage:a1", &claude_usage(40.0), &run).await);

        let got = samples(&db).await;
        let at = t1.to_rfc3339();
        let sample = |window: &str, pct: f64, reset: &str| {
            let reset = Some(reset.to_string());
            ("claude".into(), Some("a1".into()), window.into(), pct, reset, at.clone(), "run".into(), Some("r1".into()))
        };
        assert_eq!(
            got,
            vec![
                sample("five_hour", 40.0, "2026-12-15T10:00:00+00:00"),
                sample("seven_day", 21.0, "2026-12-20T00:00:00+00:00"),
                sample("seven_day_opus", 5.0, "2026-12-20T00:00:00+00:00"),
            ]
        );

        // An older read is superseded: no snapshot write, no sample.
        let probe = Origin { source: "probe", id: Some("a1"), fetched_at: t1 - chrono::Duration::seconds(5) };
        assert!(!persist_plan_usage(&db, "plan_usage:a1", &claude_usage(30.0), &probe).await);
        assert_eq!(samples(&db).await.len(), 3);

        // A newer probe is sampled; a probe's id is an account, not a run.
        let probe = Origin { source: "probe", id: Some("a1"), fetched_at: t1 + chrono::Duration::seconds(5) };
        assert!(persist_plan_usage(&db, "plan_usage:a1", &claude_usage(45.0), &probe).await);
        let got = samples(&db).await;
        assert_eq!(got.len(), 6);
        assert_eq!((got[3].2.as_str(), got[3].3, got[3].6.as_str(), got[3].7.clone()), ("five_hour", 45.0, "probe", None));
    }

    #[tokio::test]
    async fn a_codex_snapshot_stores_its_five_hour_and_weekly_windows() {
        let db = db().await;
        let rl = json!({
            "primary": { "usedPercent": 38.0, "windowDurationMins": 300, "resetsAt": 1782373251i64 },
            "secondary": { "usedPercent": 12.0, "windowDurationMins": 10080, "resetsAt": 1785213453i64 },
        });
        assert!(persist_codex_plan_usage(&db, "plan_usage_codex:x1", &rl).await);
        let got = samples(&db).await;
        let rows: Vec<_> = got.iter().map(|s| (s.0.as_str(), s.1.as_deref(), s.2.as_str(), s.3, s.6.as_str(), s.7.clone())).collect();
        assert_eq!(
            rows,
            vec![
                ("codex", Some("x1"), "five_hour", 38.0, "codex", None),
                ("codex", Some("x1"), "seven_day", 12.0, "codex", None),
            ]
        );
        assert!(got.iter().all(|s| s.4.is_some()));

        // No usable window: nothing written, nothing sampled.
        let empty = json!({ "primary": { "windowDurationMins": 300 } });
        assert!(!persist_codex_plan_usage(&db, "plan_usage_codex", &empty).await);
        assert_eq!(samples(&db).await.len(), 2);
    }

    async fn insert_at(db: &sqlx::SqlitePool, at: DateTime<Utc>, pct: f64) {
        let snapshot = json!({ "windows": { "five_hour": { "utilization": pct } } });
        record(db, "plan_usage", &snapshot, "probe", None, at).await;
    }

    async fn kept(db: &sqlx::SqlitePool) -> Vec<f64> {
        sqlx::query_scalar("SELECT utilization FROM plan_usage_samples ORDER BY id").fetch_all(db).await.unwrap()
    }

    #[tokio::test]
    async fn prune_drops_samples_older_than_45_days() {
        let db = db().await;
        let now = Utc::now();
        insert_at(&db, now - chrono::Duration::days(46), 1.0).await;
        insert_at(&db, now - chrono::Duration::days(44), 2.0).await;
        assert_eq!(prune(&db, now).await.unwrap(), 1);
        assert_eq!(kept(&db).await, vec![2.0]);
    }

    #[tokio::test]
    async fn the_app_start_prunes_old_samples() {
        let dir = std::env::temp_dir().join(format!("puppeteer-samples-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.db");
        let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
        let old = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();
        sqlx::migrate!("./migrations").run(&old).await.unwrap();
        let now = Utc::now();
        insert_at(&old, now - chrono::Duration::days(46), 1.0).await;
        insert_at(&old, now - chrono::Duration::days(44), 2.0).await;
        old.close().await;

        let db = crate::db::init_db(&path).await.unwrap();
        assert_eq!(kept(&db).await, vec![2.0]);
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
