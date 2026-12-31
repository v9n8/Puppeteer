//! A Claude session's sidecar kept warm for a short while after its turn
//! (QĐ-11): the next message of the session goes to the same process instead
//! of a new one, which saves the start-up of a new sidecar and CLI.
//!
//! The run is done everywhere: at a qualifying `result` the drain writes the
//! final row and announces `run:done` as an exit would, and the run's
//! `RunHandles` leave the registry into this module's table (**parked**).
//! Every "is it live?" check keeps reading the run as done. The next resume
//! takes the handles back (**lease**), and either re-registers them under the
//! same generation (**adopt**) when the process was spawned the way the
//! resume would spawn it, or closes the process and spawns a new one.
//!
//! A parked process closes after [`IDLE`], or at once on an account switch,
//! archive, trash, rewind or fork (any claim of the run), app quit, engine
//! traffic while parked, or a park over the cap ([`MAX_ENV`]; the oldest
//! goes). Its drain then ends quietly ([`take_quiet`]): the row
//! and the announcements were already done at the park.
//!
//! Rows are keyed like claims (`claim::table_of`); generations are unique for
//! the whole app. Lock order: registry lock, then this module's mutex, never
//! held across an await.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex as StdMutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::Notify;

use crate::runs::generation::RegistryGen;
use crate::runs::stdin_writer::SidecarInput;
use crate::runs::warm_reconfigure::Change;
use crate::runs::{RunHandles, RunRegistry};

/// How long a parked process waits for the session's next message.
pub const IDLE: Duration = Duration::from_secs(120);
/// How long a close waits for the process to exit after its input closed.
const CLOSE_WAIT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(5) };
/// How long a lease waits for the park's `run:done` to go out.
const ANNOUNCE_WAIT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(2) };
/// How long after a park a `rate_limit_event` still belongs to the parking
/// turn (the prompt suggestion's request). A later one opens a wake turn.
const RATE_LIMIT_GRACE: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(30) };

/// Kill switch: "0" in the env or in the settings row turns parking off.
pub const ENV: &str = "PUPPETEER_CLAUDE_KEEP_WARM";
pub const SETTING: &str = "claude_keep_warm";

/// Cap on parked processes that hold a sidecar: one more closes the oldest. A
/// whole number of 1 or more in the env; anything else is the default.
pub const MAX_ENV: &str = "PUPPETEER_CLAUDE_KEEP_WARM_MAX";
const DEFAULT_MAX: usize = 4;

/// The spawn env that changes how the session runs and that a running process
/// cannot pick up. A list, not the whole env: a start and a resume set
/// different envs (the resume's session id, the broker's per-spawn values).
pub const SPAWN_ENV: [&str; 13] = [
    "PUPPETEER_FALLBACK_MODEL",
    crate::runs::subagent_env::MODEL_ENV,
    crate::runs::subagent_env::EFFORT_ENV,
    crate::runs::subagent_env::CEILING_ENV,
    "PUPPETEER_USAGE_CAPTURE_MODE",
    crate::runs::compact_window::ENV,
    crate::runs::verify_on_stop::ENV,
    crate::runs::verify_on_stop::SUGGESTIONS_OFF_ENV,
    crate::runs::verify_on_stop::NO_BACKGROUND_ENV,
    crate::runs::user_hooks::ENV,
    "PUPPETEER_CLAUDE_PATH",
    crate::runs::project_trust::ENV,
    crate::runs::server_protection::ENV,
];

/// How a process was spawned, compared with how the next resume would spawn it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WarmKey {
    /// A session somebody watches (`precompact::is_interactive`).
    pub eligible: bool,
    pub claude_account: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The SDK permission mode (`sdk_permission_mode`).
    pub sdk_mode: String,
    pub cwd: String,
    /// [`hash_json`] of the assembled MCP map.
    pub mcp: u64,
    /// [`spawn_env_of`] the spawn's command.
    pub spawn_env: u64,
    /// [`context_for_key`](crate::runs::warm_context::context_for_key): the
    /// instruction, rule, skill, settings and memory files the CLI read at
    /// start. None (too many files, or a key that is never reused) never
    /// matches.
    pub context: Option<u64>,
    /// The resume has a style or language seed for the next prompt, which only
    /// a new process takes.
    pub reseed: bool,
}

/// What the next resume does with a parked process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    Reuse,
    /// Switch model, effort or mode in place first (`warm_reconfigure`).
    Reconfigure(Change),
    /// Close it and spawn a new one; the first field that differs.
    Respawn(&'static str),
}

