//! TR-16: compact a large Claude session shortly before its prompt cache
//! expires (opt-in, `claude_precompact_before_expiry`, off by default).
//!
//! Compacting while the cache is still warm costs one cache read and the
//! summary; compacting after it expired re-reads the whole context uncached.
//! So when a turn of an interactive Claude session ends, [`on_turn_end`]
//! schedules `/compact` for `last main-thread request + TTL - 120 s` (a turn
//! that made no request, e.g. a local `/cost`, keeps that anchor; the turn of
//! the app's own `/compact`, done or failed, schedules nothing, so a failing
//! compaction cannot repeat on a cold cache). When that time comes the
//! session gets it through the normal send path (`auto_send::send`) only if
//! every condition in [`decide`] holds.
//!
//! The schedule lives in memory only, one entry per run in one map (the single
//! owner): the next turn end replaces it, any send to the run, an archive or
//! the setting turned off drops it (`auto_send::cancel_pending`,
//! [`on_setting_changed`]), and an app quit forgets it. Nothing here writes
//! the database and nothing is reloaded at start-up.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use sqlx::Row;
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::runs::pricing::CacheWrites;
use crate::runs::RunRegistry;

/// "true" | "false" (default). Remote Control may not set it (`remote::guard`):
/// it starts turns nobody asked for.
pub const SETTING: &str = "claude_precompact_before_expiry";
/// Smallest context (tokens) worth compacting. Twin of `CACHE_CHIP_MIN_CONTEXT`
/// in `src/lib/cacheExpiry.ts`: change both together.
pub const CONTEXT_MIN: u64 = 200_000;
/// The cache lifetimes a Claude request writes with; same values as
/// `ONE_HOUR_MS` / `FIVE_MIN_MS` in `src/lib/cacheExpiry.ts`.
pub const TTL_1H: Duration = Duration::from_secs(3600);
pub const TTL_5M: Duration = Duration::from_secs(300);
/// Send this long before the cache expires, so the compact turn still reads it.
pub const LEAD: Duration = Duration::from_secs(120);
/// The log record that marks the compact turn as the app's own.
pub const MARKER: &str = "_puppeteer_auto_compact";
/// What is sent.
pub const COMMAND: &str = "/compact";
/// A sleeper looks at the wall clock at least this often: a Mac asleep past
/// the due time wakes it within a minute (the timer itself is monotonic).
const MAX_SLEEP: Duration = Duration::from_secs(60);

/// What the stream told about a run's context, read at each turn end.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Observed {
    /// Tokens in the context after the last main-thread request.
    pub context: u64,
    /// The cache lifetime the last request that wrote the cache used.
    pub ttl: Option<Duration>,
    /// This turn compacted the session (`compact_boundary`).
    pub compacted: bool,
    /// When the last main-thread request answered: the cache's TTL runs from it.
    pub last_request: Option<DateTime<Utc>>,
}

fn observed() -> &'static Mutex<HashMap<String, Observed>> {
    static OBSERVED: OnceLock<Mutex<HashMap<String, Observed>>> = OnceLock::new();
    OBSERVED.get_or_init(Default::default)
}

/// Read one stream event of `run_id` (Claude only).
pub fn observe(run_id: &str, engine: &str, v: &Value) {
    if engine != "claude" {
        return;
    }
    let mut map = observed().lock().unwrap_or_else(|e| e.into_inner());
    apply(map.entry(run_id.to_string()).or_default(), v, Utc::now());
}

/// The run's sidecar ended: what its stream told is dropped, and so is the
/// own-`/compact` flag, as a sidecar that died before its `result` would
/// otherwise make the user's next turn count as the app's `/compact`.
pub fn forget_observed(run_id: &str) {
    observed().lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
    set_auto_turn(run_id, false);
}

/// The TTL a `usage` blob wrote with: 1 h when it wrote 1 h entries, else
/// 5 min when it wrote 5 min ones, else unknown (as `cacheTtlMs` in TS).
fn ttl_of(usage: Option<&Value>) -> Option<Duration> {
    let writes = CacheWrites::from_usage(usage);
    if writes.one_hour > 0 {
        Some(TTL_1H)
    } else if writes.five_min > 0 {
        Some(TTL_5M)
    } else {
        None
    }
}

/// Input + output + cache read + cache creation (as `contextMeter.ts` sums it).
fn context_of(usage: Option<&Value>) -> Option<u64> {
    let usage = usage?;
    let tok = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    let total = tok("input_tokens") + tok("output_tokens") + tok("cache_creation_input_tokens") + tok("cache_read_input_tokens");
    (total > 0).then_some(total)
}

