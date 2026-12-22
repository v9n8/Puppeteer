//! My PRs: the open PRs the user's own GitHub accounts authored, grouped by
//! what they need (`classify`), for the PR Inbox's second tab.
//!
//! No poller, cache or switch of its own: every PR Inbox round (`super::refresh`)
//! also runs this part, with its own deadline, so a slow or failing My PRs
//! fetch never holds back the review list. A poller round shows one native
//! notification for new approvals, change requests and comments by people
//! (`seen`, `notify`); rounds the user or a window starts only record.

mod classify;
mod fetch;
mod notify;
mod seen;
mod types;

pub(super) use fetch::fetch_my_prs;
#[cfg(test)]
pub(crate) use seen::tests::{approval, mine, mine_round};
#[cfg(test)]
pub(crate) use seen::SEEN_KEY;
pub use types::{CachedMyPrs, MyPrsResult};

use super::{InboxTab, Notice, PrInboxEvents, Trigger};
use crate::db::Db;

/// Broadcast to every window with a [`CachedMyPrs`] after each round.
pub const UPDATED_EVENT: &str = "my-prs://updated";

pub(super) const TIMEOUT_MESSAGE: &str = "Timed out fetching your PRs from GitHub";

/// The last My PRs part (inside `PrInboxState`).
#[derive(Default)]
pub struct MyPrsState {
    cache: std::sync::Mutex<Option<CachedMyPrs>>,
}

impl MyPrsState {
    pub(super) fn cached(&self) -> Option<CachedMyPrs> {
        self.cache.lock().ok()?.clone()
    }
}

/// Cache and broadcast this part's outcome, then record the seen state; a
/// `Trigger::Poller` round notifies the new person events. A failure keeps
/// the last list (with the error) and writes no seen state, so the next good
/// round still finds the events of the outage.
pub(super) async fn finish(
    state: &MyPrsState,
    events: &dyn PrInboxEvents,
    db: &Db,
    trigger: Trigger,
    outcome: Result<MyPrsResult, String>,
) {
    let fetched_at = chrono::Utc::now().to_rfc3339();
    let fetched = outcome.is_ok();
    let mine = match outcome {
        Ok(result) => CachedMyPrs { result, fetched_at, error: None },
        Err(error) => {
            tracing::warn!(event = "my_prs_round_failed", %error);
            let result = state.cached().map(|last| last.result).unwrap_or_default();
            CachedMyPrs { result, fetched_at, error: Some(error) }
        }
    };
    if let Ok(mut cache) = state.cache.lock() {
        *cache = Some(mine.clone());
    }
    events.my_prs_updated(&mine);
    if !fetched {
        return;
    }
    match seen::take_new(db, &mine.result).await {
        Ok(new) if trigger == Trigger::Poller => {
            let lang = crate::runs::language_prompt::app_language(db).await;
            if let Some((title, body)) = notify::compose(&new, lang) {
                let open_label = super::notify::open_label(lang).to_string();
                events.notify(Notice { count: new.len(), title, body, open_label, target: InboxTab::Mine });
            }
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(event = "my_prs_seen_failed", %error),
    }
}
