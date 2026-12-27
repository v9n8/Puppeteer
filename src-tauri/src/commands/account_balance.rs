//! Auto-balance of the default account, shared by Claude and Codex (AU-25).
//!
//! Keeps an engine's `is_default` pointed at the ready managed account with the
//! most quota to spare for the time left before its windows reset (`score`), so
//! plan usage spreads across logins instead of hammering one, and moves it off
//! a default that ran out of quota. It re-checks every minute ([`start_tick`])
//! and refreshes a stale target's usage before moving onto it. It only automates the "Set as
//! default" a user would otherwise click: it writes `<engine>_accounts.is_default`
//! and its own `*_last_swap_at` key, nothing else. Pinned and project runs keep
//! their account, running and resumed runs keep the one they started with, and
//! no session is moved or resumed.

use super::accounts_sync::{emit_changed, AccountKind};
use crate::commands::{claude_accounts, codex_accounts, plan_usage_refresh, settings, stats};
use crate::db::Db;
use crate::runs::transcript::redact;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::Row;
use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

/// Quiet window (ms) that coalesces a burst of plan-usage updates (e.g. many
/// runs finishing together) into a single evaluation per engine.
const DEBOUNCE_MS: u64 = 2500;
const STATUS_READY: &str = "ready";
/// Float slack when comparing scores (a score gap of exactly the threshold swaps).
const SCORE_EPS: f64 = 1e-6;
/// How often the balancer re-checks without waiting for a usage update: a
/// window reset or a cooldown ending has no event of its own.
pub const TICK: Duration = Duration::from_secs(60);
/// Bound on the pre-swap usage refresh; above the probes' own 15 s timeout.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(20);

mod score;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BalanceEngine {
    Claude,
    Codex,
}

struct EngineKeys {
    enabled: &'static str,
    min_swap_minutes: &'static str,
    threshold_pct: &'static str,
    last_swap_at: &'static str,
}

const CLAUDE_KEYS: EngineKeys = EngineKeys {
    enabled: "claude_auto_balance",
    min_swap_minutes: "claude_auto_balance_min_swap_minutes",
    threshold_pct: "claude_auto_balance_swap_threshold_pct",
    last_swap_at: "claude_auto_balance_last_swap_at",
};

const CODEX_KEYS: EngineKeys = EngineKeys {
    enabled: "codex_auto_balance",
    min_swap_minutes: "codex_auto_balance_min_swap_minutes",
    threshold_pct: "codex_auto_balance_swap_threshold_pct",
    last_swap_at: "codex_auto_balance_last_swap_at",
};

impl BalanceEngine {
    fn keys(self) -> &'static EngineKeys {
        match self {
            Self::Claude => &CLAUDE_KEYS,
            Self::Codex => &CODEX_KEYS,
        }
    }

    fn accounts_sql(self) -> &'static str {
        match self {
            Self::Claude => "SELECT id, label, status, is_default FROM claude_accounts",
            Self::Codex => "SELECT id, label, status, is_default FROM codex_accounts",
        }
    }

    /// The engine name `stats::budget_status_for` expects.
    fn budget_engine(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    fn usage_key(self, id: &str) -> String {
        match self {
            Self::Claude => stats::claude_plan_usage_key(Some(id)),
            Self::Codex => stats::codex_plan_usage_key(Some(id)),
        }
    }

    /// One transaction per engine, so there is never a second default row.
    async fn set_default(self, db: &Db, id: &str) -> Result<(), String> {
        match self {
            Self::Claude => claude_accounts::set_default_claude_account_inner(db, id).await,
            Self::Codex => codex_accounts::set_default_account(db, id).await,
        }
    }
}

/// One account's load reading, as surfaced to the Settings UI.
#[derive(Debug, Serialize, Clone)]
pub struct AccountLoad {
    pub id: String,
    pub label: String,
    /// The plan-usage % the usage chip shows for this account (5h window
    /// first; 0 when no snapshot yet). Display only: the pick uses `score`.
    pub load_percent: f64,
    pub source: String,
    pub eligible: bool,
    /// Quota to spare for the time left, over the tightest window (higher wins).
    pub score: f64,
}

