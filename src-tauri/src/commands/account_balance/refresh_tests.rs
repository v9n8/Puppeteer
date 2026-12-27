//! The pre-swap usage refresh and the 60 s tick, on a database with a mock
//! refresher standing in for each engine's probe.

use super::tests::{claude_usage, codex_usage, defaults, fixture};
use super::*;
use crate::commands::accounts_sync::tests::fn_body;
use std::sync::{Arc, Mutex as StdMutex};

type Calls = Arc<StdMutex<Vec<String>>>;

/// Make `id`'s stored Codex snapshot `minutes` old.
async fn age_codex(db: &Db, id: &str, minutes: i64) {
    let key = stats::codex_plan_usage_key(Some(id));
    let mut snap: serde_json::Value = serde_json::from_str(&setting_value(db, &key).await.unwrap()).unwrap();
    snap["captured_at"] = (Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339().into();
    settings::set_setting(db, &key, &snap.to_string()).await.unwrap();
}

/// A refresher that records the id and, when given, writes that Codex usage.
fn mock(db: &Db, calls: &Calls, writes: Option<(f64, f64)>) -> impl FnOnce(String) -> std::pin::Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
    let (db, calls) = (db.clone(), calls.clone());
    move |id: String| {
        Box::pin(async move {
            calls.lock().unwrap().push(id.clone());
            if let Some((five, week)) = writes {
                codex_usage(&db, &id, five, week).await;
            }
            Ok(())
        })
    }
}

async fn eval_refreshing<F, Fut>(db: &Db, refresh: F) -> Option<String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    evaluate_refreshing(db, &EngineGuard::default(), BalanceEngine::Codex, Utc::now(), refresh, REFRESH_TIMEOUT).await.unwrap()
}

/// c1 (default) at 60 %, c2 at 20 % with a 30-minute-old snapshot.
async fn stale_c2(name: &str) -> (Db, std::path::PathBuf) {
    let (db, root) = fixture(name).await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    age_codex(&db, "c2", 30).await;
    (db, root)
}

