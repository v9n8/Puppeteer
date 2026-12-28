use super::*;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for q in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')",
        "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('a1', 'Work', '/tmp/a1', '2026-01-01')",
        "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('a2', 'Personal', '/tmp/a2', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, claude_account_id, created_at) VALUES ('r1', 'p', 'session', 'claude', 'a1', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, claude_account_id, created_at) VALUES ('r2', 'p', 'session', 'claude', 'a2', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, claude_account_id, created_at) VALUES ('r3', 'p', 'session', 'claude', NULL, '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, claude_account_id, created_at) VALUES ('r4', 'p', 'session', 'codex', NULL, '2026-01-01')",
    ] {
        sqlx::query(q).execute(&db).await.unwrap();
    }
    db
}

async fn usage(db: &Db, id: &str, run: &str, engine: &str, tokens: i64) {
    sqlx::query(
        "INSERT INTO run_usage (id, run_id, project_id, project_name, engine, total_tokens, cost_usd, created_at) \
             VALUES (?, ?, 'p', 'proj', ?, ?, 0, '2026-10-27T00:00:00Z')",
    )
    .bind(id)
    .bind(run)
    .bind(engine)
    .bind(tokens)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn ledger_rows_are_stamped_and_split_per_account() {
    let db = db().await;
    usage(&db, "u1", "r1", "claude", 100).await;
    usage(&db, "u2", "r1", "claude", 50).await;
    usage(&db, "u3", "r2", "claude", 30).await;
    usage(&db, "u4", "r3", "claude", 7).await;
    usage(&db, "u5", "r4", "codex", 1000).await;
    // The run moving to another account later must not rewrite history.
    sqlx::query("UPDATE runs SET claude_account_id = 'a2' WHERE id = 'r1'")
        .execute(&db)
        .await
        .unwrap();

    let all = usage_stats(&db, &StatsFilter::default()).await.unwrap();
    let split: Vec<(Option<&str>, Option<&str>, i64, i64)> = all
        .by_account
        .iter()
        .filter(|a| a.engine == "claude")
        .map(|a| (a.account_id.as_deref(), a.account_label.as_deref(), a.tokens, a.runs))
        .collect();
    assert_eq!(
        split,
        vec![
            (Some("a1"), Some("Work"), 150, 1),
            (Some("a2"), Some("Personal"), 30, 1),
            (None, None, 7, 1),
        ]
    );

    let a1 = usage_stats(&db, &StatsFilter { account_id: Some("a1".into()), ..Default::default() })
        .await
        .unwrap();
    assert_eq!(a1.summary.total_tokens, 150);

    // "No account" is Claude-only: codex usage never lands there.
    let none = usage_stats(&db, &StatsFilter { account_id: Some(NO_ACCOUNT.into()), ..Default::default() })
        .await
        .unwrap();
    assert_eq!(none.summary.total_tokens, 7);
}

/// The trash hides sessions, not the tokens they spent: the ledger keeps counting
/// them, as it does for a session deleted for good (`run_usage.deleted_run`).
#[tokio::test]
async fn usage_of_a_session_in_the_trash_still_counts() {
    let db = db().await;
    usage(&db, "u1", "r1", "claude", 100).await;
    usage(&db, "u2", "r2", "claude", 30).await;
    sqlx::query("UPDATE runs SET deleted_at = 'd' WHERE id = 'r1'").execute(&db).await.unwrap();
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p'").execute(&db).await.unwrap();
    let all = usage_stats(&db, &StatsFilter::default()).await.unwrap();
    assert_eq!((all.summary.total_tokens, all.summary.total_runs), (130, 2));
}

#[tokio::test]
async fn budget_guard_switched_off_never_blocks_a_run() {
    let db = db().await;
    let snapshot = serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": { "five_hour": {
            "utilization": 95.0,
            "resets_at": (Utc::now() + Duration::hours(2)).to_rfc3339(),
        } },
    });
    let set = |key: &'static str, value: String| {
        let db = db.clone();
        async move { crate::commands::settings::set_setting(&db, key, &value).await.unwrap() }
    };
    set("budget_5h_percent", "80".into()).await;
    set("plan_usage_codex", snapshot.to_string()).await;

    let err = enforce_budget(&db, "codex", None, false).await.unwrap_err();
    assert!(err.starts_with("BUDGET_EXCEEDED"), "{err}");
    assert!(guard_status(&db, "codex", None).await.unwrap().is_over);

    set("feature.usage.budget_guard", "false".into()).await;
    assert_eq!(enforce_budget(&db, "codex", None, false).await, Ok(()));
    let status = guard_status(&db, "codex", None).await.unwrap();
    assert!(!status.is_over, "no preflight prompt, no composer lock");
    assert_eq!(status.percent, 95, "the usage itself is still reported");

    set("feature.usage.budget_guard", "true".into()).await;
    set("feature.usage", "false".into()).await;
    assert_eq!(enforce_budget(&db, "codex", None, false).await, Ok(()), "module off");
}