/// The balancer's verdict: which account should be default and whether the gap
/// is wide enough to act on. Read-only; consumed by the UI and by the automatic
/// swap path alike.
#[derive(Debug, Serialize, Clone)]
pub struct BalanceRecommendation {
    pub enabled: bool,
    pub metric: String,
    pub current_default_id: Option<String>,
    pub recommended_id: Option<String>,
    pub should_swap: bool,
    pub threshold_pct: f64,
    pub min_swap_minutes: i64,
    pub last_swap_at: Option<String>,
    pub accounts: Vec<AccountLoad>,
}

pub(crate) struct BalanceSettings {
    enabled: bool,
    threshold_pct: f64,
    min_swap_minutes: i64,
    last_swap_at: Option<String>,
    /// The guardrail's block thresholds, the ceiling each window is scored against.
    limits: score::Limits,
}

pub(crate) struct AccountInput {
    id: String,
    label: String,
    status: String,
    is_default: bool,
    /// Over a configured block tier (`stats::budget_status_for(..).is_over`).
    over_tier: bool,
    /// That login's latest plan-usage snapshot.
    snapshot: Option<serde_json::Value>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Keep,
    /// A load swap is due but the last swap is too recent.
    Cooldown,
    /// `quota`: the default is ineligible, so the cooldown does not apply.
    Swap { to: String, quota: bool },
}

pub(crate) struct Decision {
    rec: BalanceRecommendation,
    action: Action,
}

fn in_cooldown(s: &BalanceSettings, now: DateTime<Utc>) -> bool {
    s.min_swap_minutes > 0
        && s
            .last_swap_at
            .as_deref()
            .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
            .is_some_and(|last| now.signed_duration_since(last.with_timezone(&Utc)) < chrono::Duration::minutes(s.min_swap_minutes))
}

/// Whether `a` should be picked over `b`: higher score, then more room, then
/// the current default. A full tie keeps `b` (the earlier row).
fn outranks(a: (&score::AccountScore, bool), b: (&score::AccountScore, bool)) -> bool {
    let ((sa, a_default), (sb, b_default)) = (a, b);
    if (sa.score - sb.score).abs() > SCORE_EPS {
        return sa.score > sb.score;
    }
    if (sa.room - sb.room).abs() > SCORE_EPS {
        return sa.room > sb.room;
    }
    a_default && !b_default
}

/// The verdict and what to do about it, at `now` (window rollover, time left
/// and the cooldown all read it).
pub(crate) fn decide(accounts: &[AccountInput], s: &BalanceSettings, now: DateTime<Utc>) -> Decision {
    let scores: Vec<score::AccountScore> =
        accounts.iter().map(|a| score::account_score(a.snapshot.as_ref(), s.limits, now)).collect();
    let loads: Vec<AccountLoad> = accounts
        .iter()
        .zip(&scores)
        .map(|(a, sc)| AccountLoad {
            id: a.id.clone(),
            label: a.label.clone(),
            load_percent: sc.load_percent,
            source: "plan".to_string(),
            // An exhausted window makes it ineligible even with no block tier set:
            // Codex windows never say `blocked`.
            eligible: a.status == STATUS_READY && !a.over_tier && !sc.exhausted,
            // No snapshot yet (never run) scores as untouched: it gets picked,
            // runs once, and from then on reports its real usage.
            score: sc.score,
        })
        .collect();

    let default = accounts.iter().position(|a| a.is_default).map(|i| &loads[i]);
    let mut best: Option<usize> = None;
    for i in (0..loads.len()).filter(|&i| loads[i].eligible) {
        if best.is_none_or(|b| outranks((&scores[i], accounts[i].is_default), (&scores[b], accounts[b].is_default))) {
            best = Some(i);
        }
    }
    let recommended = best.map(|i| &loads[i]);
    let should_swap = match (recommended, default) {
        (Some(rec), Some(def)) if rec.id == def.id => false,
        // A healthy default only moves when the best account is ahead by the
        // threshold, read as a score gap × 100.
        (Some(rec), Some(def)) if def.eligible => {
            let gap = rec.score - def.score;
            gap > SCORE_EPS && gap * 100.0 + SCORE_EPS >= s.threshold_pct
        }
        // An unhealthy default (needs login, over its tier, spent) moves now; no default adopts one.
        (Some(_), _) => true,
        (None, _) => false,
    };
    let quota = should_swap && default.is_some_and(|d| !d.eligible);
    let action = match recommended {
        Some(rec) if should_swap && s.enabled => {
            if !quota && in_cooldown(s, now) {
                Action::Cooldown
            } else {
                Action::Swap { to: rec.id.clone(), quota }
            }
        }
        _ => Action::Keep,
    };
    let rec = BalanceRecommendation {
        enabled: s.enabled,
        metric: "plan".to_string(),
        current_default_id: default.map(|d| d.id.clone()),
        recommended_id: recommended.map(|r| r.id.clone()),
        should_swap,
        threshold_pct: s.threshold_pct,
        min_swap_minutes: s.min_swap_minutes,
        last_swap_at: s.last_swap_at.clone(),
        accounts: loads,
    };
    Decision { rec, action }
}

