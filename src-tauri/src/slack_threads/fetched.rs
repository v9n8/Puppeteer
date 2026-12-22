//! Source-neutral result of fetching a thread, and the steps a source performs
//! after the messages are stored. A source only builds a [`FetchedThread`];
//! the job (`job.rs` and its `job_*.rs` parts) is the only writer.

use super::files::{Downloader, RemoteFile};
use super::job::{Fail, Job};
use super::link::ThreadLink;
use super::store::SlackReaction;
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Numeric sort key of a message ts (`<secs>.<fraction>`).
pub(super) fn ts_key(ts: &str) -> (u64, u64) {
    let (a, b) = ts.split_once('.').unwrap_or((ts, "0"));
    (a.parse().unwrap_or(0), b.parse().unwrap_or(0))
}

/// One message, reduced to what we keep.
#[derive(Debug, Clone)]
pub(super) struct FetchedMessage {
    pub ts: String,
    pub user_id: Option<String>,
    pub bot_id: Option<String>,
    pub author_name: Option<String>,
    pub author_icon_url: Option<String>,
    pub subtype: Option<String>,
    /// Slack mrkdwn.
    pub text: String,
    pub edited_ts: Option<String>,
    pub reactions: Vec<SlackReaction>,
    pub files: Vec<RemoteFile>,
}

/// A user profile that came with the messages.
#[derive(Debug, Clone)]
pub(super) struct FetchedUser {
    pub user_id: String,
    pub display_name: Option<String>,
    pub real_name: Option<String>,
    pub avatar_url: Option<String>,
    pub is_bot: bool,
}

/// Everything known before the first write of messages. The account behind the
/// token and non-fatal warnings are not here: they must be kept even when the
/// fetch fails later, so a source hands them to `Job::save_identity` /
/// `Job::warn` at once.
#[derive(Debug)]
pub(super) struct FetchedThread {
    pub team_id: String,
    pub team_name: String,
    pub channel_name: Option<String>,
    /// Canonical link (the job already owns its key).
    pub link: ThreadLink,
    /// Oldest first, unique `ts`.
    pub messages: Vec<FetchedMessage>,
    /// Profiles that came with the messages, stored unless cached recently
    /// (see `users_always`). The rest is looked up by `LateSteps::fetch_users`.
    pub users: Vec<FetchedUser>,
    /// Store `users` even when cached recently (they cost no request).
    pub users_always: bool,
    /// False when the source is known to refuse file downloads.
    pub files_ok: bool,
    /// More messages exist than were fetched: stored messages that are not in
    /// this fetch are kept.
    pub truncated: bool,
    /// The source only sees part of the thread (an export, a bot's buffer):
    /// stored messages that are not in this fetch are kept, without the
    /// `truncated` warning.
    pub keep_missing: bool,
}

impl FetchedThread {
    /// Stored messages and files missing from this fetch stay.
    pub fn keeps_unseen(&self) -> bool {
        self.truncated || self.keep_missing
    }

    /// The thread's files, each once, in message order.
    pub fn unique_files(&self) -> Vec<RemoteFile> {
        let mut seen = HashSet::new();
        self.messages
            .iter()
            .flat_map(|m| &m.files)
            .filter(|f| seen.insert(f.slack_file_id.as_str()))
            .cloned()
            .collect()
    }
}

/// What is left to ask the source once the messages are stored.
#[async_trait]
pub(super) trait LateSteps: Send + Sync {
    /// Look up `ids` (authors and mentions without a recent profile) and store
    /// each one with `Job::save_user`.
    async fn fetch_users(&self, _job: &mut Job<'_>, _ids: &[String]) -> Result<(), Fail> {
        Ok(())
    }

    /// Whether `fetch_channels` can find anything.
    fn can_fetch_channels(&self) -> bool {
        false
    }

    /// Look up the names of channels mentioned without a label and store each
    /// one with `Job::save_channel`.
    async fn fetch_channels(&self, _job: &mut Job<'_>, _ids: &[String]) -> Result<(), Fail> {
        Ok(())
    }

    fn downloader(&self) -> Arc<dyn Downloader>;
}

/// Threads a source handed over for the next job of a row (an import has no
/// remote to fetch from). Kept in memory only: a restart loses them, and the
/// job then asks for the file again.
#[derive(Clone, Default)]
pub struct ImportInbox(Arc<Mutex<HashMap<String, FetchedThread>>>);

impl ImportInbox {
    /// Replace what waits for `id`.
    pub(super) fn put(&self, id: &str, fetched: FetchedThread) {
        if let Ok(mut m) = self.0.lock() {
            m.insert(id.to_string(), fetched);
        }
    }

    pub(super) fn take(&self, id: &str) -> Option<FetchedThread> {
        self.0.lock().ok()?.remove(id)
    }

    pub(super) fn has(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|m| m.contains_key(id))
    }

    /// Forget the threads of deleted rows.
    pub fn drop_ids(&self, ids: &[String]) {
        if let Ok(mut m) = self.0.lock() {
            for id in ids {
                m.remove(id);
            }
        }
    }
}
