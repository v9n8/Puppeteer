//! PR Inbox: one backend-owned list of the PRs waiting for the user's review.
//!
//! Every round goes through [`refresh`], which keeps the last result in memory
//! and broadcasts it ([`UPDATED_EVENT`]) to every window, so each window opens
//! on the cached list without a GitHub call of its own. A round asked for while
//! another runs waits for it and takes its outcome (single flight).
//!
//! The poller (`poller`) runs a round every `pr_inbox.poll_minutes` and shows
//! one native notification for the new human review requests (`seen`,
//! `notify`). Rounds the user or a window starts only update the seen set: the
//! list is on their screen.
//!
//! A reviewed PR whose head moved since its review is flagged for a re-review
//! (`rereview`).
//!
//! Each PR also carries its size, CI state and review decision, and a PR
//! another own account already reviewed is marked so the UI, badge and
//! notification can skip it (`stats`).
//!
//! Not exposed to the phone controller: no action in `remote/handler.rs`
//! reaches these commands, and no remote path writes either setting key.

mod fetch;
mod link;
mod notify;
pub mod poller;
pub mod rereview;
mod seen;
mod stats;
mod types;

#[cfg(test)]
pub(crate) use seen::SEEN_KEY;
pub use types::CachedPrInbox;
use types::PrInboxResult;

use crate::commands::github::PR_INBOX_FEATURE;
use crate::db::Db;
use crate::features::{self, apply::Change};
use std::future::Future;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// Broadcast to every window with a [`CachedPrInbox`] after each successful round.
pub const UPDATED_EVENT: &str = "pr-inbox://updated";
/// Emitted when the user clicks a PR notification: the main window opens the PR Inbox.
pub const NOTIFICATION_CLICKED_EVENT: &str = "pr-inbox-notification-clicked";
/// Poll period in minutes (`0` = off); see `poller::poll_period`.
pub const POLL_MINUTES_KEY: &str = "pr_inbox.poll_minutes";

/// Cap on one inbox round across every account. The HTTP client timeouts bound
/// each request, but retries and paging over several accounts can still add up.
const INBOX_TIMEOUT: Duration = Duration::from_secs(120);

const INBOX_TIMEOUT_MESSAGE: &str = "Timed out fetching review requests from GitHub";

async fn with_deadline<T>(limit: Duration, fut: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(limit, fut)
        .await
        .unwrap_or_else(|_| Err(INBOX_TIMEOUT_MESSAGE.to_string()))
}

/// Who started a round: only the poller's notify.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Trigger {
    User,
    Poller,
}

/// The inbox shared by every window (managed in app setup).
#[derive(Default)]
pub struct PrInboxState {
    /// Held for a whole round: one round at a time.
    refresh_lock: tokio::sync::Mutex<()>,
    cache: std::sync::Mutex<Option<CachedPrInbox>>,
    /// When the last round ended, and whether it failed (its error).
    last_round: std::sync::Mutex<Option<(Instant, Result<(), String>)>>,
    /// Wakes the poller after its period or the switch changed.
    wake: tokio::sync::Notify,
    etags: fetch::EtagStore,
}

impl PrInboxState {
    fn cached(&self) -> Option<CachedPrInbox> {
        self.cache.lock().ok()?.clone()
    }

    fn since_last_round(&self) -> Option<Duration> {
        self.last_round.lock().ok()?.as_ref().map(|(at, _)| at.elapsed())
    }

    fn record(&self, outcome: Result<(), String>) {
        if let Ok(mut last) = self.last_round.lock() {
            *last = Some((Instant::now(), outcome));
        }
    }

    /// The outcome of a round that ended after `called`, if one did.
    fn round_since(&self, called: Instant) -> Option<Result<CachedPrInbox, String>> {
        let outcome = match self.last_round.lock().ok()?.as_ref() {
            Some((at, outcome)) if *at >= called => outcome.clone(),
            _ => return None,
        };
        Some(match outcome {
            Ok(()) => Ok(self.cached()?),
            Err(e) => Err(e),
        })
    }
}

/// The one notification of a poller round.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Notice {
    /// Human PRs it is about.
    pub count: usize,
    pub title: String,
    pub body: String,
    /// The macOS "Open" button, in the app's language.
    pub open_label: String,
}

/// Where a round's results go: Tauri events and OS notifications; a recording
/// double in tests.
pub(crate) trait PrInboxEvents: Send + Sync {
    fn updated(&self, inbox: &CachedPrInbox);
    /// Fire and forget: a refused notification never fails the round.
    fn notify(&self, notice: Notice);
}

/// Wait for the OS to take the notification; a refusal (e.g. Linux without a
/// notification server) is only logged — the round already cached and broadcast.
async fn deliver(count: usize, shown: impl Future<Output = Result<(), String>>) -> Result<(), String> {
    let shown = shown.await;
    if let Err(error) = &shown {
        tracing::warn!(event = "pr_inbox_notify_failed", count, %error);
    }
    shown
}