async fn setting_value(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
}

/// Off when unset, matching the setting default; a saved value other than
/// "false" keeps it on, so machines that stored "true" before the default
/// changed are left as they were.
fn enabled_value(value: Option<String>) -> bool {
    value.map(|v| v.trim() != "false").unwrap_or(false)
}

fn setting_f64(value: Option<String>, default: f64, min: f64, max: f64) -> f64 {
    value
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}

fn setting_i64(value: Option<String>, default: i64, min: i64, max: i64) -> i64 {
    value
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}

async fn load_settings(db: &Db, engine: BalanceEngine) -> BalanceSettings {
    let k = engine.keys();
    BalanceSettings {
        enabled: enabled_value(setting_value(db, k.enabled).await),
        threshold_pct: setting_f64(setting_value(db, k.threshold_pct).await, 10.0, 0.0, 100.0),
        min_swap_minutes: setting_i64(setting_value(db, k.min_swap_minutes).await, 10, 0, 1440),
        last_swap_at: setting_value(db, k.last_swap_at).await.filter(|v| !v.trim().is_empty()),
        limits: score::Limits {
            five_hour: score::limit_from(setting_value(db, "budget_5h_percent").await.as_deref()),
            week: score::limit_from(setting_value(db, "budget_week_percent").await.as_deref()),
        },
    }
}

async fn load_accounts(db: &Db, engine: BalanceEngine) -> Result<Vec<AccountInput>, String> {
    let rows = sqlx::query(engine.accounts_sql()).fetch_all(db).await.map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: String = row.get("id");
        let over_tier = stats::budget_status_for(db, engine.budget_engine(), Some(&id))
            .await
            .map(|b| b.is_over)
            .unwrap_or(false);
        let snapshot = setting_value(db, &engine.usage_key(&id))
            .await
            .and_then(|j| serde_json::from_str(&j).ok());
        out.push(AccountInput {
            label: row.get("label"),
            status: row.get("status"),
            is_default: row.get::<i64, _>("is_default") != 0,
            id,
            over_tier,
            snapshot,
        });
    }
    Ok(out)
}

/// The current verdict, changing nothing. Works whether the toggle is on or
/// off, so Settings can show the spread and the suggestion.
pub async fn compute_recommendation(db: &Db, engine: BalanceEngine) -> Result<BalanceRecommendation, String> {
    let accounts = load_accounts(db, engine).await?;
    Ok(decide(&accounts, &load_settings(db, engine).await, Utc::now()).rec)
}

/// One engine's debounce flag and single-flight locks. Per engine, so a burst
/// of one engine's updates never swallows the other's request.
#[derive(Default)]
pub(crate) struct EngineGuard {
    scheduled: Mutex<bool>,
    apply: Mutex<()>,
    /// Held while the pre-swap usage refresh decides and runs, so a second
    /// evaluation waits for it and then reads the fresh numbers instead of
    /// starting another probe of the same account.
    refreshing: Mutex<()>,
}

impl EngineGuard {
    /// False when an evaluation is already pending (the call coalesces into it).
    pub(crate) async fn try_schedule(&self) -> bool {
        let mut scheduled = self.scheduled.lock().await;
        !std::mem::replace(&mut *scheduled, true)
    }

    pub(crate) async fn clear_schedule(&self) {
        *self.scheduled.lock().await = false;
    }
}

#[derive(Default)]
pub(crate) struct BalanceGuard {
    claude: EngineGuard,
    codex: EngineGuard,
}