const BYPASS: &str = "bypassPermissions";

/// Model, effort and mode can change on the live process; a cleared model or
/// effort (back to the CLI's default) and a bypassPermissions crossing (the
/// sidecar wires its permission callback at spawn) cannot.
pub fn compare(old: &WarmKey, new: &WarmKey) -> Fit {
    let differs = if !old.eligible || !new.eligible {
        Some("not interactive")
    } else if crate::runs::account_switch::needs_respawn(old.claude_account.as_deref(), new.claude_account.as_deref()) {
        Some("account")
    } else if old.model.is_some() && new.model.is_none() {
        Some("model cleared")
    } else if old.effort.is_some() && new.effort.is_none() {
        Some("effort cleared")
    } else if (old.sdk_mode == BYPASS) != (new.sdk_mode == BYPASS) {
        Some("bypass")
    } else if old.mcp != new.mcp {
        Some("mcp")
    } else if old.cwd != new.cwd {
        Some("cwd")
    } else if old.context.is_none() || old.context != new.context {
        Some("context files")
    } else if old.spawn_env != new.spawn_env {
        Some("spawn env")
    } else if new.reseed {
        Some("style or language")
    } else {
        None
    };
    if let Some(why) = differs {
        return Fit::Respawn(why);
    }
    let changed = |a: &Option<String>, b: &Option<String>| (a != b).then(|| b.clone()).flatten();
    let change = Change {
        model: changed(&old.model, &new.model),
        effort: changed(&old.effort, &new.effort),
        mode: (old.sdk_mode != new.sdk_mode).then(|| new.sdk_mode.clone()),
    };
    if change.is_empty() {
        Fit::Reuse
    } else {
        Fit::Reconfigure(change)
    }
}

fn hash_of(value: impl Hash) -> u64 {
    // Fixed keys: the same value hashes the same at the start and the resume.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub fn hash_json(value: &Value) -> u64 {
    hash_of(value.to_string())
}

/// [`SPAWN_ENV`] as `cmd` sets it (a removed or unset name hashes as None).
pub fn spawn_env_of(cmd: &tokio::process::Command) -> u64 {
    let envs: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> =
        cmd.as_std().get_envs().map(|(k, v)| (k.to_os_string(), v.map(|v| v.to_os_string()))).collect();
    let picked: Vec<Option<String>> = SPAWN_ENV
        .iter()
        .map(|name| {
            envs.iter()
                .find(|(k, _)| k == std::ffi::OsStr::new(name))
                .and_then(|(_, v)| v.as_ref())
                .map(|v| v.to_string_lossy().into_owned())
        })
        .collect();
    hash_of(picked)
}

pub fn enabled_from(env: Option<&str>, setting: Option<&str>) -> bool {
    env.map(str::trim) != Some("0") && setting.map(str::trim) != Some("0")
}

pub async fn enabled(db: &sqlx::SqlitePool) -> bool {
    let setting: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(SETTING)
        .fetch_optional(db)
        .await
        .map_err(|e| tracing::warn!(event = "keep_warm_setting_failed", error = %e))
        .ok()
        .flatten();
    enabled_from(std::env::var(ENV).ok().as_deref(), setting.as_deref())
}

pub fn max_from(env: Option<&str>) -> usize {
    env.and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n >= 1).unwrap_or(DEFAULT_MAX)
}

/// Read at each park, like [`enabled`] reads the kill switch.
fn max_parked() -> usize {
    max_from(std::env::var(MAX_ENV).ok().as_deref())
}

/// Park instead of closing: a Claude user turn that ended well, where today's
/// code closes the input (`closing`), not on a Stop, on a process spawned for
/// a session somebody watches, whose key has a context (without one,
/// `compare` never adopts it, so parking would only hold the process).
pub fn wants_park(engine: &str, result: &Value, closing: bool, stopping: bool, unresolved_error: bool, key: Option<&WarmKey>) -> bool {
    let origin_less = matches!(result.get("origin"), None | Some(Value::Null));
    engine == "claude"
        && closing
        && !stopping
        && origin_less
        && result.get("subtype").and_then(Value::as_str) == Some("success")
        && !crate::runs::auto_mode_unchecked::result_failed(result)
        && !unresolved_error
        && key.is_some_and(|k| k.eligible && k.context.is_some())
}