/// [`observe`] on one run's facts, `at` being when `v` arrived (pure, for tests).
pub fn apply(o: &mut Observed, v: &Value, at: DateTime<Utc>) {
    match v.get("type").and_then(Value::as_str) {
        // Subagents (`parent_tool_use_id` set) have a context of their own.
        Some("assistant") if matches!(v.get("parent_tool_use_id"), None | Some(Value::Null)) => {
            let usage = v.pointer("/message/usage");
            if let Some(context) = context_of(usage) {
                o.context = context;
                o.last_request = Some(at);
            }
            // A request that only read the cache keeps the lifetime it was written with.
            if let Some(ttl) = ttl_of(usage) {
                o.ttl = Some(ttl);
            }
        }
        Some("system") if v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") => {
            o.compacted = true;
            o.context = 0;
        }
        _ => {}
    }
}

/// What this turn observed; the next turn starts not compacted.
pub fn end_turn_observed(run_id: &str) -> Observed {
    let mut map = observed().lock().unwrap_or_else(|e| e.into_inner());
    let Some(o) = map.get_mut(run_id) else { return Observed::default() };
    let seen = *o;
    o.compacted = false;
    seen
}

/// QĐ-11 / D-B13: a session somebody watches. Not a Conductor's worker, not
/// one a schedule or Remote Control started (`runs.unattended`).
pub fn is_interactive(role: Option<&str>, unattended: bool) -> bool {
    role != Some("worker") && !unattended
}

/// When to send: `TTL - LEAD` after the last request. Unknown TTL: never.
pub fn due_at(last_request: DateTime<Utc>, ttl: Option<Duration>) -> Option<DateTime<Utc>> {
    let left = ttl?.checked_sub(LEAD)?;
    Some(last_request + chrono::Duration::from_std(left).ok()?)
}

/// The cache of a schedule due at `due` has expired at `now`: compacting
/// would no longer save the uncached re-read.
pub fn cache_expired(due: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    chrono::Duration::from_std(LEAD).is_ok_and(|lead| now >= due + lead)
}

/// One run's schedule. `token` tells a replaced schedule's sleeper it lost.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pending {
    pub token: u64,
    pub due: DateTime<Utc>,
    pub context: u64,
}

fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    PENDING.get_or_init(Default::default)
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// What a turn end knows about its run.
#[derive(Debug, Clone, Copy)]
pub struct TurnEnd {
    pub setting_on: bool,
    pub claude: bool,
    pub interactive: bool,
    pub observed: Observed,
    /// This is the turn of the app's own `/compact` ([`fire`]), done or not.
    pub auto_compact: bool,
    /// The `result` is an error (e.g. the plan quota refused the turn): no
    /// cache was written to keep warm.
    pub failed: bool,
}

/// The core of [`on_turn_end`]: drop the run's old schedule (this turn
/// refreshed the cache) and set a new one when the turn qualifies. A compact
/// turn does not, so an automatic `/compact` never schedules another.
pub fn on_turn_end_with(run_id: &str, end: &TurnEnd) -> Option<Pending> {
    let mut map = pending().lock().unwrap_or_else(|e| e.into_inner());
    map.remove(run_id);
    if !end.setting_on || !end.claude || !end.interactive || end.observed.compacted || end.failed || end.auto_compact {
        return None;
    }
    let due = due_at(end.observed.last_request?, end.observed.ttl)?;
    let entry = Pending { token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed), due, context: end.observed.context };
    map.insert(run_id.to_string(), entry);
    Some(entry)
}

/// The run's schedule, removed, when `token` is still the current one.
pub fn take_if_current(run_id: &str, token: u64) -> Option<Pending> {
    let mut map = pending().lock().unwrap_or_else(|e| e.into_inner());
    if map.get(run_id).is_some_and(|p| p.token == token) {
        map.remove(run_id)
    } else {
        None
    }
}

fn is_current(run_id: &str, token: u64) -> bool {
    pending().lock().unwrap_or_else(|e| e.into_inner()).get(run_id).is_some_and(|p| p.token == token)
}

/// Runs whose next turn end is the app's own `/compact` ([`fire`]).
fn auto_turns() -> &'static Mutex<HashSet<String>> {
    static AUTO: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    AUTO.get_or_init(Default::default)
}

fn set_auto_turn(run_id: &str, on: bool) -> bool {
    let mut set = auto_turns().lock().unwrap_or_else(|e| e.into_inner());
    if on {
        set.insert(run_id.to_string())
    } else {
        set.remove(run_id)
    }
}

