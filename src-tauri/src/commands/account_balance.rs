//! Auto-balance of the default account, shared by Claude and Codex (AU-25).
//!
//! Keeps an engine's `is_default` pointed at the least-used ready managed
//! account, so plan usage spreads across logins instead of hammering one, and
//! moves it off a default that ran out of quota. It only automates the "Set as
//! default" a user would otherwise click: it writes `<engine>_accounts.is_default`
//! and its own `*_last_swap_at` key, nothing else. Pinned and project runs keep
//! their account, running and resumed runs keep the one they started with, and
//! no session is moved or resumed.

use super::accounts_sync::{emit_changed, AccountKind};
use crate::commands::{claude_accounts, codex_accounts, settings, stats};
use crate::db::Db;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::Row;
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

/// Quiet window (ms) that coalesces a burst of plan-usage updates (e.g. many
/// runs finishing together) into a single evaluation per engine.
const DEBOUNCE_MS: u64 = 2500;
const STATUS_READY: &str = "ready";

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

    /// One transaction per engine, so there is never a second default row. The
    /// balancer always names a managed account: it never hands the Codex
    /// default back to the shared `~/.codex` login.
    async fn set_default(self, db: &Db, id: &str) -> Result<(), String> {
        match self {
            Self::Claude => claude_accounts::set_default_claude_account_inner(db, id).await,
            Self::Codex => codex_accounts::set_default_account(db, Some(id)).await,
        }
    }
}

/// The balancers' own record of their last swap. A Controller writing it
/// could block or force swaps, so the bridge may not (`remote::guard`).
pub fn is_bookkeeping(key: &str) -> bool {
    key == CLAUDE_KEYS.last_swap_at || key == CODEX_KEYS.last_swap_at
}

/// One account's load reading, as surfaced to the Settings UI.
#[derive(Debug, Serialize, Clone)]
pub struct AccountLoad {
    pub id: String,
    pub label: String,
    /// Comparable load in [0, 100]: the same plan-usage % the usage chip shows
    /// for this account (5h window first; 0 when no snapshot yet).
    pub load_percent: f64,
    pub source: String,
    pub eligible: bool,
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

/// The verdict and what to do about it. Window rollover reads the wall clock
/// inside `stats` (as the usage ring does); `now` drives the cooldown.
pub(crate) fn decide(accounts: &[AccountInput], s: &BalanceSettings, now: DateTime<Utc>) -> Decision {
    let loads: Vec<AccountLoad> = accounts
        .iter()
        .map(|a| {
            let (load, spent) = a.snapshot.as_ref().map(stats::plan_load).unwrap_or((None, false));
            AccountLoad {
                id: a.id.clone(),
                label: a.label.clone(),
                // No snapshot yet (never run) counts as 0 %: it gets picked, runs
                // once, and from then on reports its real usage.
                load_percent: load.unwrap_or(0.0),
                source: "plan".to_string(),
                // A spent window makes it ineligible even with no block tier set:
                // Codex windows never say `blocked`, and the load reads 5h first.
                eligible: a.status == STATUS_READY && !a.over_tier && !spent,
            }
        })
        .collect();

    let default = accounts.iter().position(|a| a.is_default).map(|i| &loads[i]);
    let recommended = loads
        .iter()
        .filter(|l| l.eligible)
        .min_by(|a, b| a.load_percent.partial_cmp(&b.load_percent).unwrap_or(std::cmp::Ordering::Equal));
    let should_swap = match (recommended, default) {
        (Some(rec), Some(def)) if rec.id == def.id => false,
        // A healthy default only moves when the lighter account is ahead by the threshold.
        (Some(rec), Some(def)) if def.eligible => def.load_percent - rec.load_percent >= s.threshold_pct,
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

/// One engine's debounce flag and single-flight lock. Per engine, so a burst
/// of one engine's updates never swallows the other's request.
#[derive(Default)]
pub(crate) struct EngineGuard {
    scheduled: Mutex<bool>,
    apply: Mutex<()>,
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

/// [`evaluate_with`] on the app's guard; a swap tells every window to re-read
/// that engine's list (new star, badge).
pub async fn evaluate_and_maybe_swap(app: &AppHandle, db: &Db, engine: BalanceEngine) -> Result<(), String> {
    if evaluate_with(db, guard().of(engine), engine, Utc::now()).await?.is_some() {
        if engine == BalanceEngine::Codex {
            emit_changed(app, AccountKind::Codex);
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
            eprintln!("{engine:?} auto-balance eval failed: {e}");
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
/// link. A link to a deleted account is pinned too: it resolves to the shared
/// login, not the default.
async fn is_unpinned_codex_start(db: &Db, project_id: &str, run_account_id: Option<&str>) -> bool {
    run_account_id != Some("")
        && run_account_id.map(str::trim).filter(|v| !v.is_empty()).is_none()
        && codex_accounts::project_account_id(db, project_id).await.is_none()
}

/// Before an unpinned Codex start: one synchronous evaluation, so the run
/// starts on a freshly chosen default. True when it moved the default. Never
/// fails the start: an evaluation error is logged.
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
            eprintln!("codex auto-balance before start failed: {e}");
            false
        }
    }
}

/// A new Codex run's account: run → project → default → shared login, with
/// the default refreshed first for an unpinned start.
pub(crate) async fn codex_start_account(
    app: &AppHandle,
    db: &Db,
    project_id: &str,
    run_account_id: Option<&str>,
) -> Result<Option<codex_accounts::CodexRuntimeAccount>, String> {
    if refresh_before_codex_start(db, guard().of(BalanceEngine::Codex), project_id, run_account_id, Utc::now()).await {
        emit_changed(app, AccountKind::Codex);
    }
    codex_accounts::resolve_runtime_account(db, Some(project_id), run_account_id).await
}

#[cfg(test)]
#[path = "account_balance_tests.rs"]
mod tests;