#[tokio::test]
async fn a_stale_codex_target_is_refreshed_once_before_the_swap() {
    // E9: the fresh numbers no longer warrant the swap → none.
    let (db, root) = stale_c2("stale_worse").await;
    let calls = Calls::default();
    assert_eq!(eval_refreshing(&db, mock(&db, &calls, Some((70.0, 10.0)))).await, None);
    assert_eq!(*calls.lock().unwrap(), ["c2"]);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c1"]);
    // Still better after the refresh → swap.
    let (db2, root2) = stale_c2("stale_better").await;
    let calls = Calls::default();
    assert_eq!(eval_refreshing(&db2, mock(&db2, &calls, Some((20.0, 10.0)))).await.as_deref(), Some("c2"));
    assert_eq!(*calls.lock().unwrap(), ["c2"]);
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

#[tokio::test]
async fn a_fresh_target_or_no_due_swap_is_not_refreshed() {
    let (db, root) = fixture("fresh").await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    age_codex(&db, "c2", 5).await;
    let calls = Calls::default();
    assert_eq!(eval_refreshing(&db, mock(&db, &calls, None)).await.as_deref(), Some("c2"));
    assert!(calls.lock().unwrap().is_empty());

    // Cooldown, then a gap under the threshold: nothing due, nothing probed.
    let (db, root2) = stale_c2("cooldown").await;
    let recent = (Utc::now() - chrono::Duration::minutes(3)).to_rfc3339();
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", &recent).await.unwrap();
    assert_eq!(eval_refreshing(&db, mock(&db, &calls, None)).await, None);
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", "").await.unwrap();
    codex_usage(&db, "c1", 25.0, 10.0).await;
    assert_eq!(eval_refreshing(&db, mock(&db, &calls, None)).await, None);
    assert!(calls.lock().unwrap().is_empty());
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

#[tokio::test]
async fn a_failed_or_slow_refresh_falls_back_to_the_stored_numbers() {
    let (db, root) = stale_c2("refresh_err").await;
    let failing = |_: String| async { Err::<(), String>("probe failed".into()) };
    assert_eq!(eval_refreshing(&db, failing).await.as_deref(), Some("c2"));

    let (db, root2) = stale_c2("refresh_slow").await;
    let slow = |_: String| async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Ok::<(), String>(())
    };
    let started = std::time::Instant::now();
    let g = EngineGuard::default();
    let now = Utc::now();
    let out = evaluate_refreshing(&db, &g, BalanceEngine::Codex, now, slow, Duration::from_millis(50)).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    assert_eq!(out.as_deref(), Some("c2"));
    // The swap is stamped as of after the refresh, not before it.
    let stamp = setting_value(&db, "codex_auto_balance_last_swap_at").await.unwrap();
    let stamp = DateTime::parse_from_rfc3339(&stamp).unwrap().with_timezone(&Utc);
    assert!(stamp >= now + chrono::Duration::milliseconds(50), "{stamp} vs {now}");
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

/// The probe's error is CLI text and can echo a key. Current-thread test: the capture is thread-local.
#[tokio::test]
async fn a_failed_refresh_logs_its_error_redacted() {
    let (db, root) = stale_c2("refresh_err_log").await;
    let failing = |_: String| async { Err::<(), String>("probe failed: sk-ant-api03-AbCdEf0123456789xyz".into()) };
    let (lines, guard) = crate::log_capture::at(tracing::Level::WARN).with_second_dispatcher().start();
    eval_refreshing(&db, failing).await;
    drop(guard);
    let text = lines.text();
    assert!(text.contains("auto_balance_refresh_failed") && text.contains("probe failed: [redacted]"), "{text}");
    assert!(!text.contains("sk-ant-api03"), "{text}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn auto_balance_errors_are_logged_redacted() {
    let src = include_str!("../account_balance.rs").replace("\r\n", "\n");
    let code = &src[..src.find("#[cfg(test)]").unwrap()];
    assert!(!code.contains("error = %e"), "every auto-balance error goes through redact");
    assert_eq!(code.matches("error = %redact(&e)").count(), 3);
}

#[tokio::test]
async fn concurrent_evaluations_probe_a_stale_target_once() {
    // A usage write landing while the tick's refresh runs: the second
    // evaluation waits for the first refresh and reads its fresh numbers.
    let (db, root) = stale_c2("refresh_once").await;
    let calls = Calls::default();
    let slow = |db: Db, calls: Calls| {
        move |id: String| async move {
            calls.lock().unwrap().push(id.clone());
            tokio::time::sleep(Duration::from_millis(200)).await;
            codex_usage(&db, &id, 20.0, 10.0).await;
            Ok::<(), String>(())
        }
    };
    let g = EngineGuard::default();
    let (a, b) = tokio::join!(
        evaluate_refreshing(&db, &g, BalanceEngine::Codex, Utc::now(), slow(db.clone(), calls.clone()), REFRESH_TIMEOUT),
        evaluate_refreshing(&db, &g, BalanceEngine::Codex, Utc::now(), slow(db.clone(), calls.clone()), REFRESH_TIMEOUT),
    );
    assert_eq!(*calls.lock().unwrap(), ["c2"]);
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|r| r.is_some()).count(), 1);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c2"]);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn an_evaluation_waiting_on_a_refresh_stamps_after_the_wait() {
    // A shares the guard and runs a 200 ms probe of Claude's a2 (no snapshot);
    // B starts 50 ms later on fresh Codex numbers and waits for that refresh,
    // so its swap is stamped as of after the wait, not when it was asked.
    let (db, root) = fixture("refresh_wait").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    claude_usage(&db, "a1", 60.0, 10.0).await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    let g = EngineGuard::default();
    let probe = |_: String| async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok::<(), String>(())
    };
    let a = evaluate_refreshing(&db, &g, BalanceEngine::Claude, Utc::now(), probe, REFRESH_TIMEOUT);
    let b = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let asked = Utc::now();
        let unused = |_: String| async { Err::<(), String>("not stale".into()) };
        (asked, evaluate_refreshing(&db, &g, BalanceEngine::Codex, asked, unused, REFRESH_TIMEOUT).await)
    };
    let (_, (asked, out)) = tokio::join!(a, b);
    assert_eq!(out.unwrap().as_deref(), Some("c2"));
    let stamp = setting_value(&db, "codex_auto_balance_last_swap_at").await.unwrap();
    let stamp = DateTime::parse_from_rfc3339(&stamp).unwrap().with_timezone(&Utc);
    assert!(stamp >= asked + chrono::Duration::milliseconds(100), "{stamp} vs {asked}");
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_fresh_snapshot_without_usable_windows_is_not_probed() {
    // c2 was read 1 minute ago but reported no rate limits: probing it again
    // would not give a window either, so it is picked as untouched.
    let (db, root) = fixture("fresh_unusable").await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    let snap = serde_json::json!({ "captured_at": (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339(), "rate_limits_available": false });
    settings::set_setting(&db, &stats::codex_plan_usage_key(Some("c2")), &snap.to_string()).await.unwrap();
    let calls = Calls::default();
    assert_eq!(eval_refreshing(&db, mock(&db, &calls, None)).await.as_deref(), Some("c2"));
    assert!(calls.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn the_toggle_off_writes_nothing_and_probes_nothing() {
    // E10.
    let (db, root) = stale_c2("toggle_off").await;
    settings::set_setting(&db, "codex_auto_balance", "false").await.unwrap();
    let calls = Calls::default();
    assert_eq!(eval_refreshing(&db, mock(&db, &calls, None)).await, None);
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(defaults(&db, "codex_accounts").await, ["c1"]);
    assert!(setting_value(&db, "codex_auto_balance_last_swap_at").await.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn the_apply_lock_is_free_during_the_refresh() {
    let (db, root) = stale_c2("lock").await;
    let g = EngineGuard::default();
    let free = Arc::new(StdMutex::new(None));
    let seen = free.clone();
    let probe = |_: String| {
        let lock_free = g.apply.try_lock().is_ok();
        async move {
            *seen.lock().unwrap() = Some(lock_free);
            Ok::<(), String>(())
        }
    };
    evaluate_refreshing(&db, &g, BalanceEngine::Codex, Utc::now(), probe, REFRESH_TIMEOUT).await.unwrap();
    assert_eq!(*free.lock().unwrap(), Some(true));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn each_engine_refreshes_with_its_own_probe() {
    // E13, plus the start hook never waits on a probe.
    let src = include_str!("../account_balance.rs").replace("\r\n", "\n");
    let body = fn_body(&src, "refresh_target");
    let (claude, codex) = body.split_at(body.find("BalanceEngine::Codex =>").unwrap());
    assert!(claude.contains("BalanceEngine::Claude =>"));
    assert!(claude.contains("login_in_progress(") && claude.contains("refresh_claude_usage(") && !claude.contains("refresh_codex_usage("));
    assert!(codex.contains("refresh_codex_usage(") && !codex.contains("refresh_claude_usage("));
    assert!(fn_body(&src, "evaluate_and_maybe_swap").contains("refresh_target("));
    let start = fn_body(&src, "refresh_before_codex_start");
    assert!(start.contains("evaluate_with(") && !start.contains("evaluate_refreshing("));
    assert!(!claude_accounts::login_in_progress("nobody"));
}

/// A Claude snapshot with these windows (`(key, %, minutes to reset)`).
async fn claude_windows(db: &Db, id: &str, windows: &[(&str, f64, i64)]) {
    let mut w = serde_json::Map::new();
    for (key, util, reset_in) in windows {
        let at = (Utc::now() + chrono::Duration::minutes(*reset_in)).to_rfc3339();
        w.insert(key.to_string(), serde_json::json!({ "utilization": util, "resets_at": at, "status": null, "status_at": null }));
    }
    let snap = serde_json::json!({ "captured_at": Utc::now().to_rfc3339(), "rate_limits_available": true, "windows": w });
    settings::set_setting(db, &stats::claude_plan_usage_key(Some(id)), &snap.to_string()).await.unwrap();
}

async fn codex_windows(db: &Db, id: &str, rl: serde_json::Value) {
    assert!(crate::commands::codex_sessions::persist_codex_plan_usage(db, &stats::codex_plan_usage_key(Some(id)), &rl).await);
}

fn cx(percent: f64, mins: i64, reset_in: i64) -> serde_json::Value {
    let at = (Utc::now() + chrono::Duration::minutes(reset_in)).timestamp();
    serde_json::json!({ "usedPercent": percent, "windowDurationMins": mins, "resetsAt": at })
}

#[tokio::test]
async fn both_engines_follow_the_score() {
    // The score rules on each engine's stored shape.
    let g = BalanceGuard::default();
    // E1: default at 34 % with 3 h left, the other at 46 % with 50 min left.
    let (db, root) = fixture("e1").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    codex_windows(&db, "c1", serde_json::json!({ "primary": cx(34.0, 300, 180) })).await;
    codex_windows(&db, "c2", serde_json::json!({ "primary": cx(46.0, 300, 50) })).await;
    claude_windows(&db, "a1", &[("five_hour", 34.0, 180)]).await;
    claude_windows(&db, "a2", &[("five_hour", 46.0, 50)]).await;
    assert_eq!(evaluate_with(&db, g.of(BalanceEngine::Codex), BalanceEngine::Codex, Utc::now()).await.unwrap().as_deref(), Some("c2"));
    assert_eq!(evaluate_with(&db, g.of(BalanceEngine::Claude), BalanceEngine::Claude, Utc::now()).await.unwrap().as_deref(), Some("a2"));

    // E2: default 5h 10 % but its week at 92 % (5 days left); the other 40 % / 20 %.
    let (db, root2) = fixture("e2").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    codex_windows(&db, "c1", serde_json::json!({ "primary": cx(10.0, 300, 300), "secondary": cx(92.0, 10_080, 7_200) })).await;
    codex_windows(&db, "c2", serde_json::json!({ "primary": cx(40.0, 300, 300), "secondary": cx(20.0, 10_080, 7_200) })).await;
    claude_windows(&db, "a1", &[("five_hour", 10.0, 300), ("seven_day", 92.0, 7_200)]).await;
    claude_windows(&db, "a2", &[("five_hour", 40.0, 300), ("seven_day", 20.0, 7_200)]).await;
    assert_eq!(evaluate_with(&db, g.of(BalanceEngine::Codex), BalanceEngine::Codex, Utc::now()).await.unwrap().as_deref(), Some("c2"));
    assert_eq!(evaluate_with(&db, g.of(BalanceEngine::Claude), BalanceEngine::Claude, Utc::now()).await.unwrap().as_deref(), Some("a2"));
    let rec = compute_recommendation(&db, BalanceEngine::Claude).await.unwrap();
    assert!(rec.accounts.iter().all(|a| a.score > 0.0), "every account carries its score");
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

#[tokio::test]
async fn a_claude_stale_target_goes_to_the_claude_refresher() {
    // The Claude balancer hands its own account id to the refresher.
    let (db, root) = fixture("claude_stale").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    claude_usage(&db, "a1", 60.0, 10.0).await;
    let calls = Calls::default();
    let rec = calls.clone();
    let refresh = move |id: String| async move {
        rec.lock().unwrap().push(id);
        Ok::<(), String>(())
    };
    let out = evaluate_refreshing(&db, &EngineGuard::default(), BalanceEngine::Claude, Utc::now(), refresh, REFRESH_TIMEOUT).await.unwrap();
    assert_eq!(out.as_deref(), Some("a2"), "no snapshot: refreshed, then picked as untouched");
    assert_eq!(*calls.lock().unwrap(), ["a2"]);
    let _ = std::fs::remove_dir_all(root);
}

// ---------------------------------------------------------------------------
// The tick
// ---------------------------------------------------------------------------

#[test]
fn the_tick_runs_every_minute_for_both_engines() {
    assert_eq!(TICK, Duration::from_secs(60));
    assert!(include_str!("../../lib.rs").contains("commands::account_balance::start_tick(app.handle().clone());"));
    let src = include_str!("../account_balance.rs").replace("\r\n", "\n");
    let body = fn_body(&src, "start_tick");
    for needle in ["interval_at(", "MissedTickBehavior::Delay", "request_eval(&app, BalanceEngine::Claude)", "request_eval(&app, BalanceEngine::Codex)"] {
        assert!(body.contains(needle), "{needle}");
    }
}

#[tokio::test]
async fn the_next_tick_after_the_cooldown_swaps_without_new_usage() {
    // E8: cooldown 10, last swap 9 minutes ago, no usage update since.
    let (db, root) = fixture("tick").await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    let now = Utc::now();
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", &(now - chrono::Duration::minutes(9)).to_rfc3339()).await.unwrap();
    let g = EngineGuard::default();
    assert_eq!(evaluate_with(&db, &g, BalanceEngine::Codex, now).await.unwrap(), None);
    let next = now + chrono::Duration::minutes(2);
    assert_eq!(evaluate_with(&db, &g, BalanceEngine::Codex, next).await.unwrap().as_deref(), Some("c2"));
    let _ = std::fs::remove_dir_all(root);
}