/// The warning tier is reported next to the block tier but never blocks:
/// `is_over` and `enforce_budget` only follow `budget_*_percent`.
#[tokio::test]
async fn quota_warn_never_blocks_and_blocking_ignores_it() {
    let db = db().await;
    let snapshot = serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": { "five_hour": {
            "utilization": 85.0,
            "resets_at": (Utc::now() + Duration::hours(2)).to_rfc3339(),
        } },
    });
    let set = |key: &'static str, value: String| {
        let db = db.clone();
        async move { crate::commands::settings::set_setting(&db, key, &value).await.unwrap() }
    };
    set("plan_usage_codex", snapshot.to_string()).await;

    // Warn only: reported, run still allowed.
    set("quota_warn_percent", "80".into()).await;
    let status = guard_status(&db, "codex", None).await.unwrap();
    assert!(status.is_quota_warn && !status.is_over);
    assert_eq!(status.quota_warn_windows.len(), 1);
    assert_eq!(enforce_budget(&db, "codex", None, false).await, Ok(()));
    let badge = budget_status(&db, "plan_usage_codex").await;
    assert!(badge.is_quota_warn && !badge.is_over);

    // Block tier set below usage, warn off: blocked, no warning.
    set("quota_warn_percent", "".into()).await;
    set("budget_5h_percent", "80".into()).await;
    let status = guard_status(&db, "codex", None).await.unwrap();
    assert!(status.is_over && !status.is_quota_warn);
    assert!(enforce_budget(&db, "codex", None, false).await.is_err());

    // Warn below the block tier, usage between them: warned, not blocked.
    set("quota_warn_percent", "70".into()).await;
    set("budget_5h_percent", "90".into()).await;
    let status = guard_status(&db, "codex", None).await.unwrap();
    assert!(status.is_quota_warn && !status.is_over);
}

/// A weekly window the server marks `blocked` trips the guard even when another weekly
/// window shows a higher % below the block tier.
#[tokio::test]
async fn a_blocked_weekly_window_trips_the_guard_below_the_threshold() {
    let db = db().await;
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let snapshot = serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": {
            "seven_day": { "utilization": 60.0, "resets_at": future, "status": "allowed" },
            "seven_day_opus": { "utilization": 40.0, "resets_at": future, "status": "blocked" },
        },
    });
    let set = crate::commands::settings::set_setting;
    set(&db, "plan_usage", &snapshot.to_string()).await.unwrap();
    set(&db, "budget_week_percent", "90").await.unwrap();
    assert!(budget_status_for(&db, "claude", None).await.unwrap().is_over);
}

/// The reported period follows the window that drives `is_warning` / `is_over`, not only the
/// highest % against its threshold.
#[tokio::test]
async fn the_reported_period_is_the_warning_window() {
    let db = db().await;
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let snapshot = serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": {
            "five_hour": { "utilization": 70.0, "resets_at": future, "status": "allowed" },
            "seven_day": { "utilization": 40.0, "resets_at": future, "status": "warning" },
        },
    });
    let set = crate::commands::settings::set_setting;
    set(&db, "plan_usage", &snapshot.to_string()).await.unwrap();
    set(&db, "budget_5h_percent", "90").await.unwrap();
    set(&db, "budget_week_percent", "90").await.unwrap();
    let status = budget_status_for(&db, "claude", None).await.unwrap();
    assert_eq!((status.period.as_str(), status.percent, status.is_warning), ("week", 40, true));
}

/// A window over its threshold by % outranks one the server only marks `warning`, so a quota
/// stop resumes at the window that caused it.
#[tokio::test]
async fn the_reported_period_is_the_over_window() {
    let db = db().await;
    let future = (Utc::now() + Duration::hours(48)).to_rfc3339();
    let snapshot = serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": {
            "five_hour": { "utilization": 92.0, "resets_at": future },
            "seven_day": { "utilization": 50.0, "resets_at": future, "status": "warning" },
        },
    });
    let set = crate::commands::settings::set_setting;
    set(&db, "plan_usage", &snapshot.to_string()).await.unwrap();
    set(&db, "budget_5h_percent", "90").await.unwrap();
    set(&db, "budget_week_percent", "90").await.unwrap();
    let status = budget_status_for(&db, "claude", None).await.unwrap();
    assert_eq!((status.period.as_str(), status.percent, status.is_over), ("5h", 92, true));
}

