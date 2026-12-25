//! The Telegram arm of a job and the rules that differ from Slack: a Telegram
//! thread has nothing to fetch, so a job uses the thread its import handed over
//! (`SlackCtx.imports`); never a network call.
//!
//! An import clears the row's `fetched_at`; a job sets it again in the
//! transaction that stores the newest handed-over thread (`upsert_messages`),
//! so a restart or a failed translation after that keeps it. With no payload,
//! `fetched_at` tells
//! "the newest import is stored" (a re-run whose payload an earlier run used,
//! a restored backup: translate only) from "an import was lost" (restart before
//! the job took it, a run that failed after taking it: `reimport_required`).
//! Refresh asks for the file again; re-translate runs a translate-only pass.

use super::REIMPORT_REQUIRED;
use crate::slack_threads::fetched::{FetchedThread, LateSteps};
use crate::slack_threads::files::Downloader;
use crate::slack_threads::job::{coded, Fail, Job};
use crate::slack_threads::store::SlackThreadSummary;
use crate::slack_threads::{CodedError, JobMode};
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;

/// SQL over a `slack_threads` row: its newest import is stored (messages, and
/// `fetched_at` set when they were stored).
pub(in crate::slack_threads) const STORED: &str = "(fetched_at IS NOT NULL AND \
     EXISTS(SELECT 1 FROM slack_messages m WHERE m.thread_id = slack_threads.id))";

/// The job stored the newest import unless a newer one was handed over while it
/// ran (that one's re-run sets `fetched_at`).
pub(in crate::slack_threads) fn stored_newest(job: &Job<'_>) -> bool {
    !job.ctx.imports.has(&job.id)
}

fn reimport_required() -> CodedError {
    CodedError::new(REIMPORT_REQUIRED, "import the Telegram export again to update this thread")
}

/// The thread the import handed over for this job, else (a bot-fed row) the
/// bot's buffer; `None` when there is none but the newest import is stored, or
/// no bot watches a bot-fed row's chat any more (nothing new: translate only).
pub(in crate::slack_threads) async fn fetch(
    job: &mut Job<'_>,
) -> Result<Option<(FetchedThread, Box<dyn LateSteps>)>, Fail> {
    type Row = (Option<String>, Option<String>, Option<String>, bool);
    let (bot_url, channel_id, thread_ts, stored): Row =
        sqlx::query_as(&format!("SELECT thread_url, channel_id, thread_ts, {STORED} FROM slack_threads WHERE id = ? AND deleted_at IS NULL"))
            .bind(&job.id)
            .fetch_optional(job.db())
            .await?
            .ok_or(Fail::Deleted)?;
    if let Some(mut fetched) = job.ctx.imports.take(&job.id) {
        // A file imported into a bot-fed thread keeps it bot-fed.
        if let Some(url) = bot_url {
            fetched.link.canonical_url = url;
            fetched.link.host = "t.me".into();
        }
        return Ok(Some((fetched, Box::new(ImportSteps))));
    }
    if bot_url.is_some() {
        let key = channel_id.as_deref().zip(thread_ts.as_deref());
        let found = match key {
            Some((ch, ts)) => super::bot_threads::from_buffer(job.db(), &job.id, ch, ts).await?,
            None => None,
        };
        return match found {
            Some(fetched) => Ok(Some((fetched, Box::new(ImportSteps)))),
            None => {
                job.warn(super::TELEGRAM_NOT_WATCHED);
                Ok(None)
            }
        };
    }
    if stored {
        Ok(None)
    } else {
        Err(coded(REIMPORT_REQUIRED, reimport_required().detail))
    }
}

/// A refresh of a thread with nothing to fetch asks for the file again (no
/// status change, nothing queued); a bot-fed one (`thread_url` set) reads the
/// bot's buffer.
pub fn refresh_gate(summary: &SlackThreadSummary) -> Result<(), CodedError> {
    match summary.source.as_str() {
        "telegram" if summary.thread_url.is_some() => Ok(()),
        "telegram" => Err(reimport_required()),
        _ => Ok(()),
    }
}

/// Mode of a `pending` row queued again after a restart: a Telegram row whose
/// newest import is stored ([`STORED`]) only finishes its translation; every
/// other row runs in full (a Telegram one then ends `reimport_required`).
pub fn resume_mode(source: &str, stored: bool) -> JobMode {
    if source == "telegram" && stored {
        JobMode::Translate
    } else {
        JobMode::Full
    }
}

/// Nothing is asked of Telegram after the messages are stored.
struct ImportSteps;

#[async_trait]
impl LateSteps for ImportSteps {
    fn downloader(&self) -> Arc<dyn Downloader> {
        Arc::new(NoDownloads)
    }
}

/// Media of an export are never downloaded or copied (placeholders only).
struct NoDownloads;

#[async_trait]
impl Downloader for NoDownloads {
    fn check_host(&self, _url: &str) -> Result<(), &'static str> {
        Err("Telegram files are not downloaded")
    }

    async fn get(&self, _url: &str) -> Result<reqwest::Response, String> {
        Err("Telegram files are not downloaded".into())
    }

    fn idle_timeout(&self) -> Duration {
        Duration::from_secs(1)
    }
}