pub(crate) struct AppEvents {
    pub app: AppHandle,
}

impl PrInboxEvents for AppEvents {
    fn updated(&self, inbox: &CachedPrInbox) {
        let _ = self.app.emit(UPDATED_EVENT, inbox);
    }

    fn notify(&self, notice: Notice) {
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            let shown = crate::commands::notifications::show_clickable_checked_labeled(
                app,
                notice.title,
                notice.body,
                "PR inbox notification",
                Some(notice.open_label),
                |app| {
                    let _ = app.emit(NOTIFICATION_CLICKED_EVENT, ());
                },
            );
            let _ = deliver(notice.count, shown).await;
        });
    }
}

/// Run one round (`fetch`), cache it and broadcast it, then record the seen
/// set; a `Trigger::Poller` round notifies the new human review requests.
/// A failed round leaves the cache as it was and returns the error.
pub(crate) async fn refresh<F, Fut>(
    state: &PrInboxState,
    events: &dyn PrInboxEvents,
    db: &Db,
    trigger: Trigger,
    fetch: F,
) -> Result<CachedPrInbox, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<PrInboxResult, String>>,
{
    let called = Instant::now();
    let _guard = match state.refresh_lock.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            let guard = state.refresh_lock.lock().await;
            // The round we waited on ended after this call began: take its outcome.
            if let Some(outcome) = state.round_since(called) {
                return outcome;
            }
            guard
        }
    };
    let result = match with_deadline(INBOX_TIMEOUT, fetch()).await {
        Ok(result) => result,
        Err(e) => {
            state.record(Err(e.clone()));
            return Err(e);
        }
    };
    let inbox = CachedPrInbox { result, fetched_at: chrono::Utc::now().to_rfc3339() };
    if let Ok(mut cache) = state.cache.lock() {
        *cache = Some(inbox.clone());
    }
    state.record(Ok(()));
    events.updated(&inbox);

    match seen::take_new(db, &inbox.result).await {
        Ok(new) if trigger == Trigger::Poller => {
            let lang = crate::runs::language_prompt::app_language(db).await;
            if let Some((title, body)) = notify::compose(&new, lang) {
                let count = new.iter().filter(|i| !i.author_is_bot).count();
                events.notify(Notice { count, title, body, open_label: notify::open_label(lang).to_string() });
            }
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(event = "pr_inbox_seen_failed", %error),
    }
    Ok(inbox)
}

/// The cache, or None before the first round, behind the PR Inbox switch.
async fn read_cache(db: &Db, state: &PrInboxState) -> Result<Option<CachedPrInbox>, String> {
    features::require(db, PR_INBOX_FEATURE).await?;
    Ok(state.cached())
}

/// The last finished round without calling GitHub; `null` = no round yet.
#[tauri::command]
pub async fn get_cached_pr_inbox(
    db: State<'_, Db>,
    state: State<'_, PrInboxState>,
) -> Result<Option<CachedPrInbox>, String> {
    read_cache(db.inner(), state.inner()).await
}

/// Run a round now (or join the one running) and broadcast it.
#[tauri::command]
pub async fn refresh_pr_inbox(
    app: AppHandle,
    db: State<'_, Db>,
    state: State<'_, PrInboxState>,
) -> Result<CachedPrInbox, String> {
    let (db, state) = (db.inner(), state.inner());
    user_refresh(state, &AppEvents { app }, db, || fetch::fetch_inbox(db, &state.etags)).await
}

/// A round the user (or a window) asked for, behind the PR Inbox switch: off
/// means no GitHub call at all.
async fn user_refresh<F, Fut>(state: &PrInboxState, events: &dyn PrInboxEvents, db: &Db, fetch: F) -> Result<CachedPrInbox, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<PrInboxResult, String>>,
{
    features::require(db, PR_INBOX_FEATURE).await?;
    refresh(state, events, db, Trigger::User, fetch).await
}

/// Whether a written setting changes what the poller waits for.
fn setting_wakes_poller(key: &str) -> bool {
    key == POLL_MINUTES_KEY
}

/// Whether a feature write flipped the PR Inbox switch.
fn switch_flipped(change: &Change<'_>) -> bool {
    features::effective(change.before, PR_INBOX_FEATURE) != features::effective(change.after, PR_INBOX_FEATURE)
}

fn wake_poller(app: &AppHandle) {
    if let Some(state) = app.try_state::<PrInboxState>() {
        state.wake.notify_one();
    }
}

/// `update_setting` hook: a new poll period applies at once.
pub fn on_setting_changed(app: &AppHandle, key: &str) {
    if setting_wakes_poller(key) {
        wake_poller(app);
    }
}

/// Feature hook: the poller re-reads the switch when it flips.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    if switch_flipped(change) {
        wake_poller(app);
    }
}

#[cfg(test)]
mod tests;
