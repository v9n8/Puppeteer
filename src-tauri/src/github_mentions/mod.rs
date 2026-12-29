//! GitHub Mentions: one backend-owned list of the issues / PRs / discussions
//! where another person `@`-mentioned one of the user's GitHub accounts in the
//! last 72 h, behind the opt-in switch `code_hosting.mentions`.
//!
//! Every round goes through [`refresh`]: single flight, a 120 s deadline, the
//! last result kept in memory and broadcast ([`UPDATED_EVENT`]) to every
//! window. The poller (`poller`) runs one every `pr_inbox.poll_minutes`. Mute,
//! open and Check with AI only re-apply the stored flags to the cached rows
//! (`store`), without a GitHub call. No OS notification: list and badge only.
//!
//! Not exposed to the phone controller: no action in `remote/handler.rs` reaches
//! these commands, and no remote path writes their settings keys.

mod fetch;
mod launch;
mod logic;
pub mod poller;
mod store;
mod types;

#[cfg(test)]
pub(crate) use logic::tests::row as test_row;
pub use store::MUTED_KEY;
pub use types::CachedMentions;
use types::{MentionCheck, MuteEntry};

use crate::db::Db;
use crate::features::{self, apply::Change};
use std::collections::HashSet;
use std::future::Future;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use types::MentionsResult;

/// The Mentions commands and poller are refused / idle while it is off.
pub const MENTIONS_FEATURE: &str = "code_hosting.mentions";
/// Broadcast to every window with a [`CachedMentions`] after each round or change.
pub const UPDATED_EVENT: &str = "github-mentions://updated";

/// Cap on one round across every account (same as the PR Inbox's).
const ROUND_TIMEOUT: Duration = Duration::from_secs(120);
const TIMEOUT_MESSAGE: &str = "Timed out fetching mentions from GitHub";
const NOT_FOUND: &str = "mention_not_found: This mention is no longer listed. Refresh the list.";

/// The Mentions list shared by every window (managed in app setup).
#[derive(Default)]
pub struct GithubMentionsState {
    /// Held for a whole round: one round at a time.
    refresh_lock: tokio::sync::Mutex<()>,
    cache: std::sync::Mutex<Option<CachedMentions>>,
    /// When the last round ended, and whether it failed (its error).
    last_round: std::sync::Mutex<Option<(Instant, Result<(), String>)>>,
    /// Wakes the poller after its period or the switch changed.
    wake: tokio::sync::Notify,
    memory: fetch::FetchMemory,
    /// Row keys whose Check with AI is starting.
    checking: std::sync::Mutex<HashSet<String>>,
}

impl GithubMentionsState {
    /// The last round's list, as last served.
    pub(crate) fn cached(&self) -> Option<CachedMentions> {
        self.cache.lock().ok()?.clone()
    }

    /// Time since the last round ended; None before the first one.
    pub(crate) fn since_last_round(&self) -> Option<Duration> {
        self.last_round.lock().ok()?.as_ref().map(|(at, _)| at.elapsed())
    }

    /// How long ago the last round ended, and its outcome.
    pub(crate) fn last_round(&self) -> Option<(Duration, Result<(), String>)> {
        self.last_round.lock().ok()?.as_ref().map(|(at, outcome)| (at.elapsed(), outcome.clone()))
    }

    /// The switch was turned on: the poller's next turn runs a round at once,
    /// even when one ran within the period before it was turned off.
    fn round_due_now(&self) {
        if let Ok(mut last) = self.last_round.lock() {
            *last = None;
        }
    }

    fn record(&self, outcome: Result<(), String>) {
        if let Ok(mut last) = self.last_round.lock() {
            *last = Some((Instant::now(), outcome));
        }
    }

    /// The outcome of a round that ended after `called`, if one did.
    fn round_since(&self, called: Instant) -> Option<Result<CachedMentions, String>> {
        let outcome = match self.last_round.lock().ok()?.as_ref() {
            Some((at, outcome)) if *at >= called => outcome.clone(),
            _ => return None,
        };
        Some(match outcome {
            Ok(()) => Ok(self.cached()?),
            Err(e) => Err(e),
        })
    }

    /// Keep `served` unless a newer round replaced the cache meanwhile; whether it was kept.
    fn keep(&self, served: &CachedMentions, round: bool) -> bool {
        let Ok(mut cache) = self.cache.lock() else { return false };
        let kept = round || cache.as_ref().is_some_and(|c| c.fetched_at == served.fetched_at);
        if kept {
            *cache = Some(served.clone());
        }
        kept
    }
}

/// Where the list goes: a Tauri event; a recording double in tests. There is
/// no notify: a round never shows an OS notification.
pub(crate) trait MentionsEvents: Send + Sync {
    fn updated(&self, cached: &CachedMentions);
}

pub(crate) struct AppEvents {
    pub app: AppHandle,
}

impl MentionsEvents for AppEvents {
    fn updated(&self, cached: &CachedMentions) {
        let _ = self.app.emit(UPDATED_EVENT, cached);
    }
}