impl BalanceGuard {
    pub(crate) fn of(&self, engine: BalanceEngine) -> &EngineGuard {
        match engine {
            BalanceEngine::Claude => &self.claude,
            BalanceEngine::Codex => &self.codex,
        }
    }
}

/// Process-wide, so the start hook reaches it without Tauri state.
fn guard() -> &'static BalanceGuard {
    static GUARD: OnceLock<BalanceGuard> = OnceLock::new();
    GUARD.get_or_init(BalanceGuard::default)
}

/// Decide and, when due, swap the default once. Returns the new default.
/// Serialized by the engine's `apply` lock, so two evaluations never both swap.
pub(crate) async fn evaluate_with(
    db: &Db,
    g: &EngineGuard,
    engine: BalanceEngine,
    now: DateTime<Utc>,
) -> Result<Option<String>, String> {
    // Toggle off: one SELECT and out (this runs before every unpinned Codex start).
    if !enabled_value(setting_value(db, engine.keys().enabled).await) {
        return Ok(None);
    }
    let _apply = g.apply.lock().await;
    let accounts = load_accounts(db, engine).await?;
    let Action::Swap { to, .. } = decide(&accounts, &load_settings(db, engine).await, now).action else {
        return Ok(None);
    };
    engine.set_default(db, &to).await?;
    settings::set_setting(db, engine.keys().last_swap_at, &now.to_rfc3339()).await?;
    Ok(Some(to))
}

/// The swap target when its numbers are too old to act on (a due swap only).
fn stale_target(accounts: &[AccountInput], action: &Action, limits: score::Limits, now: DateTime<Utc>) -> Option<String> {
    let Action::Swap { to, .. } = action else {
        return None;
    };
    let target = accounts.iter().find(|a| &a.id == to)?;
    score::is_stale(score::account_score(target.snapshot.as_ref(), limits, now).captured_at, now).then(|| to.clone())
}

/// [`evaluate_with`], after refreshing the usage of a swap target whose
/// numbers are stale, so the default never moves on a 30-minute-old reading.
/// The refresh runs outside the `apply` lock, one at a time per engine, and is
/// bounded by `timeout`; a failed or late one is logged and the decision uses
/// the stored numbers. `now` moves on by the time spent waiting for and
/// running the refresh, so the decision and the swap stamp are as of after it.
pub(crate) async fn evaluate_refreshing<F, Fut>(
    db: &Db,
    g: &EngineGuard,
    engine: BalanceEngine,
    now: DateTime<Utc>,
    refresh: F,
    timeout: Duration,
) -> Result<Option<String>, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    if !enabled_value(setting_value(db, engine.keys().enabled).await) {
        return Ok(None);
    }
    // Waiting for another evaluation's refresh and running our own both take
    // time: `now` moves on by it, so the decision and the stamp are current.
    let started = std::time::Instant::now();
    let after = |started: std::time::Instant| now + chrono::Duration::from_std(started.elapsed()).unwrap_or(chrono::Duration::zero());
    {
        let _refreshing = g.refreshing.lock().await;
        let accounts = load_accounts(db, engine).await?;
        let s = load_settings(db, engine).await;
        let at = after(started);
        if let Some(id) = stale_target(&accounts, &decide(&accounts, &s, at).action, s.limits, at) {
            match tokio::time::timeout(timeout, refresh(id.clone())).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(event = "auto_balance_refresh_failed", engine = ?engine, account_id = %id, error = %redact(&e)),
                Err(_) => tracing::warn!(event = "auto_balance_refresh_timed_out", engine = ?engine, account_id = %id),
            }
        }
    }
    evaluate_with(db, g, engine, after(started)).await
}

/// Each engine's own usage probe for one account. Claude skips an account
/// whose `claude auth login` is in flight: the probe would race the login.
async fn refresh_target(app: &AppHandle, db: &Db, engine: BalanceEngine, id: String) -> Result<(), String> {
    match engine {
        BalanceEngine::Claude => {
            if claude_accounts::login_in_progress(&id) {
                return Err("a login is in progress".to_string());
            }
            plan_usage_refresh::refresh_claude_usage(app, db, Some(&id)).await.map(drop)
        }
        BalanceEngine::Codex => plan_usage_refresh::refresh_codex_usage(app, db, Some(&id)).await.map(drop),
    }
}