struct Parked {
    generation: u64,
    /// None while a resume holds the lease.
    handles: Option<RunHandles>,
    key: WarmKey,
    token: u64,
    /// The park's `run:done` is out.
    announced: bool,
    at: std::time::Instant,
}

#[derive(Default)]
struct State {
    parked: HashMap<(usize, String), Parked>,
    /// Generations whose drain ends without a word: the park said it all.
    quiet: HashSet<u64>,
    /// Quiet generations that ran a turn by themselves while parked (a wake).
    woken: HashSet<u64>,
    /// How each live process was spawned.
    spawned: HashMap<u64, WarmKey>,
    /// Adopted processes whose next prompt still owes its `<current_state>`
    /// block, with their cwd.
    turn_state_due: HashMap<u64, String>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<StdMutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn announced_notify() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Beside the spawn's `register`.
pub fn record_spawn(generation: u64, key: WarmKey) {
    state().spawned.insert(generation, key);
}

pub fn spawned_key(generation: u64) -> Option<WarmKey> {
    state().spawned.get(&generation).cloned()
}

/// Moves the run's own entry out of the registry, with `stdin` (held since its
/// `result`) put back. None: the entry is gone or a turn, a Stop or a
/// follow-up came meanwhile; `stdin` is then dropped, which closes as today.
/// Some: the park's token, for its idle deadline.
pub async fn park(registry: &RunRegistry, run_id: &str, generation: u64, stdin: SidecarInput) -> Option<u64> {
    park_capped(registry, run_id, generation, stdin, max_parked()).await
}

async fn park_capped(registry: &RunRegistry, run_id: &str, generation: u64, stdin: SidecarInput, max: usize) -> Option<u64> {
    let mut reg = registry.lock().await;
    let idle = reg.own(run_id, generation).is_some_and(|h| {
        h.stdin.is_none() && !h.turn_gate.busy && !h.turn_gate.stopping && h.turn_gate.queued.is_empty()
    });
    if !idle {
        return None;
    }
    let table = super::claim::table_of(&reg);
    let mut handles = reg.remove_own(run_id, generation)?;
    handles.stdin = Some(stdin);
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let mut st = state();
    let key = st.spawned.get(&generation).cloned().unwrap_or_default();
    st.quiet.insert(generation);
    let parked = Parked { generation, handles: Some(handles), key, token, announced: false, at: std::time::Instant::now() };
    let slot = (table, run_id.to_string());
    let older = st.parked.insert(slot.clone(), parked);
    // A process a resume holds (no handles) is that resume's to decide.
    let others: Vec<_> = st
        .parked
        .iter()
        .filter(|(s, p)| p.handles.is_some() && **s != slot)
        .map(|(s, p)| (p.at, p.generation, s.clone()))
        .collect();
    let count = others.len() + 1;
    let evicted: Vec<(String, Parked)> =
        over_cap(others, max).into_iter().filter_map(|s| st.parked.remove(&s).map(|p| (s.1, p))).collect();
    drop(st);
    drop(reg);
    if let Some(handles) = older.and_then(|p| p.handles) {
        close_later(handles);
    }
    // Their generations stay quiet: the drains end silently, as after an idle timeout.
    for (id, p) in evicted {
        tracing::info!(event = "warm_evicted", run_id = %id, generation = p.generation, parked = count, max);
        if let Some(handles) = p.handles {
            close_later(handles);
        }
    }
    Some(token)
}

/// Of the other parked processes that hold one, the slots to close so that at
/// most `max` hold one with the one just parked: the oldest first, by park time
/// then generation (unique, increasing).
fn over_cap(mut others: Vec<(std::time::Instant, u64, (usize, String))>, max: usize) -> Vec<(usize, String)> {
    let extra = (others.len() + 1).saturating_sub(max);
    others.sort();
    others.into_iter().take(extra).map(|(_, _, slot)| slot).collect()
}

/// The park's `run:done` is out: a waiting lease may take the process.
pub fn announced(generation: u64) {
    if let Some(p) = state().parked.values_mut().find(|p| p.generation == generation) {
        p.announced = true;
    }
    announced_notify().notify_waiters();
}

/// A parked process taken by a resume. Dropping it closes the process.
pub struct Lease {
    table: usize,
    run_id: String,
    generation: u64,
    key: WarmKey,
    handles: Option<RunHandles>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(handles) = self.handles.take() {
            forget_slot(self.table, &self.run_id, self.generation);
            close_later(handles);
        }
    }
}

