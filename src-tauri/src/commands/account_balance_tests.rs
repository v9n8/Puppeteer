use super::*;
use crate::commands::accounts_sync::tests::fn_body;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A shared-shape plan snapshot (what both engines store), windows live.
fn snap(five: Option<f64>, week: Option<f64>) -> serde_json::Value {
    let soon = (Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let later = (Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let w = |u: Option<f64>, at: &str| serde_json::json!({ "utilization": u, "resets_at": at, "status": null });
    serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": { "five_hour": w(five, &soon), "seven_day": w(week, &later) },
    })
}

fn acct(id: &str, is_default: bool, five: Option<f64>) -> AccountInput {
    AccountInput {
        id: id.into(),
        label: id.to_uppercase(),
        status: "ready".into(),
        is_default,
        over_tier: false,
        snapshot: five.map(|f| snap(Some(f), Some(1.0))),
    }
}

fn on(last_swap_at: Option<String>) -> BalanceSettings {
    BalanceSettings { enabled: true, threshold_pct: 10.0, min_swap_minutes: 10, last_swap_at }
}

fn ago(minutes: i64) -> Option<String> {
    Some((Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339())
}

fn swap(to: &str, quota: bool) -> Action {
    Action::Swap { to: to.into(), quota }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer_balance_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Project `p1`; ready Codex accounts `c1` (default), `c2` with homes under a
/// scratch dir; ready Claude accounts `a1` (default), `a2`; the Codex toggle
/// on, threshold 10, cooldown 10, no block tier.
async fn fixture(name: &str) -> (Db, PathBuf) {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let root = scratch(name);
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')").execute(&db).await.unwrap();
    for (id, default) in [("c1", 1), ("c2", 0)] {
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, ?)")
            .bind(id)
            .bind(id.to_uppercase())
            .bind(root.join(id).to_string_lossy().to_string())
            .bind(default)
            .bind(format!("2026-01-0{}", if id == "c1" { 1 } else { 2 }))
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) VALUES
            ('a1', 'A1', '/tmp/bal-a1', 'ready', 1, 'c'), ('a2', 'A2', '/tmp/bal-a2', 'ready', 0, 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    for (k, v) in [("codex_auto_balance", "true"), ("codex_auto_balance_swap_threshold_pct", "10"), ("codex_auto_balance_min_swap_minutes", "10")] {
        settings::set_setting(&db, k, v).await.unwrap();
    }
    (db, root)
}

/// A Codex snapshot as the app-server sends it, through the real writer.
async fn codex_usage(db: &Db, id: &str, five: f64, week: f64) {
    let at = |h: i64| (Utc::now() + chrono::Duration::hours(h)).timestamp();
    let rl = serde_json::json!({
        "primary": { "usedPercent": five, "windowDurationMins": 300, "resetsAt": at(1) },
        "secondary": { "usedPercent": week, "windowDurationMins": 10080, "resetsAt": at(24) },
    });
    assert!(crate::commands::codex_sessions::persist_codex_plan_usage(db, &stats::codex_plan_usage_key(Some(id)), &rl).await);
}

async fn claude_usage(db: &Db, id: &str, five: f64, week: f64) {
    let json = snap(Some(five), Some(week)).to_string();
    settings::set_setting(db, &stats::claude_plan_usage_key(Some(id)), &json).await.unwrap();
}

async fn defaults(db: &Db, table: &str) -> Vec<String> {
    sqlx::query_scalar(&format!("SELECT id FROM {table} WHERE is_default = 1 ORDER BY id")).fetch_all(db).await.unwrap()
}

async fn eval(db: &Db, g: &EngineGuard, engine: BalanceEngine) -> Option<String> {
    evaluate_with(db, g, engine, Utc::now()).await.unwrap()
}

// ---------------------------------------------------------------------------
// Snapshot reading (stats::plan_load)
// ---------------------------------------------------------------------------

#[test]
fn plan_load_reads_the_chip_percent_and_a_spent_window() {
    assert_eq!(stats::plan_load(&snap(Some(40.4), Some(90.0))), (Some(40.0), false));
    // No 5h %: the weekly one is the load, as on the chip.
    assert_eq!(stats::plan_load(&snap(None, Some(30.0))), (Some(30.0), false));
    assert_eq!(stats::plan_load(&snap(Some(5.0), Some(100.0))), (Some(5.0), true));
    // Rounded as the badge's red state: 99.5 is spent, 99.4 is not.
    assert!(stats::plan_load(&snap(Some(99.5), Some(1.0))).1);
    assert!(!stats::plan_load(&snap(Some(99.4), Some(1.0))).1);
    // `blocked` is spent at any %.
    let mut blocked = snap(Some(20.0), Some(1.0));
    blocked["windows"]["five_hour"]["status"] = "blocked".into();
    assert!(stats::plan_load(&blocked).1);
    // A rolled-over window predates its reset: not spent, 0 %.
    let mut rolled = snap(Some(100.0), Some(1.0));
    rolled["windows"]["five_hour"]["resets_at"] = (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339().into();
    assert_eq!(stats::plan_load(&rolled), (Some(0.0), false));
    // No plan data at all.
    assert_eq!(stats::plan_load(&serde_json::json!({ "rate_limits_available": false })), (None, false));
}

// ---------------------------------------------------------------------------
// Pure decision (both engines)
// ---------------------------------------------------------------------------

#[test]
fn a_load_swap_needs_the_threshold() {
    // 60 vs 20: swap (AC-1); 30 vs 20 is exactly the threshold: swap.
    let d = decide(&[acct("c1", true, Some(60.0)), acct("c2", false, Some(20.0))], &on(None), Utc::now());
    assert_eq!(d.action, swap("c2", false));
    assert!(d.rec.should_swap);
    assert_eq!(d.rec.current_default_id.as_deref(), Some("c1"));
    assert_eq!(d.rec.recommended_id.as_deref(), Some("c2"));
    let d = decide(&[acct("c1", true, Some(30.0)), acct("c2", false, Some(20.0))], &on(None), Utc::now());
    assert_eq!(d.action, swap("c2", false));
    // 25 vs 20: below the threshold, the default stays (AC-3).
    let d = decide(&[acct("c1", true, Some(25.0)), acct("c2", false, Some(20.0))], &on(None), Utc::now());
    assert_eq!(d.action, Action::Keep);
    assert!(!d.rec.should_swap);
}

#[test]
fn toggle_off_only_suggests() {
    let mut s = on(None);
    s.enabled = false;
    let d = decide(&[acct("c1", true, Some(60.0)), acct("c2", false, Some(20.0))], &s, Utc::now());
    assert_eq!(d.action, Action::Keep);
    assert!(d.rec.should_swap, "Settings still shows the suggestion");
    assert!(!d.rec.enabled);
}

#[test]
fn a_load_swap_waits_for_the_cooldown() {
    // AC-5: last swap 3 minutes ago, cooldown 10.
    let accounts = [acct("c1", true, Some(60.0)), acct("c2", false, Some(20.0))];
    assert_eq!(decide(&accounts, &on(ago(3)), Utc::now()).action, Action::Cooldown);
    assert_eq!(decide(&accounts, &on(ago(11)), Utc::now()).action, swap("c2", false));
    // Cooldown 0 = no cooldown; an unreadable stamp does not block.
    let mut s = on(ago(1));
    s.min_swap_minutes = 0;
    assert_eq!(decide(&accounts, &s, Utc::now()).action, swap("c2", false));
    assert_eq!(decide(&accounts, &on(Some("garbage".into())), Utc::now()).action, swap("c2", false));
}

#[test]
fn an_over_tier_default_moves_inside_the_cooldown() {
    // AC-6 / FR-5: the quota swap skips the cooldown.
    let mut c1 = acct("c1", true, Some(95.0));
    c1.over_tier = true;
    let d = decide(&[c1, acct("c2", false, Some(20.0))], &on(ago(3)), Utc::now());
    assert_eq!(d.action, swap("c2", true));
    assert!(!d.rec.accounts[0].eligible);
}

#[test]
fn a_spent_weekly_window_makes_the_default_ineligible() {
    // AC-7 / FR-4: 5h at 5 % reads lightest, but its week is spent.
    let mut c1 = acct("c1", true, None);
    c1.snapshot = Some(snap(Some(5.0), Some(100.0)));
    let d = decide(&[c1, acct("c2", false, Some(30.0))], &on(ago(3)), Utc::now());
    assert_eq!(d.action, swap("c2", true));
    assert_eq!(d.rec.accounts[0].load_percent, 5.0, "the load stays the chip's %");
    assert!(!d.rec.accounts[0].eligible);
}

#[test]
fn a_not_ready_account_is_never_picked() {
    // AC-8: `needs_login` / `unknown` at 0 % vs a ready default at 60 %.
    for status in ["needs_login", "unknown", "error"] {
        let mut c2 = acct("c2", false, Some(0.0));
        c2.status = status.into();
        let d = decide(&[acct("c1", true, Some(60.0)), c2], &on(None), Utc::now());
        assert_eq!(d.action, Action::Keep, "{status}");
        assert_eq!(d.rec.recommended_id.as_deref(), Some("c1"));
    }
    // A default that needs a login moves off at once, even inside the cooldown.
    let mut c1 = acct("c1", true, Some(10.0));
    c1.status = "needs_login".into();
    assert_eq!(decide(&[c1, acct("c2", false, Some(50.0))], &on(ago(1)), Utc::now()).action, swap("c2", true));
}

#[test]
fn all_spent_keeps_the_default() {
    // AC-9: no eligible account, nothing to move to.
    let spent = |id: &str, default| {
        let mut a = acct(id, default, None);
        a.snapshot = Some(snap(Some(10.0), Some(100.0)));
        a
    };
    let d = decide(&[spent("c1", true), spent("c2", false)], &on(None), Utc::now());
    assert_eq!(d.action, Action::Keep);
    assert_eq!(d.rec.recommended_id, None);
    assert!(!d.rec.should_swap);
}

#[test]
fn no_default_adopts_the_lightest_account_after_the_cooldown() {
    // AC-10: the shared login is the default (no managed default).
    let accounts = [acct("c1", false, Some(40.0)), acct("c2", false, Some(10.0))];
    assert_eq!(decide(&accounts, &on(None), Utc::now()).action, swap("c2", false));
    // Adopting is not a quota swap: the cooldown applies (plan D7, Claude as before).
    assert_eq!(decide(&accounts, &on(ago(3)), Utc::now()).action, Action::Cooldown);
}

#[test]
fn an_account_without_a_snapshot_counts_as_zero() {
    // AC-11.
    let d = decide(&[acct("c1", true, Some(30.0)), acct("c2", false, None)], &on(None), Utc::now());
    assert_eq!(d.action, swap("c2", false));
    assert_eq!(d.rec.accounts[1].load_percent, 0.0);
}

#[test]
fn ties_go_to_the_first_row() {
    let d = decide(&[acct("x", false, Some(20.0)), acct("y", false, Some(20.0)), acct("z", true, Some(50.0))], &on(None), Utc::now());
    assert_eq!(d.action, swap("x", false));
}

#[test]
fn bookkeeping_keys_are_the_two_stamps() {
    assert!(is_bookkeeping("claude_auto_balance_last_swap_at"));
    assert!(is_bookkeeping("codex_auto_balance_last_swap_at"));
    assert!(!is_bookkeeping("codex_auto_balance"));
    assert!(!is_bookkeeping("claude_auto_balance_swap_threshold_pct"));
}

#[test]
fn the_drain_feeds_the_snapshots_engine() {
    // AC-18 (dispatch half).
    assert_eq!(plan_usage_engine(true), BalanceEngine::Codex);
    assert_eq!(plan_usage_engine(false), BalanceEngine::Claude);
}

// ---------------------------------------------------------------------------
// Settings and the per-engine guard
// ---------------------------------------------------------------------------

#[tokio::test]
async fn off_unless_turned_on_for_each_engine() {
    // AC-4 parsing (moved from claude_accounts), per engine.
    assert!(!enabled_value(None));
    assert!(enabled_value(Some("true".into())));
    assert!(!enabled_value(Some(" false ".into())));
    let (db, _) = fixture("off").await;
    assert!(load_settings(&db, BalanceEngine::Codex).await.enabled);
    assert!(!load_settings(&db, BalanceEngine::Claude).await.enabled, "the Claude toggle is its own");
    settings::set_setting(&db, "codex_auto_balance_swap_threshold_pct", "250").await.unwrap();
    settings::set_setting(&db, "codex_auto_balance_min_swap_minutes", "-5").await.unwrap();
    let s = load_settings(&db, BalanceEngine::Codex).await;
    assert_eq!((s.threshold_pct, s.min_swap_minutes), (100.0, 0));
}

#[tokio::test]
async fn codex_balance_settings_default_off() {
    // AC-27.
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let s = settings::read_settings(&db).await.unwrap();
    assert_eq!(s.codex_auto_balance, "false");
    assert_eq!(s.codex_auto_balance_min_swap_minutes, "10");
    assert_eq!(s.codex_auto_balance_swap_threshold_pct, "10");
    assert!(settings::PORTABLE_SETTING_KEYS.contains(&"codex_auto_balance"));
    assert!(!settings::PORTABLE_SETTING_KEYS.contains(&"codex_auto_balance_last_swap_at"));
}

#[tokio::test]
async fn a_pending_claude_request_does_not_swallow_codex() {
    // AC-15.
    let g = BalanceGuard::default();
    assert!(g.of(BalanceEngine::Claude).try_schedule().await);
    assert!(g.of(BalanceEngine::Codex).try_schedule().await, "Codex has its own flag");
    assert!(!g.of(BalanceEngine::Claude).try_schedule().await, "a second Claude request coalesces");
    g.of(BalanceEngine::Claude).clear_schedule().await;
    assert!(g.of(BalanceEngine::Claude).try_schedule().await);
}

// ---------------------------------------------------------------------------
// Evaluation on a database
// ---------------------------------------------------------------------------

#[tokio::test]
async fn codex_moves_the_default_to_the_lighter_account() {
    // AC-1, AC-2.
    let (db, root) = fixture("move").await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    let g = EngineGuard::default();
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await.as_deref(), Some("c2"));
    assert_eq!(defaults(&db, "codex_accounts").await, ["c2"]);
    let stamp = setting_value(&db, "codex_auto_balance_last_swap_at").await.unwrap();
    let age = Utc::now().signed_duration_since(DateTime::parse_from_rfc3339(&stamp).unwrap());
    assert!(age >= chrono::Duration::zero() && age <= chrono::Duration::seconds(5), "{stamp}");
    // The read command agrees there is nothing left to do.
    let rec = compute_recommendation(&db, BalanceEngine::Codex).await.unwrap();
    assert_eq!((rec.current_default_id.as_deref(), rec.should_swap), (Some("c2"), false));
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn db_rules_keep_the_default_when_they_should() {
    // AC-3 (gap 5), AC-4 (toggle unset), AC-5 (cooldown), AC-8 (c2 not ready).
    let g = EngineGuard::default();
    let (db, root) = fixture("keep").await;
    codex_usage(&db, "c1", 25.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await, None);
    codex_usage(&db, "c1", 60.0, 10.0).await;
    sqlx::query("DELETE FROM settings WHERE key = 'codex_auto_balance'").execute(&db).await.unwrap();
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await, None);
    settings::set_setting(&db, "codex_auto_balance", "true").await.unwrap();
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", &ago(3).unwrap()).await.unwrap();
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await, None);
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", "").await.unwrap();
    sqlx::query("UPDATE codex_accounts SET status = 'needs_login' WHERE id = 'c2'").execute(&db).await.unwrap();
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await, None);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c1"]);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn codex_quota_and_spent_defaults_move_inside_the_cooldown() {
    // AC-6: over the 90 % tier; AC-7: weekly spent with no tier.
    let g = EngineGuard::default();
    let (db, root) = fixture("quota").await;
    settings::set_setting(&db, "budget_5h_percent", "90").await.unwrap();
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", &ago(3).unwrap()).await.unwrap();
    codex_usage(&db, "c1", 95.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await.as_deref(), Some("c2"));

    let (db, root2) = fixture("spent").await;
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", &ago(3).unwrap()).await.unwrap();
    codex_usage(&db, "c1", 5.0, 100.0).await;
    codex_usage(&db, "c2", 30.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await.as_deref(), Some("c2"));
    // AC-9: both weeks spent → no move.
    codex_usage(&db, "c1", 5.0, 100.0).await;
    codex_usage(&db, "c2", 30.0, 100.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await, None);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c2"]);
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

#[tokio::test]
async fn codex_adopts_a_managed_default_and_counts_no_snapshot_as_zero() {
    // AC-10: no default (an older install's ~/.codex login); AC-11: c2 never ran.
    let g = EngineGuard::default();
    let (db, root) = fixture("adopt").await;
    sqlx::query("UPDATE codex_accounts SET is_default = 0").execute(&db).await.unwrap();
    codex_usage(&db, "c1", 40.0, 10.0).await;
    codex_usage(&db, "c2", 10.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await.as_deref(), Some("c2"));
    assert_eq!(defaults(&db, "codex_accounts").await, ["c2"]);

    let (db, root2) = fixture("nosnap").await;
    codex_usage(&db, "c1", 30.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await.as_deref(), Some("c2"));
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

#[tokio::test]
async fn two_concurrent_evaluations_swap_once() {
    // AC-12.
    let (db, root) = fixture("race").await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    sqlx::query(
        "CREATE TABLE stamps (n INTEGER); CREATE TRIGGER count_stamps AFTER INSERT ON settings
         WHEN NEW.key = 'codex_auto_balance_last_swap_at' BEGIN INSERT INTO stamps VALUES (1); END",
    )
    .execute(&db)
    .await
    .unwrap();
    let g = EngineGuard::default();
    let (a, b) = tokio::join!(eval(&db, &g, BalanceEngine::Codex), eval(&db, &g, BalanceEngine::Codex));
    assert_eq!([a, b].iter().filter(|r| r.is_some()).count(), 1);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c2"]);
    let stamps: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stamps").fetch_one(&db).await.unwrap();
    assert_eq!(stamps, 1);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn each_engine_moves_only_its_own_default() {
    // AC-13: a Claude swap with the Codex toggle off.
    let g = BalanceGuard::default();
    let (db, root) = fixture("isolate").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    settings::set_setting(&db, "codex_auto_balance", "false").await.unwrap();
    claude_usage(&db, "a1", 60.0, 10.0).await;
    claude_usage(&db, "a2", 20.0, 10.0).await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert_eq!(eval(&db, g.of(BalanceEngine::Claude), BalanceEngine::Claude).await.as_deref(), Some("a2"));
    assert_eq!(eval(&db, g.of(BalanceEngine::Codex), BalanceEngine::Codex).await, None);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c1"]);
    assert!(setting_value(&db, "codex_auto_balance_last_swap_at").await.is_none());

    // AC-14: a Codex swap with the Claude toggle off.
    let (db, root2) = fixture("isolate2").await;
    claude_usage(&db, "a1", 60.0, 10.0).await;
    claude_usage(&db, "a2", 20.0, 10.0).await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert_eq!(eval(&db, g.of(BalanceEngine::Codex), BalanceEngine::Codex).await.as_deref(), Some("c2"));
    assert_eq!(eval(&db, g.of(BalanceEngine::Claude), BalanceEngine::Claude).await, None);
    assert_eq!(defaults(&db, "claude_accounts").await, ["a1"]);
    assert!(setting_value(&db, "claude_auto_balance_last_swap_at").await.is_none());
    let _ = (std::fs::remove_dir_all(root), std::fs::remove_dir_all(root2));
}

#[tokio::test]
async fn claude_keeps_its_rules() {
    // AC-16: the §1.1 rules on Claude's own table and keys.
    let g = EngineGuard::default();
    let (db, root) = fixture("claude").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    claude_usage(&db, "a1", 25.0, 10.0).await;
    claude_usage(&db, "a2", 20.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Claude).await, None, "below the threshold");
    claude_usage(&db, "a1", 60.0, 10.0).await;
    settings::set_setting(&db, "claude_auto_balance_last_swap_at", &ago(3).unwrap()).await.unwrap();
    assert_eq!(eval(&db, &g, BalanceEngine::Claude).await, None, "a load swap waits for the cooldown");
    settings::set_setting(&db, "claude_auto_balance_last_swap_at", &ago(11).unwrap()).await.unwrap();
    assert_eq!(eval(&db, &g, BalanceEngine::Claude).await.as_deref(), Some("a2"));
    assert_eq!(defaults(&db, "claude_accounts").await, ["a2"]);
    assert!(setting_value(&db, "claude_auto_balance_last_swap_at").await.is_some());
    assert!(setting_value(&db, "codex_auto_balance_last_swap_at").await.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn claude_spent_weekly_default_moves() {
    // AC-17: weekly 100 % with no block tier, the other ready account at 30 %.
    let g = EngineGuard::default();
    let (db, root) = fixture("claude_spent").await;
    settings::set_setting(&db, "claude_auto_balance", "true").await.unwrap();
    settings::set_setting(&db, "claude_auto_balance_last_swap_at", &ago(1).unwrap()).await.unwrap();
    claude_usage(&db, "a1", 5.0, 100.0).await;
    claude_usage(&db, "a2", 30.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Claude).await.as_deref(), Some("a2"));
    let _ = std::fs::remove_dir_all(root);
}

// ---------------------------------------------------------------------------
// Start and resume (FR-7, FR-8)
// ---------------------------------------------------------------------------

async fn resolve(db: &Db, run: Option<&str>) -> Option<String> {
    codex_accounts::resolve_runtime_account_with(db, Some("p1"), run, None).await.unwrap().map(|a| a.id)
}

#[tokio::test]
async fn an_unpinned_start_lands_on_the_fresh_default() {
    // AC-21.
    let g = EngineGuard::default();
    let (db, root) = fixture("start").await;
    settings::set_setting(&db, "budget_5h_percent", "90").await.unwrap();
    settings::set_setting(&db, "codex_auto_balance_last_swap_at", &ago(1).unwrap()).await.unwrap();
    codex_usage(&db, "c1", 95.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert!(stats::enforce_budget(&db, "codex", Some("c1"), false).await.unwrap_err().starts_with("BUDGET_EXCEEDED"));
    assert!(refresh_before_codex_start(&db, &g, "p1", None, Utc::now()).await);
    assert_eq!(resolve(&db, None).await.as_deref(), Some("c2"));
    assert!(stats::enforce_budget(&db, "codex", Some("c2"), false).await.is_ok());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_project_linked_start_skips_the_balancer() {
    // AC-22.
    let g = EngineGuard::default();
    let (db, root) = fixture("project").await;
    settings::set_setting(&db, "budget_5h_percent", "90").await.unwrap();
    codex_usage(&db, "c1", 95.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    sqlx::query("UPDATE projects SET codex_account_id = 'c1' WHERE id = 'p1'").execute(&db).await.unwrap();
    assert!(!refresh_before_codex_start(&db, &g, "p1", None, Utc::now()).await);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c1"]);
    assert_eq!(resolve(&db, None).await.as_deref(), Some("c1"));
    // A blank link is no link.
    sqlx::query("UPDATE projects SET codex_account_id = NULL WHERE id = 'p1'").execute(&db).await.unwrap();
    assert!(refresh_before_codex_start(&db, &g, "p1", None, Utc::now()).await);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_run_with_its_own_account_skips_the_balancer() {
    // AC-23: a user pick, a fork copy or a conductor worker.
    let g = EngineGuard::default();
    let (db, root) = fixture("pinned").await;
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert!(!refresh_before_codex_start(&db, &g, "p1", Some("c1"), Utc::now()).await);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c1"]);
    assert_eq!(resolve(&db, Some("c1")).await.as_deref(), Some("c1"));
    // A blank id is no pick.
    assert!(refresh_before_codex_start(&db, &g, "p1", Some("  "), Utc::now()).await);
    assert_eq!(defaults(&db, "codex_accounts").await, ["c2"]);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_stopped_run_resumes_on_its_own_account() {
    // AC-24.
    let g = EngineGuard::default();
    let (db, root) = fixture("resume").await;
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, codex_account_id, session_id, created_at)
         VALUES ('r1', 'p1', 'session', 'done', 'codex', 'c1', 'thread-1', 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    codex_usage(&db, "c1", 60.0, 10.0).await;
    codex_usage(&db, "c2", 20.0, 10.0).await;
    assert_eq!(eval(&db, &g, BalanceEngine::Codex).await.as_deref(), Some("c2"));
    let row: (Option<String>, String) =
        sqlx::query_as("SELECT codex_account_id, status FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap();
    assert_eq!(row, (Some("c1".into()), "done".into()));
    let resumed = crate::commands::runs::run_codex_account(&db, Some("p1"), row.0.as_deref()).await.unwrap();
    assert_eq!(resumed.map(|a| a.id).as_deref(), Some("c1"));
    assert!(!root.join("c2").join("sessions").exists(), "no rollout mirrored into c2");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_balancer_never_touches_a_run() {
    // FR-8: only `<engine>_accounts.is_default` and the stamp are written.
    let src = include_str!("account_balance.rs");
    let code = &src[..src.find("#[cfg(test)]").unwrap()];
    for banned in ["UPDATE runs", "account_switch", "mirror_", "codex_account_id ="] {
        assert!(!code.contains(banned), "{banned}");
    }
}

// ---------------------------------------------------------------------------
// Triggers (source checks: no Tauri mock runtime in the repo)
// ---------------------------------------------------------------------------

#[test]
fn the_run_drain_requests_the_snapshots_engine() {
    // AC-18 (wiring half).
    let src = concat!(include_str!("../runs/sidecar.rs"), include_str!("../runs/sidecar/drain_tick.rs"), include_str!("../runs/sidecar/drain_line.rs"), include_str!("../runs/sidecar/drain_result.rs"), include_str!("../runs/sidecar/drain_tail.rs")).replace("\r\n", "\n");
    let start = src.find("(Some(v), \"_puppeteer_usage\")").unwrap();
    let arm = &src[start..start + src[start..].find("quota_stop::on_plan_snapshot").unwrap()];
    assert!(arm.contains("account_balance::request_eval(&app, crate::commands::account_balance::plan_usage_engine(is_codex));"));
    assert!(!arm.contains("if !is_codex"));
}

#[test]
fn the_probe_and_the_watcher_request_a_codex_evaluation() {
    // AC-19, AC-20: after the snapshot is persisted.
    for (file, src, name) in [
        ("stats.rs", include_str!("stats.rs"), "refresh_codex_plan_usage"),
        ("session_watcher.rs", include_str!("../runs/session_watcher.rs"), "handle_change"),
    ] {
        let src = src.replace("\r\n", "\n");
        let body = fn_body(&src, name);
        let persist = body.find("persist_codex_plan_usage(").unwrap_or_else(|| panic!("{file}: no persist"));
        let after = &body[persist..];
        assert!(
            after.contains("account_balance::request_eval(") && after.contains("account_balance::BalanceEngine::Codex)"),
            "{file}: {name} must request a Codex evaluation"
        );
    }
}

#[test]
fn every_codex_start_goes_through_the_hook() {
    // FR-7: `start_run_inner` resolves a Codex account only through the hook.
    let src = concat!(include_str!("runs/start.rs"), include_str!("runs/cancel.rs"), include_str!("runs/send.rs"), include_str!("runs/account.rs"), include_str!("runs/resume.rs"), include_str!("runs.rs")).replace("\r\n", "\n");
    let body = fn_body(&src, "start_run_inner");
    assert!(body.contains("account_balance::codex_start_account("));
    assert!(!body.contains("codex_accounts::resolve_runtime_account("));
}