/// [`evaluate_refreshing`] on the app's guard; a swap tells every window to
/// re-read that engine's list (new star, badge).
pub async fn evaluate_and_maybe_swap(app: &AppHandle, db: &Db, engine: BalanceEngine) -> Result<(), String> {
    let refresh = |id| refresh_target(app, db, engine, id);
    if evaluate_refreshing(db, guard().of(engine), engine, Utc::now(), refresh, REFRESH_TIMEOUT).await?.is_some() {
        if engine == BalanceEngine::Codex {
            emit_changed(app, AccountKind::Codex);
            // A new default is a new live Codex list (`set_default_codex_account` does the same).
            crate::runs::routing::update::model_off::reconcile_soon(app);
        } else {
            emit_changed(app, AccountKind::Claude);
        }
    }
    Ok(())
}

/// Debounced entry point: call on every plan-usage write of `engine`. The
/// first call in a burst schedules one evaluation after a short quiet window;
/// calls arriving during the window coalesce into it. Cheap and safe from hot
/// stream paths.
pub fn request_eval(app: &AppHandle, engine: BalanceEngine) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let g = guard().of(engine);
        if !g.try_schedule().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(DEBOUNCE_MS)).await;
        g.clear_schedule().await;
        let db = app.state::<Db>().inner().clone();
        if let Err(e) = evaluate_and_maybe_swap(&app, &db, engine).await {
            tracing::warn!(event = "auto_balance_eval_failed", engine = ?engine, error = %redact(&e));
        }
    });
}

/// Re-evaluate both engines every [`TICK`] (app setup), through the same
/// debounce as a usage update. The first tick is one period after start; a
/// sleep's missed ticks are not replayed in a burst.
pub fn start_tick(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + TICK, TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            request_eval(&app, BalanceEngine::Claude);
            request_eval(&app, BalanceEngine::Codex);
        }
    });
}

/// Which balancer a run drain's `_puppeteer_usage` snapshot feeds.
pub fn plan_usage_engine(is_codex: bool) -> BalanceEngine {
    if is_codex {
        BalanceEngine::Codex
    } else {
        BalanceEngine::Claude
    }
}

/// A new Codex run follows the default only with no account of its own (a
/// user pick, a fork copy, a conductor's, a rerun's snapshot) and no project
/// link. A link to a deleted account counts as no link: the start follows
/// (and may first move) the default, as the resolver does.
async fn is_unpinned_codex_start(db: &Db, project_id: &str, run_account_id: Option<&str>) -> bool {
    run_account_id.map(str::trim).filter(|v| !v.is_empty()).is_none()
        && codex_accounts::project_account_id(db, project_id).await.is_none()
}

/// Before an unpinned Codex start: one synchronous evaluation, so the run
/// starts on a freshly chosen default. True when it moved the default. Never
/// fails the start: an evaluation error is logged. Decides on the stored
/// numbers ([`evaluate_with`], no usage refresh), so a probe never delays a start.
pub(crate) async fn refresh_before_codex_start(
    db: &Db,
    g: &EngineGuard,
    project_id: &str,
    run_account_id: Option<&str>,
    now: DateTime<Utc>,
) -> bool {
    if !is_unpinned_codex_start(db, project_id, run_account_id).await {
        return false;
    }
    match evaluate_with(db, g, BalanceEngine::Codex, now).await {
        Ok(swapped) => swapped.is_some(),
        Err(e) => {
            tracing::warn!(event = "codex_auto_balance_before_start_failed", error = %redact(&e));
            false
        }
    }
}

/// A new Codex run's account: run → project → default → global `~/.codex`, with
/// the default refreshed first for an unpinned start.
pub(crate) async fn codex_start_account(
    app: &AppHandle,
    db: &Db,
    project_id: &str,
    run_account_id: Option<&str>,
) -> Result<Option<codex_accounts::CodexRuntimeAccount>, String> {
    if refresh_before_codex_start(db, guard().of(BalanceEngine::Codex), project_id, run_account_id, Utc::now()).await {
        emit_changed(app, AccountKind::Codex);
        crate::runs::routing::update::model_off::reconcile_soon(app);
    }
    codex_accounts::resolve_runtime_account(db, Some(project_id), run_account_id).await
}

#[cfg(test)]
#[path = "account_balance_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "account_balance/refresh_tests.rs"]
mod refresh_tests;