/// Drop `run_id`'s schedule (through `auto_send::cancel_pending`).
pub fn cancel(run_id: &str) {
    pending().lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

/// `update_setting` hook: turning the setting off drops every schedule.
pub fn on_setting_changed(key: &str, value: &str) {
    if key == SETTING && value.trim() != "true" {
        pending().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Why a due `/compact` was not sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Skip {
    SettingOff,
    /// A continue after the quota reset (TR-06) is armed: a `/compact` would
    /// cancel it through the shared hook, and the plan would refuse it anyway.
    LimitArmed,
    Archived,
    Trashed,
    /// The sleeper woke after the cache had expired (a Mac asleep).
    Expired,
    Running,
    PendingPermission,
    BackgroundTask,
    SmallContext,
    Budget,
}

impl Skip {
    pub fn reason(self) -> &'static str {
        match self {
            Skip::SettingOff => "setting_off",
            Skip::LimitArmed => "limit_armed",
            Skip::Archived => "archived",
            Skip::Trashed => "trashed",
            Skip::Expired => "cache_expired",
            Skip::Running => "running",
            Skip::PendingPermission => "pending_permission",
            Skip::BackgroundTask => "background_task",
            Skip::SmallContext => "small_context",
            Skip::Budget => "budget",
        }
    }
}

/// The run at fire time.
#[derive(Debug, Clone, Copy)]
pub struct Facts {
    pub setting_on: bool,
    /// `runs.limit_resume_at` is set.
    pub limit_armed: bool,
    pub archived: bool,
    /// The run, or its project, is in the Trash (or gone).
    pub trashed: bool,
    pub cache_expired: bool,
    pub in_flight: bool,
    pub pending_permission: bool,
    pub background_tasks: bool,
    pub context: u64,
    /// `quota_warn_percent` is set (> 0).
    pub warn_tier_on: bool,
    /// A plan window reached the warn tier.
    pub quota_warn: bool,
    /// The budget guard's block tier is reached.
    pub guard_over: bool,
}

/// D-B6: past the warn tier when it is set; with it off, the block tier.
pub fn budget_blocks(warn_tier_on: bool, quota_warn: bool, guard_over: bool) -> bool {
    guard_over || (warn_tier_on && quota_warn)
}

/// The blocking conditions of an automatic `/compact` (TR-FR-59), all in one
/// place: a change to the send path (TR-09) must keep every one of them.
/// Two more hold before this is reached: "the user sent nothing since that
/// turn" is the cancel hook (`auto_send::cancel_pending` drops the schedule,
/// so [`take_if_current`] finds nothing), and "the last turn was not a
/// compaction" is [`on_turn_end_with`] not scheduling one.
pub fn decide(f: &Facts) -> Result<(), Skip> {
    if !f.setting_on {
        return Err(Skip::SettingOff);
    }
    if f.limit_armed {
        return Err(Skip::LimitArmed);
    }
    if f.archived {
        return Err(Skip::Archived);
    }
    if f.trashed {
        return Err(Skip::Trashed);
    }
    if f.cache_expired {
        return Err(Skip::Expired);
    }
    if f.in_flight {
        return Err(Skip::Running);
    }
    if f.pending_permission {
        return Err(Skip::PendingPermission);
    }
    if f.background_tasks {
        return Err(Skip::BackgroundTask);
    }
    if f.context < CONTEXT_MIN {
        return Err(Skip::SmallContext);
    }
    if budget_blocks(f.warn_tier_on, f.quota_warn, f.guard_over) {
        return Err(Skip::Budget);
    }
    Ok(())
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
}

async fn is_enabled(db: &Db) -> bool {
    setting(db, SETTING).await.is_some_and(|v| v.trim() == "true")
}

/// At every Claude `result` (the turn's real end): replace the run's schedule.
pub async fn on_turn_end(app: &AppHandle, db: &Db, run_id: &str, engine: &str, result: &Value) {
    let observed = end_turn_observed(run_id);
    let setting_on = is_enabled(db).await;
    let claude = engine == "claude";
    let interactive = if setting_on && claude {
        sqlx::query("SELECT role, unattended FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
            .is_some_and(|r| is_interactive(r.get::<Option<String>, _>("role").as_deref(), r.get::<i64, _>("unattended") != 0))
    } else {
        false
    };
    let failed = result.get("is_error").and_then(Value::as_bool).unwrap_or(false);
    let auto_compact = set_auto_turn(run_id, false);
    let end = TurnEnd { setting_on, claude, interactive, observed, auto_compact, failed };
    if let Some(entry) = on_turn_end_with(run_id, &end) {
        spawn_sleeper(app.clone(), run_id.to_string(), entry);
    }
}

fn spawn_sleeper(app: AppHandle, run_id: String, entry: Pending) {
    tauri::async_runtime::spawn(async move {
        loop {
            // Replaced or cancelled: the current schedule has its own sleeper.
            if !is_current(&run_id, entry.token) {
                return;
            }
            match (entry.due - Utc::now()).to_std() {
                Ok(left) if !left.is_zero() => tokio::time::sleep(left.min(MAX_SLEEP)).await,
                _ => break,
            }
        }
        fire(&app, &run_id, entry.token).await;
    });
}

/// The run as [`decide`] sees it at `now`.
async fn gather(db: &Db, registry: &RunRegistry, run_id: &str, entry: &Pending, now: DateTime<Utc>) -> Facts {
    let sql = format!(
        "SELECT r.claude_account_id, r.limit_resume_at IS NOT NULL AS limit_armed, r.archived_at IS NOT NULL AS archived, \
         {} AS trashed FROM runs r LEFT JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
        crate::runs::auto_send::TRASHED_SQL,
    );
    let row = sqlx::query(&sql).bind(run_id).fetch_optional(db).await.ok().flatten();
    let (account, limit_armed, archived, trashed): (Option<String>, bool, bool, bool) = match &row {
        Some(r) => (r.get("claude_account_id"), r.get("limit_armed"), r.get("archived"), r.get("trashed")),
        // Gone from the database: as good as trashed.
        None => (None, false, false, true),
    };
    let background_tasks = registry.lock().await.get(run_id).is_some_and(|h| !h.turn_gate.bg_tasks.is_empty());
    let warn_percent = setting(db, "quota_warn_percent").await.unwrap_or_default();
    // A budget that cannot be read counts as reached: nothing is sent unasked on a guess.
    let (quota_warn, guard_over) = match crate::commands::stats::guard_status(db, "claude", account.as_deref()).await {
        Ok(s) => (s.is_quota_warn, s.is_over),
        Err(e) => {
            tracing::warn!(event = "precompact_budget_unknown", run_id = %run_id, error = %e);
            (true, true)
        }
    };
    Facts {
        setting_on: is_enabled(db).await,
        limit_armed,
        archived,
        trashed,
        cache_expired: cache_expired(entry.due, now),
        in_flight: crate::runs::auto_send::turn_in_flight(db, registry, run_id).await,
        pending_permission: !crate::runs::permission::pending_for(run_id).is_empty(),
        background_tasks,
        context: entry.context,
        warn_tier_on: crate::commands::stats::parse_quota_warn_percent(&warn_percent) > 0,
        quota_warn,
        guard_over,
    }
}

/// The record as one log line (newline included).
pub fn line(at: DateTime<Utc>) -> String {
    format!("{}\n", serde_json::json!({ "type": MARKER, "at": at.to_rfc3339_opts(SecondsFormat::Secs, true) }))
}

/// Mark the compact turn in the run's live log (the drain writes it to the
/// file and emits it, `live_records`).
async fn push_mark(registry: &RunRegistry, run_id: &str) {
    let Some(log_buf) = registry.lock().await.get(run_id).map(|h| h.log_buf.clone()) else { return };
    log_buf.lock().await.push_str(&line(Utc::now()));
}

async fn fire(app: &AppHandle, run_id: &str, token: u64) {
    let Some(entry) = take_if_current(run_id, token) else { return };
    let db = app.state::<Db>();
    let registry = app.state::<RunRegistry>();
    let facts = gather(db.inner(), registry.inner(), run_id, &entry, Utc::now()).await;
    if let Err(skip) = decide(&facts) {
        tracing::info!(event = "precompact_skipped", run_id = %run_id, reason = skip.reason());
        return;
    }
    // A resume runs in the mode the session ran in, never the (maybe wider) defaults.
    let mode = crate::runs::auto_send::ran_mode(db.inner(), run_id).await;
    // Set before the send: its turn may end before `send` returns.
    set_auto_turn(run_id, true);
    match crate::runs::auto_send::send(app, run_id, COMMAND, mode).await {
        Ok(()) => {
            push_mark(registry.inner(), run_id).await;
            tracing::info!(event = "precompact_sent", run_id = %run_id, context = entry.context);
        }
        Err(e) => {
            set_auto_turn(run_id, false);
            tracing::warn!(event = "precompact_send_failed", run_id = %run_id, error = %e);
        }
    }
}

#[cfg(test)]
#[path = "precompact_tests.rs"]
mod tests;