/// `result` with the stored flags applied, as the screen gets it.
async fn served(db: &Db, result: MentionsResult, fetched_at: String) -> Result<CachedMentions, String> {
    let MentionsResult { mut rows, errors } = result;
    let muted = store::decorate(db, &mut rows).await?;
    Ok(CachedMentions { rows, errors, muted, fetched_at })
}

/// Run one round (or join the one running) within `limit`, then cache and
/// broadcast it. A failed or late round leaves the last list as it was.
async fn refresh_within<F, Fut>(
    state: &GithubMentionsState,
    events: &dyn MentionsEvents,
    db: &Db,
    limit: Duration,
    fetch: F,
) -> Result<CachedMentions, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<MentionsResult, String>>,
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
    let outcome = async {
        let result = tokio::time::timeout(limit, fetch()).await.unwrap_or_else(|_| Err(TIMEOUT_MESSAGE.to_string()))?;
        let generation = store::generation();
        let cached = served(db, result, chrono::Utc::now().to_rfc3339()).await?;
        state.keep(&cached, true);
        // A mute / open / link saved while this round decorated: show it too.
        let cached = match store::generation() == generation {
            true => cached,
            false => redecorate(state, db).await?.unwrap_or(cached),
        };
        events.updated(&cached);
        Ok::<_, String>(cached)
    }
    .await;
    if let Err(error) = &outcome {
        tracing::warn!(event = "github_mentions_round_failed", %error);
    }
    state.record(outcome.as_ref().map(|_| ()).map_err(String::clone));
    outcome
}

pub(crate) async fn refresh<F, Fut>(
    state: &GithubMentionsState,
    events: &dyn MentionsEvents,
    db: &Db,
    fetch: F,
) -> Result<CachedMentions, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<MentionsResult, String>>,
{
    refresh_within(state, events, db, ROUND_TIMEOUT, fetch).await
}

/// The cache with the stored flags applied again (a deleted run unlinks, a mute
/// hides); None before the first round. No GitHub call.
async fn redecorate(state: &GithubMentionsState, db: &Db) -> Result<Option<CachedMentions>, String> {
    let Some(cached) = state.cached() else { return Ok(None) };
    let CachedMentions { rows, errors, fetched_at, .. } = cached;
    let again = served(db, MentionsResult { rows, errors }, fetched_at).await?;
    if state.keep(&again, false) {
        return Ok(Some(again));
    }
    // A round replaced the cache meanwhile, decorated before this change (a
    // mute): decorate the new one too, or the screen shows it only next round.
    let Some(CachedMentions { rows, errors, fetched_at, .. }) = state.cached() else { return Ok(Some(again)) };
    let newer = served(db, MentionsResult { rows, errors }, fetched_at).await?;
    state.keep(&newer, false);
    Ok(Some(newer))
}

/// After a mute / open / link: the cache served again to every window. Before
/// the first round only the muted list is known (`fetched_at` empty).
async fn rebroadcast(state: &GithubMentionsState, events: &dyn MentionsEvents, db: &Db) -> Result<CachedMentions, String> {
    match redecorate(state, db).await? {
        Some(cached) => {
            events.updated(&cached);
            Ok(cached)
        }
        None => Ok(CachedMentions { rows: Vec::new(), errors: Vec::new(), muted: store::muted(db).await, fetched_at: String::new() }),
    }
}

/// How the app reaches GitHub: the Keychain and the real client (`fetch_one` calls both on the
/// blocking pool).
fn app_access() -> fetch::Access<fn(&str) -> bool, fn(&str) -> Result<octocrab::Octocrab, String>> {
    fetch::Access {
        has_pat: crate::secrets::has_account_pat,
        client_for: |id| crate::github::client_for_account(id).map_err(|e| e.to_string()),
    }
}

/// A round against the real GitHub, as the app runs it.
async fn fetch_now(db: &Db, state: &GithubMentionsState) -> Result<MentionsResult, String> {
    fetch::fetch_mentions(db, &state.memory, chrono::Utc::now(), app_access()).await
}

/// One round now, or the one running (single flight, 120 s deadline), broadcast
/// to every window. Used by the refresh command and the poller; the caller checks
/// the switch.
pub(crate) async fn app_round(app: &AppHandle, db: &Db) -> Result<CachedMentions, String> {
    let state = app.try_state::<GithubMentionsState>().ok_or("Mentions are not ready yet")?;
    let state = state.inner();
    refresh(state, &AppEvents { app: app.clone() }, db, || fetch_now(db, state)).await
}

pub(crate) async fn read_cache(db: &Db, state: &GithubMentionsState) -> Result<Option<CachedMentions>, String> {
    features::require(db, MENTIONS_FEATURE).await?;
    redecorate(state, db).await
}