/// The run's parked process, once its `run:done` is out (waits up to
/// [`ANNOUNCE_WAIT`]). Taken before the resume's claim, which would close it.
pub async fn lease(registry: &RunRegistry, run_id: &str) -> Option<Lease> {
    let table = super::claim::table_of(&*registry.lock().await);
    let deadline = tokio::time::Instant::now() + ANNOUNCE_WAIT;
    loop {
        let notified = announced_notify().notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        {
            let mut st = state();
            let p = st.parked.get_mut(&(table, run_id.to_string()))?;
            if p.announced {
                let handles = Some(p.handles.take()?);
                return Some(Lease { table, run_id: run_id.to_string(), generation: p.generation, key: p.key.clone(), handles });
            }
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return None;
        }
    }
}

/// What [`try_adopt`] did with the leased process.
#[derive(Debug, PartialEq)]
pub enum Adopt {
    /// Re-registered under its generation: it takes the resume's turn.
    Adopted(u64),
    /// Closed: the resume spawns a new process.
    Respawn,
    /// Closed: a Stop reached the resume (`launch_cancel`), nothing runs.
    Cancelled,
}

/// Re-registers the leased process (same generation) when `key` fits, after a
/// model, effort or mode switch the process applied, and the resume continues
/// the session as it is (`resumable`: no rewind, no fork). Otherwise the
/// process is closed (awaited, so its broker and ssh guards are gone before the
/// resume wires new ones): [`Adopt::Respawn`], or [`Adopt::Cancelled`] when a
/// Stop flagged the resume, decided under the registry lock like a spawn's insert.
pub async fn try_adopt(registry: &RunRegistry, mut lease: Lease, key: &WarmKey, resumable: bool) -> Adopt {
    let mut fit = if resumable { compare(&lease.key, key) } else { Fit::Respawn("rewind, fork or new session") };
    if let Fit::Reconfigure(change) = &fit {
        let input = lease.handles.as_ref().and_then(|h| h.stdin.as_ref());
        let applied = match input {
            Some(input) => crate::runs::warm_reconfigure::apply(input, lease.generation, change).await,
            None => Err("no input".to_string()),
        };
        match applied {
            Ok(()) => {
                tracing::info!(event = "warm_reconfigured", run_id = %lease.run_id, change = ?change);
                let spawned = &lease.key;
                lease.key = WarmKey { model: key.model.clone(), effort: key.effort.clone(), sdk_mode: key.sdk_mode.clone(), ..spawned.clone() };
                fit = Fit::Reuse;
            }
            Err(e) => {
                tracing::info!(event = "warm_reconfigure_refused", run_id = %lease.run_id, reason = %e);
                fit = Fit::Respawn("reconfigure refused");
            }
        }
    }
    let mut stopped = false;
    if fit == Fit::Reuse {
        let mut reg = registry.lock().await;
        let Some(mut handles) = lease.handles.take() else { return Adopt::Respawn };
        stopped = super::claim::cancelled_in(&reg, &lease.run_id);
        let alive = matches!(handles.child.try_wait(), Ok(None));
        let mut st = state();
        let slot = (lease.table, lease.run_id.clone());
        let ours = st.parked.get(&slot).is_some_and(|p| p.generation == lease.generation && p.handles.is_none())
            && st.quiet.contains(&lease.generation);
        if alive && ours && !stopped && !reg.contains_key(&lease.run_id) {
            st.parked.remove(&slot);
            st.quiet.remove(&lease.generation);
            st.spawned.insert(lease.generation, lease.key.clone());
            st.turn_state_due.insert(lease.generation, lease.key.cwd.clone());
            drop(st);
            // "Allow for this run" covers one turn, as on a new process: the
            // adopted turn asks again.
            crate::runs::broker::approver::run_memory::forget(&lease.run_id);
            reg.insert(lease.run_id.clone(), handles);
            tracing::info!(event = "warm_adopted", run_id = %lease.run_id, generation = lease.generation);
            return Adopt::Adopted(lease.generation);
        }
        lease.handles = Some(handles);
    }
    tracing::info!(event = "warm_respawn", run_id = %lease.run_id, reason = ?fit);
    let handles = lease.handles.take();
    forget_slot(lease.table, &lease.run_id, lease.generation);
    if let Some(handles) = handles {
        close(handles).await;
    }
    // Not reused for another reason: a fresh spawn would only be killed at its insert.
    if stopped || super::claim::cancelled_in(&*registry.lock().await, &lease.run_id) {
        Adopt::Cancelled
    } else {
        Adopt::Respawn
    }
}