/// Each Codex login has its own snapshot: the shared `~/.codex` keeps the
/// old key, an account gets its own, and only the run's one gates it.
#[tokio::test]
async fn codex_usage_and_blocking_are_per_account() {
    let db = db().await;
    for q in [
        "INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('x1', 'Work', '/tmp/x1', '2026-01-01')",
        "INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES ('x2', 'Home', '/tmp/x2', 1, '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, codex_account_id, session_id, created_at) VALUES ('cx1', 'p', 'session', 'codex', 'x1', 's1', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, session_id, created_at) VALUES ('cx-shared', 'p', 'session', 'codex', 's2', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('cx-new', 'p', 'session', 'codex', '2026-01-01')",
    ] {
        sqlx::query(q).execute(&db).await.unwrap();
    }
    assert_eq!(codex_plan_usage_key(None), "plan_usage_codex");
    assert_eq!(codex_plan_usage_key(Some(" ")), "plan_usage_codex");
    assert_eq!(codex_plan_usage_key(Some("x1")), "plan_usage_codex:x1");

    let snapshot = |pct: f64| {
        serde_json::json!({
            "captured_at": Utc::now().to_rfc3339(),
            "rate_limits_available": true,
            "windows": { "five_hour": {
                "utilization": pct,
                "resets_at": (Utc::now() + Duration::hours(2)).to_rfc3339(),
            } },
        })
        .to_string()
    };
    let set = crate::commands::settings::set_setting;
    set(&db, "budget_5h_percent", "80").await.unwrap();
    set(&db, &codex_plan_usage_key(Some("x1")), &snapshot(95.0)).await.unwrap();
    set(&db, &codex_plan_usage_key(Some("x2")), &snapshot(10.0)).await.unwrap();
    set(&db, &codex_plan_usage_key(None), &snapshot(40.0)).await.unwrap();

    assert!(enforce_budget(&db, "codex", Some("x1"), false).await.is_err());
    assert_eq!(enforce_budget(&db, "codex", Some("x2"), false).await, Ok(()));
    assert_eq!(enforce_budget(&db, "codex", None, false).await, Ok(()));
    // A Claude account of the same id reads its own key, not Codex's.
    assert_eq!(budget_status_for(&db, "claude", Some("x1")).await.unwrap().source, "disabled");

    // The preflight reads the account the run will run under.
    let account = |run: &'static str| {
        let db = db.clone();
        async move { resolve_account_for_budget(&db, "codex", Some(run), Some("p")).await }
    };
    assert_eq!(account("cx1").await.as_deref(), Some("x1"));
    assert_eq!(account("cx-shared").await, None, "a session on the shared login stays there");
    assert_eq!(account("cx-new").await.as_deref(), Some("x2"), "not started: the default");
    sqlx::query("UPDATE projects SET codex_account_id = 'x1' WHERE id = 'p'").execute(&db).await.unwrap();
    assert_eq!(account("cx-new").await.as_deref(), Some("x1"), "not started: the project's");
}

async fn count(db: &Db, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn reset_clears_the_ledger_and_the_baselines() {
    let db = db().await;
    usage(&db, "u1", "r1", "claude", 10).await;
    usage(&db, "u2", "r2", "claude", 20).await;
    sqlx::query("INSERT INTO run_usage_baseline (run_id, model_usage, carries_over, updated_at) VALUES ('r1', '{}', 0, 'c')")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(clear_usage_ledger(&db).await, Ok(2));
    assert_eq!((count(&db, "run_usage").await, count(&db, "run_usage_baseline").await), (0, 0));
}

/// A baseline left behind would make the next live turn difference against a wiped ledger:
/// a failed baseline delete fails the reset and keeps the ledger.
#[tokio::test]
async fn a_failed_baseline_delete_fails_the_reset_and_keeps_the_ledger() {
    let db = db().await;
    usage(&db, "u1", "r1", "claude", 10).await;
    sqlx::query("INSERT INTO run_usage_baseline (run_id, model_usage, carries_over, updated_at) VALUES ('r1', '{}', 0, 'c')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("CREATE TRIGGER no_clear BEFORE DELETE ON run_usage_baseline BEGIN SELECT RAISE(ABORT, 'locked'); END")
        .execute(&db)
        .await
        .unwrap();
    let err = clear_usage_ledger(&db).await.unwrap_err();
    assert!(err.contains("locked"), "{err}");
    assert_eq!((count(&db, "run_usage").await, count(&db, "run_usage_baseline").await), (1, 1));
}