async fn mute(
    state: &GithubMentionsState,
    events: &dyn MentionsEvents,
    db: &Db,
    scope: &str,
    key: &str,
    label: &str,
) -> Result<CachedMentions, String> {
    features::require(db, MENTIONS_FEATURE).await?;
    let scope = logic::parse_mute(scope, key).ok_or("invalid_mention_key: Not a thread or repo of the list.")?;
    let at = chrono::Utc::now().to_rfc3339();
    store::mute(db, MuteEntry { scope, key: key.to_lowercase(), label: logic::mute_label(label), at }).await?;
    rebroadcast(state, events, db).await
}

async fn unmute(state: &GithubMentionsState, events: &dyn MentionsEvents, db: &Db, key: &str) -> Result<CachedMentions, String> {
    features::require(db, MENTIONS_FEATURE).await?;
    if key.len() > logic::MAX_KEY_BYTES {
        return Err("invalid_mention_key: Not a thread or repo of the list.".to_string());
    }
    store::unmute(db, key).await?;
    rebroadcast(state, events, db).await
}

async fn mark_opened(state: &GithubMentionsState, events: &dyn MentionsEvents, db: &Db, key: &str) -> Result<CachedMentions, String> {
    features::require(db, MENTIONS_FEATURE).await?;
    let row = state.cached().and_then(|c| c.rows.into_iter().find(|r| r.key == key)).ok_or(NOT_FOUND)?;
    store::mark_opened(db, &row.key, &row.marker).await?;
    rebroadcast(state, events, db).await
}

/// The last round without calling GitHub; `null` = no round yet.
#[tauri::command]
pub async fn get_cached_github_mentions(
    db: State<'_, Db>,
    state: State<'_, GithubMentionsState>,
) -> Result<Option<CachedMentions>, String> {
    read_cache(db.inner(), state.inner()).await
}

/// Run a round now (or join the one running) and broadcast it.
#[tauri::command]
pub async fn refresh_github_mentions(app: AppHandle, db: State<'_, Db>) -> Result<CachedMentions, String> {
    features::require(db.inner(), MENTIONS_FEATURE).await?;
    app_round(&app, db.inner()).await
}

/// Mute a thread (`scope = "thread"`, key = thread key) or a repo (`"repo"`, `repo:owner/repo`).
#[tauri::command]
pub async fn mute_github_mention(
    app: AppHandle,
    db: State<'_, Db>,
    state: State<'_, GithubMentionsState>,
    scope: String,
    key: String,
    label: String,
) -> Result<CachedMentions, String> {
    mute(state.inner(), &AppEvents { app }, db.inner(), &scope, &key, &label).await
}

#[tauri::command]
pub async fn unmute_github_mention(
    app: AppHandle,
    db: State<'_, Db>,
    state: State<'_, GithubMentionsState>,
    key: String,
) -> Result<CachedMentions, String> {
    unmute(state.inner(), &AppEvents { app }, db.inner(), &key).await
}

/// The row's current mention was opened ("Open on GitHub", "View session").
#[tauri::command]
pub async fn mark_github_mention_opened(
    app: AppHandle,
    db: State<'_, Db>,
    state: State<'_, GithubMentionsState>,
    key: String,
) -> Result<CachedMentions, String> {
    mark_opened(state.inner(), &AppEvents { app }, db.inner(), &key).await
}

/// "Check with AI" on a row: creates and links its run (or gives the linked
/// one); the screen then starts it with `goal`.
#[tauri::command]
pub async fn start_github_mention_check(
    app: AppHandle,
    db: State<'_, Db>,
    state: State<'_, GithubMentionsState>,
    key: String,
) -> Result<MentionCheck, String> {
    let (db, events) = (db.inner(), AppEvents { app: app.clone() });
    launch::check_with(state.inner(), &events, db, &key, |plan| launch::create_run(&app, db, plan)).await
}

/// Whether a written setting changes what the poller waits for.
fn setting_wakes_poller(key: &str) -> bool {
    key == crate::pr_inbox::POLL_MINUTES_KEY
}

fn wake_poller(app: &AppHandle) {
    if let Some(state) = app.try_state::<GithubMentionsState>() {
        state.wake.notify_one();
    }
}

/// `update_setting` hook: a new PR Inbox poll period applies at once.
pub fn on_setting_changed(app: &AppHandle, key: &str) {
    if setting_wakes_poller(key) {
        wake_poller(app);
    }
}

/// Whether the Mentions switch flipped; turned on, a round is due at once.
fn switch_changed(state: &GithubMentionsState, change: &Change<'_>) -> bool {
    let was = features::effective(change.before, MENTIONS_FEATURE);
    let is = features::effective(change.after, MENTIONS_FEATURE);
    if is && !was {
        state.round_due_now();
    }
    was != is
}

/// Feature hook: the poller re-reads the Mentions switch when it flips.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    if let Some(state) = app.try_state::<GithubMentionsState>() {
        if switch_changed(state.inner(), change) {
            state.wake.notify_one();
        }
    }
}

#[cfg(test)]
mod tests;
