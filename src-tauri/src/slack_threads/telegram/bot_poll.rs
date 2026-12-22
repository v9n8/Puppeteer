//! One `getUpdates` long-poll loop per bot while the app runs and `integrations.telegram` is
//! on (no webhook). `reconcile` is the only place loops start or stop: at app start, on a prop
//! switch, after add / validate / remove. Stopping aborts the task, which drops the request in
//! flight at once.
//!
//! Waits (all in `wait_unit`s): a request never starts less than one unit after the previous
//! one; network / 5xx / unexpected answers back off 1, 2, 4 … 60; 409 the same, shown as a
//! conflict (the app never deletes a webhook); 429 waits exactly `retry_after`; 401 stops the
//! loop until Validate or a new token. Sleep / wake needs nothing special: a frozen request
//! ends at its timeout and the loop polls again.

use super::bot_api::{ApiError, BotApi, BotApiConfig};
use super::bot_store;
use super::bot_threads;
use super::bot_tokens::{BotTokens, KeyringTokens};
use crate::db::Db;
use crate::features::{self, apply::Change};
use crate::slack_threads::SlackThreadsState;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tokio::task::JoinHandle;

pub const FEATURE: &str = "integrations.telegram";
/// First reconcile after app start (like the PR Inbox poller).
const FIRST_TICK: Duration = Duration::from_secs(10);
/// Longest backoff, in units.
const MAX_BACKOFF: u64 = 60;
/// Buffer purge interval while loops run.
const PURGE_EVERY: Duration = Duration::from_secs(24 * 3600);

/// What the loop does after one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub wait_units: u64,
    pub stop: bool,
}

/// The wait after a request: `error` = `None` for a success; `failures` = consecutive failures
/// counting this one (429 does not count).
pub fn next_wait(error: Option<&ApiError>, failures: u32) -> Step {
    let backoff = || 2u64.saturating_pow(failures.saturating_sub(1)).min(MAX_BACKOFF);
    match error {
        None => Step { wait_units: 0, stop: false },
        Some(ApiError::InvalidToken) => Step { wait_units: 0, stop: true },
        Some(ApiError::RetryAfter(secs)) => Step { wait_units: *secs, stop: false },
        Some(ApiError::Conflict | ApiError::Network(_)) => Step { wait_units: backoff(), stop: false },
    }
}

struct Inner {
    cfg: BotApiConfig,
    tokens: Arc<dyn BotTokens>,
    loops: Mutex<HashMap<String, JoinHandle<()>>>,
    /// Two reconciles never interleave (a prop switch racing an add).
    reconcile: tokio::sync::Mutex<()>,
    purged_at: Mutex<Option<Instant>>,
}

/// The bots' loops (managed Tauri state).
#[derive(Clone)]
pub struct TelegramBotsState {
    inner: Arc<Inner>,
}

impl TelegramBotsState {
    pub fn new(cfg: BotApiConfig, tokens: Arc<dyn BotTokens>) -> Self {
        TelegramBotsState {
            inner: Arc::new(Inner {
                cfg,
                tokens,
                loops: Mutex::default(),
                reconcile: tokio::sync::Mutex::new(()),
                purged_at: Mutex::default(),
            }),
        }
    }

    pub fn for_app() -> Self {
        Self::new(BotApiConfig::default(), Arc::new(KeyringTokens))
    }

    pub fn api(&self) -> BotApi {
        BotApi::new(&self.inner.cfg)
    }

    pub fn tokens(&self) -> &dyn BotTokens {
        self.inner.tokens.as_ref()
    }

    /// Whether a loop runs for `bot_id`.
    #[cfg(test)]
    pub fn is_polling(&self, bot_id: &str) -> bool {
        self.inner.loops.lock().is_ok_and(|l| l.get(bot_id).is_some_and(|h| !h.is_finished()))
    }

    /// Abort `bot_id`'s loop (its request in flight is dropped).
    pub fn stop(&self, bot_id: &str) {
        if let Some(h) = self.inner.loops.lock().ok().and_then(|mut l| l.remove(bot_id)) {
            h.abort();
        }
    }

    /// Start a loop for every bot that should poll and has none; stop the others. Idempotent.
    pub async fn reconcile(&self, threads: &SlackThreadsState) {
        let _one = self.inner.reconcile.lock().await;
        let db = &threads.ctx().db;
        let wanted = if features::is_on(db, FEATURE).await {
            match bot_store::bots_to_poll(db).await {
                Ok(ids) => ids,
                Err(e) => {
                    tracing::warn!(event = "telegram_bots_read_failed", error = %e);
                    return;
                }
            }
        } else {
            Vec::new()
        };
        if !wanted.is_empty() {
            self.maybe_purge(db).await;
        }
        let Ok(mut loops) = self.inner.loops.lock() else { return };
        loops.retain(|id, h| {
            let keep = !h.is_finished() && wanted.contains(id);
            if !keep {
                h.abort();
            }
            keep
        });
        for id in wanted {
            if !loops.contains_key(&id) {
                let handle = tokio::spawn(run_loop(self.clone(), threads.clone(), id.clone()));
                loops.insert(id, handle);
            }
        }
    }

    /// Holds every reconcile off until dropped: a bot being removed cannot get a new loop between
    /// its stop and the delete of its row.
    pub async fn hold_reconcile(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.reconcile.lock().await
    }