fn forget_slot(table: usize, run_id: &str, generation: u64) {
    let mut st = state();
    let slot = (table, run_id.to_string());
    if st.parked.get(&slot).is_some_and(|p| p.generation == generation) {
        st.parked.remove(&slot);
    }
}

/// Drop the input (the sidecar ends its session and exits, as a close does
/// today), wait up to [`CLOSE_WAIT`] for the exit, else kill its group.
pub async fn close(mut handles: RunHandles) {
    handles.stdin.take();
    release_run_guards(&mut handles);
    if tokio::time::timeout(CLOSE_WAIT, handles.child.wait()).await.is_err() {
        if let Some(pgid) = handles.pgid {
            crate::runs::sidecar::kill_process_group(pgid);
        }
        let _ = handles.child.kill().await;
    }
}

/// The guards keyed by run id (the broker registration, the ssh dir) go at
/// once, not after the exit: the run's next sidecar may wire its own meanwhile,
/// and a late drop would remove those.
fn release_run_guards(handles: &mut RunHandles) {
    handles.broker_run.take();
    handles.ssh_access.take();
}

fn close_later(mut handles: RunHandles) {
    release_run_guards(&mut handles);
    match tokio::runtime::Handle::try_current() {
        Ok(rt) => {
            rt.spawn(close(handles));
        }
        // No runtime: the drop kills it (`kill_on_drop`).
        Err(_) => drop(handles),
    }
}

/// Close the run's parked process now (claim, archive, trash). One a resume
/// has leased is left to that resume: it holds the run's claim, or takes it
/// next, and decides. Sync: callable under the registry lock (`claim::take`).
pub(crate) fn discard_in(table: usize, run_id: &str) {
    let slot = (table, run_id.to_string());
    let mut st = state();
    if !st.parked.get(&slot).is_some_and(|p| p.handles.is_some()) {
        return;
    }
    let taken = st.parked.remove(&slot);
    drop(st);
    if let Some(p) = taken {
        tracing::info!(event = "warm_discarded", run_id = %run_id, generation = p.generation);
        if let Some(handles) = p.handles {
            close_later(handles);
        }
    }
}

pub async fn discard(registry: &RunRegistry, run_id: &str) {
    let table = super::claim::table_of(&*registry.lock().await);
    discard_in(table, run_id);
}

/// An account switch: a process on another account than `account` closes.
pub async fn discard_if_account(registry: &RunRegistry, run_id: &str, account: Option<&str>) {
    let table = super::claim::table_of(&*registry.lock().await);
    let other = state()
        .parked
        .get(&(table, run_id.to_string()))
        .is_some_and(|p| crate::runs::account_switch::needs_respawn(p.key.claude_account.as_deref(), account));
    if other {
        discard_in(table, run_id);
    }
}

fn discard_where(pick: impl Fn(&Parked) -> bool) {
    let mut st = state();
    let slots: Vec<(usize, String)> = st.parked.iter().filter(|(_, p)| pick(p)).map(|(k, _)| k.clone()).collect();
    let taken: Vec<Parked> = slots.iter().filter_map(|k| st.parked.remove(k)).collect();
    drop(st);
    for handles in taken.into_iter().filter_map(|p| p.handles) {
        close_later(handles);
    }
}

/// An account delete: every process parked on Claude account `account` closes,
/// awaited (unlike [`discard_where`]) so none still holds the account's folder
/// when the delete signs it out and removes it. One a resume has leased stays.
pub async fn close_account(account: &str) {
    let taken: Vec<RunHandles> = {
        let mut st = state();
        let slots: Vec<(usize, String)> = st
            .parked
            .iter()
            .filter(|(_, p)| p.handles.is_some() && p.key.claude_account.as_deref() == Some(account))
            .map(|(k, _)| k.clone())
            .collect();
        slots.iter().filter_map(|k| st.parked.remove(k)).filter_map(|p| p.handles).collect()
    };
    // Side by side: each can take up to `CLOSE_WAIT`.
    futures_util::future::join_all(taken.into_iter().map(close)).await;
}

/// The idle deadline of the park that got `token`; a later park of the same
/// process (after an adopt) has another token and stays.
pub fn expire(generation: u64, token: u64) {
    discard_where(|p| p.generation == generation && p.token == token);
}

/// `line` reached the drain of `generation`. An engine message while parked
/// (a wake turn, a new background task) means the session is not idle, and
/// its run is done, so it closes. The sidecar's own `_puppeteer_*` lines (task
/// output, usage, heartbeat) and a `status` line (a mode switch reports one)
/// do not count; the sidecar keeps a model switch's own echo (`switchEcho`).
/// Nor do a `prompt_suggestion`, a `commands_changed` (a skill or command file
/// was edited) or a `rate_limit_event` within [`RATE_LIMIT_GRACE`] of the park:
/// bookkeeping, not a wake turn. A later `rate_limit_event` is a request the
/// session made by itself, so it counts: adopting would join that turn.
/// A wake turn during a switch still counts, so that process is not adopted.
pub fn engine_traffic(generation: u64, line: &Value) {
    let kind = line.get("type").and_then(Value::as_str).unwrap_or_default();
    let subtype = line.get("subtype").and_then(Value::as_str);
    let system = kind == "system" && matches!(subtype, Some("status" | "commands_changed"));
    let bookkeeping = kind == "prompt_suggestion" || (kind == "rate_limit_event" && within_grace(generation));
    if !kind.starts_with("_puppeteer_") && !system && !bookkeeping {
        let mut st = state();
        if st.quiet.contains(&generation) {
            st.woken.insert(generation);
        }
        drop(st);
        discard_where(|p| p.generation == generation);
    }
}

/// No park of `generation` (closing, or not parked yet) counts as within.
fn within_grace(generation: u64) -> bool {
    state().parked.values().find(|p| p.generation == generation).is_none_or(|p| p.at.elapsed() < RATE_LIMIT_GRACE)
}

/// The process of `generation` is parked (or leased by a resume).
pub fn is_parked(generation: u64) -> bool {
    state().parked.values().any(|p| p.generation == generation)
}

/// UX-103 on an adopted process: a new one puts the `<current_state>` block
/// before its first message (`startQuery` in the sidecar), an adopted one
/// started its query turns ago. So the first prompt after an adopt carries the
/// block in its text, the same way (none before a slash command). None: send
/// `text` as it is.
pub async fn with_turn_state(generation: u64, text: &str) -> Option<String> {
    let cwd = state().turn_state_due.remove(&generation)?;
    if text.starts_with('/') {
        return None;
    }
    let block = crate::runs::current_state::now(&cwd).await;
    Some(if text.is_empty() { block } else { format!("{block}\n\n{text}") })
}

/// The drain of `generation` ends without a word (its process is parked,
/// leased or being closed after a park).
pub fn is_quiet(generation: u64) -> bool {
    state().quiet.contains(&generation)
}

/// The process of `generation` sat parked since its park: not adopted (an adopt
/// ends the quiet) and no turn of its own (a wake, [`engine_traffic`]). The
/// transcript lines it writes meanwhile are its exit tail only.
pub fn idle_since_park(generation: u64) -> bool {
    let st = state();
    st.quiet.contains(&generation) && !st.woken.contains(&generation)
}

#[cfg(test)]
pub(crate) fn quiet_for_test(generation: u64) {
    state().quiet.insert(generation);
}

/// Some process of `run_id` is parked.
pub fn is_parked_run(run_id: &str) -> bool {
    state().parked.keys().any(|(_, id)| id == run_id)
}

/// The drain of `generation` ends: true when its end was already announced at
/// a park and it must write and emit nothing. A process still parked (it
/// died by itself) is let go.
pub fn take_quiet(generation: u64) -> bool {
    let mut st = state();
    st.spawned.remove(&generation);
    st.turn_state_due.remove(&generation);
    st.woken.remove(&generation);
    let quiet = st.quiet.remove(&generation);
    let slots: Vec<(usize, String)> =
        st.parked.iter().filter(|(_, p)| p.generation == generation).map(|(k, _)| k.clone()).collect();
    let taken: Vec<Parked> = slots.iter().filter_map(|k| st.parked.remove(k)).collect();
    drop(st);
    for handles in taken.into_iter().filter_map(|p| p.handles) {
        close_later(handles);
    }
    quiet
}

/// App quit: kill every parked process now (sync, like `stop_app_sidecars`).
pub fn discard_all() {
    let taken: Vec<Parked> = state().parked.drain().map(|(_, p)| p).collect();
    for mut handles in taken.into_iter().filter_map(|p| p.handles) {
        if let Some(pgid) = handles.pgid {
            crate::runs::sidecar::kill_process_group(pgid);
        }
        let _ = handles.child.start_kill();
    }
}

#[cfg(test)]
#[path = "warm_idle_tests.rs"]
mod tests;