    /// Stop `bot_id`'s loop, then reconcile (a new token or a validated one polls again).
    pub async fn restart(&self, threads: &SlackThreadsState, bot_id: &str) {
        self.stop(bot_id);
        self.reconcile(threads).await;
    }

    async fn maybe_purge(&self, db: &Db) {
        let due = self.inner.purged_at.lock().is_ok_and(|p| p.is_none_or(|at| at.elapsed() >= PURGE_EVERY));
        if !due {
            return;
        }
        match bot_store::purge(db, chrono::Utc::now()).await {
            Ok(_) => {
                if let Ok(mut p) = self.inner.purged_at.lock() {
                    *p = Some(Instant::now());
                }
            }
            Err(e) => tracing::warn!(event = "telegram_buffer_purge_failed", error = %e),
        }
    }
}

fn log_error(bot_id: &str, code: &str) {
    tracing::info!(event = "telegram_poll_error", bot_id, code);
}

async fn record(db: &Db, bot_id: &str, code: Option<&str>, stop: bool) {
    if let Err(e) = bot_store::set_error(db, bot_id, code, stop).await {
        tracing::warn!(event = "telegram_bot_write_failed", bot_id, error = %e);
    }
}

/// The loop of one bot; ends only on a revoked token or a missing one (or when aborted).
async fn run_loop(state: TelegramBotsState, threads: SlackThreadsState, bot_id: String) {
    let db = threads.ctx().db.clone();
    let unit = state.inner.cfg.wait_unit;
    let mut failures = 0u32;
    // An unreadable store is often transient (a dismissed prompt, a keyring still locked at
    // login): retry with the poll backoff instead of leaving the bot unpolled for the session.
    let token = loop {
        match state.tokens().get(&bot_id).await {
            Ok(Some(t)) => break t,
            Ok(None) => return record(&db, &bot_id, Some(super::NO_TOKEN), false).await,
            Err(_) => {
                failures = failures.saturating_add(1);
                log_error(&bot_id, super::SECRET_STORE_UNAVAILABLE);
                record(&db, &bot_id, Some(super::SECRET_STORE_UNAVAILABLE), false).await;
                let wait = next_wait(Some(&ApiError::Network("secret store")), failures).wait_units;
                tokio::time::sleep(unit.saturating_mul(wait as u32)).await;
            }
        }
    };
    failures = 0;
    let api = state.api();
    let mut last_start: Option<Instant> = None;
    loop {
        if let Some(at) = last_start {
            let gap = at.elapsed();
            if gap < unit {
                tokio::time::sleep(unit - gap).await;
            }
        }
        last_start = Some(Instant::now());
        let result = match bot_store::offset(&db, &bot_id).await {
            Ok(offset) => api.get_updates(&token, offset).await,
            Err(_) => Err(ApiError::Network("database busy")),
        };
        let error = match result {
            Ok(updates) => match batch(&state, &threads, &bot_id, &updates).await {
                Ok(()) => None,
                Err(e) => {
                    tracing::warn!(event = "telegram_batch_failed", bot_id = %bot_id, error = %e);
                    Some(ApiError::Network("database busy"))
                }
            },
            Err(e) => Some(e),
        };
        if let Some(e) = &error {
            if !matches!(e, ApiError::RetryAfter(_)) {
                failures = failures.saturating_add(1);
            }
            log_error(&bot_id, e.code());
            let shown = match e {
                ApiError::RetryAfter(_) => None,
                other => Some(other.code()),
            };
            if let Some(code) = shown {
                record(&db, &bot_id, Some(code), matches!(e, ApiError::InvalidToken)).await;
            }
        } else {
            failures = 0;
        }
        let step = next_wait(error.as_ref(), failures);
        if step.stop {
            return;
        }
        if step.wait_units > 0 {
            tokio::time::sleep(unit.saturating_mul(step.wait_units.min(u32::MAX as u64) as u32)).await;
        }
    }
}

/// Store one answer, then queue the threads it changed.
async fn batch(
    state: &TelegramBotsState,
    threads: &SlackThreadsState,
    bot_id: &str,
    updates: &[serde_json::Value],
) -> sqlx::Result<()> {
    let db = &threads.ctx().db;
    let now = chrono::Utc::now();
    let changed = bot_store::apply_batch(db, bot_id, updates, now).await?;
    bot_store::record_ok_poll(db, bot_id, !updates.is_empty(), now).await?;
    if !changed.is_empty() {
        for id in bot_threads::rows_to_refresh(db, &changed).await? {
            threads.enqueue(&id, false);
        }
    }
    state.maybe_purge(db).await;
    Ok(())
}

/// `features::apply` hook: switching `integrations.telegram` starts or stops every loop.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    if features::effective(change.before, FEATURE) == features::effective(change.after, FEATURE) {
        return;
    }
    let (Some(bots), Some(threads)) = (app.try_state::<TelegramBotsState>(), app.try_state::<SlackThreadsState>()) else {
        return;
    };
    let (bots, threads) = (bots.inner().clone(), threads.inner().clone());
    tauri::async_runtime::spawn(async move { bots.reconcile(&threads).await });
}

/// App setup, after both states are managed: the first reconcile after [`FIRST_TICK`].
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK).await;
        let (Some(bots), Some(threads)) = (app.try_state::<TelegramBotsState>(), app.try_state::<SlackThreadsState>()) else {
            return;
        };
        bots.inner().reconcile(threads.inner()).await;
    });
}
