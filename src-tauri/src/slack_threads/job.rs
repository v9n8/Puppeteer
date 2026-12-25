//! One fetch + translate job for a thread (SRS §6, §7.3, §8):
//! `pending → fetching → translating → ready | error`. A thread with
//! translation off skips `translating`; a translate-only job
//! ([`JobMode`]) skips `fetching`.
//!
//! Every DB write checks `rows_affected`: a thread deleted mid-way stops the
//! job (and its dir is removed again in case a download re-created it).

use super::fetched::LateSteps;
use super::job_translate::JobMode;
use super::files;
use super::link::ThreadLink;
use super::store::{self, DEFAULT_TITLE};
use super::{CodedError, SlackCtx, SlackThreadProgress};
use std::collections::BTreeSet;

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEnd {
    /// The row is gone (deleted, or merged into another row).
    Deleted,
    /// This row was a duplicate and was merged into `0`, which should run.
    MergedInto(String),
    Finished {
        ready: bool,
        title: String,
    },
}

pub(super) enum Fail {
    Deleted,
    Merged(String),
    Error(CodedError),
}

impl From<CodedError> for Fail {
    fn from(e: CodedError) -> Self {
        Fail::Error(e)
    }
}

impl From<sqlx::Error> for Fail {
    fn from(e: sqlx::Error) -> Self {
        Fail::Error(store::internal(e))
    }
}

pub(super) fn coded(code: &str, detail: impl Into<String>) -> Fail {
    Fail::Error(CodedError::new(code, detail))
}

/// One running job; its `impl` blocks live in `job.rs`, `job_store.rs` and
/// `job_translate.rs`.
pub(super) struct Job<'a> {
    pub(super) ctx: &'a SlackCtx,
    pub(super) id: String,
    pub(super) status: &'static str,
    pub(super) phase: &'static str,
    pub(super) warnings: BTreeSet<String>,
    /// `slack_threads.translate`, read once at the job's start.
    pub(super) translate_on: bool,
}

/// The full job (fetch + translate) for `id`; the worker goes through [`run_job_mode`].
#[cfg(test)]
pub async fn run_job(ctx: &SlackCtx, id: &str) -> JobEnd {
    run_job_mode(ctx, id, JobMode::Full).await
}

/// Run the job for `id` in `mode` and record its end state: a translate-only mode
/// makes no source call.
pub async fn run_job_mode(ctx: &SlackCtx, id: &str, mode: JobMode) -> JobEnd {
    let mut job = Job {
        ctx,
        id: id.to_string(),
        status: "pending",
        phase: "queued",
        warnings: BTreeSet::new(),
        translate_on: true,
    };
    let result = match mode {
        JobMode::Full => job.run().await,
        JobMode::Translate | JobMode::RetryFailed => job.run_translate_only(mode).await,
    };
    match result {
        Ok(end) => end,
        Err(Fail::Deleted) => {
            // A row in the Trash keeps its files until a purge.
            if store::is_gone(&ctx.db, id).await {
                store::remove_thread_dir(&ctx.app_data, id);
            }
            JobEnd::Deleted
        }
        Err(Fail::Merged(other)) => JobEnd::MergedInto(other),
        Err(Fail::Error(e)) => job.fail(e).await,
    }
}

impl Job<'_> {
    pub(super) fn db(&self) -> &crate::db::Db {
        &self.ctx.db
    }

    pub(super) fn progress(&self, done: usize, total: Option<usize>) {
        self.ctx.emit_progress(SlackThreadProgress {
            id: self.id.clone(),
            status: self.status.to_string(),
            phase: self.phase.to_string(),
            done,
            total,
            error_code: None,
            error: None,
        });
    }

    pub(super) fn set_phase(&mut self, phase: &'static str) {
        self.phase = phase;
        self.progress(0, None);
    }

    pub(super) fn warn(&mut self, w: &str) {
        self.warnings.insert(w.to_string());
    }

    fn warnings_json(&self) -> String {
        serde_json::to_string(&self.warnings.iter().collect::<Vec<_>>())
            .unwrap_or_else(|_| "[]".into())
    }

    /// Persist a status transition and notify.
    pub(super) async fn set_status(
        &mut self,
        status: &'static str,
        phase: &'static str,
    ) -> Result<(), Fail> {
        let r = sqlx::query(
            "UPDATE slack_threads SET fetch_status = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(status)
        .bind(&self.id)
        .execute(self.db())
        .await?;
        if r.rows_affected() == 0 {
            return Err(Fail::Deleted);
        }
        self.status = status;
        self.phase = phase;
        self.ctx.emit_changed(&self.id, "updated");
        self.progress(0, None);
        Ok(())
    }

    async fn title(&self) -> String {
        sqlx::query_scalar("SELECT title FROM slack_threads WHERE id = ?")
            .bind(&self.id)
            .fetch_optional(self.db())
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| DEFAULT_TITLE.to_string())
    }

    /// Record a fatal error (data kept as is).
    async fn fail(&mut self, e: CodedError) -> JobEnd {
        let r = sqlx::query(
            "UPDATE slack_threads SET fetch_status = 'error', fetch_error_code = ?, \
             fetch_error = ?, warnings = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&e.code)
        .bind(&e.detail)
        .bind(self.warnings_json())
        .bind(&self.id)
        .execute(self.db())
        .await;
        if !matches!(r, Ok(ref r) if r.rows_affected() > 0) {
            if store::is_gone(self.db(), &self.id).await {
                store::remove_thread_dir(&self.ctx.app_data, &self.id);
            }
            return JobEnd::Deleted;
        }
        tracing::info!(event = "slack_thread_job_failed", id = %self.id, code = %e.code);
        self.status = "error";
        self.ctx.emit_changed(&self.id, "updated");
        self.ctx.emit_progress(SlackThreadProgress {
            id: self.id.clone(),
            status: "error".into(),
            phase: self.phase.to_string(),
            done: 0,
            total: None,
            error_code: Some(e.code.clone()),
            error: Some(e.detail.clone()),
        });
        JobEnd::Finished {
            ready: false,
            title: self.title().await,
        }
    }

    /// Make this row own `link`'s key. If another row already has it, the row
    /// with messages wins, else the most recently updated one (SRS §12); the
    /// other one is deleted.
    pub(super) async fn ensure_key(&mut self, link: &ThreadLink) -> Result<(), Fail> {
        let current: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT channel_id, thread_ts, thread_url FROM slack_threads \
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&self.id)
        .fetch_optional(self.db())
        .await?;
        let Some((ch, ts, url)) = current else {
            return Err(Fail::Deleted);
        };
        if ch.as_deref() == Some(link.channel_id.as_str())
            && ts.as_deref() == Some(link.thread_ts.as_str())
            && url.as_deref() == Some(link.canonical_url.as_str())
        {
            return Ok(());
        }
        if let Some(other) =
            store::find_by_key(self.db(), &link.channel_id, &link.thread_ts, Some(&self.id)).await?
        {
            let mine = updated_at(self.db(), &self.id).await?;
            let theirs = updated_at(self.db(), &other).await?;
            let mine_has = has_messages(self.db(), &self.id).await?;
            let theirs_has = has_messages(self.db(), &other).await?;
            if keeps_other(mine_has, theirs_has, &mine, &self.id, &theirs, &other) {
                super::run_links::move_links(self.db(), &self.id, &other).await?;
                store::delete(
                    self.db(),
                    &self.ctx.app_data,
                    std::slice::from_ref(&self.id),
                )
                .await?;
                self.ctx.emit_changed(&self.id, "deleted");
                tracing::info!(event = "slack_thread_merged", from = %self.id, into = %other);
                return Err(Fail::Merged(other));
            }
            super::run_links::move_links(self.db(), &other, &self.id).await?;
            store::delete(self.db(), &self.ctx.app_data, std::slice::from_ref(&other)).await?;
            self.ctx.emit_changed(&other, "deleted");
            tracing::info!(event = "slack_thread_merged", from = %other, into = %self.id);
        }
        let r = sqlx::query(
            "UPDATE slack_threads SET channel_id = ?, thread_ts = ?, thread_url = ?, \
             workspace_domain = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&link.channel_id)
        .bind(&link.thread_ts)
        .bind(&link.canonical_url)
        .bind(&link.host)
        .bind(&self.id)
        .execute(self.db())
        .await?;
        if r.rows_affected() == 0 {
            return Err(Fail::Deleted);
        }
        Ok(())
    }

    async fn run(&mut self) -> Result<JobEnd, Fail> {
        let row: Option<(Option<String>, i64, Option<String>, String, i64)> = sqlx::query_as(
            "SELECT thread_url, legacy, project_id, source, translate FROM slack_threads \
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&self.id)
        .fetch_optional(self.db())
        .await?;
        let (url, legacy, project_id, source, translate) = row.ok_or(Fail::Deleted)?;
        let legacy = legacy != 0;
        self.translate_on = translate != 0;
        self.set_status("fetching", "queued").await?;

        // The one place a new source plugs in: it returns a `FetchedThread`.
        let (fetched, late): (_, Box<dyn LateSteps>) = match source.as_str() {
            "slack" => {
                let (f, s) =
                    super::slack_fetch::fetch(self, url.as_deref(), legacy, project_id.as_deref())
                        .await?;
                (f, Box::new(s))
            }
            "discord" => super::discord::fetch::fetch(self, url.as_deref()).await?,
            "telegram" => match super::telegram::source::fetch(self).await? {
                Some(found) => found,
                None => return self.run_translate_only(JobMode::Translate).await,
            },
            other => {
                return Err(coded(
                    "source_unsupported",
                    format!("threads from {other} cannot be fetched yet"),
                ))
            }
        };
        if fetched.truncated {
            self.warn("truncated");
        }
        let remote_files = self.upsert_messages(&fetched, legacy, source == "telegram").await?;
        let n = fetched.messages.len();
        self.progress(n, Some(n));

        // 4/5/7. Users, mentioned channels, avatars.
        self.set_phase("users");
        self.sync_users(&fetched, late.as_ref()).await?;

        // 6. Files.
        self.set_phase("files");
        let ctx = self.ctx;
        let (id, status) = (self.id.clone(), self.status);
        let report = move |done: usize, total: usize| {
            ctx.emit_progress(SlackThreadProgress {
                id: id.clone(),
                status: status.to_string(),
                phase: "files".into(),
                done,
                total: Some(total),
                error_code: None,
                error: None,
            });
        };
        let sync = files::sync_files(
            self.ctx,
            &late.downloader(),
            &self.id,
            &remote_files,
            fetched.files_ok,
            &report,
        )
        .await?;
        if sync.deleted {
            return Err(Fail::Deleted);
        }
        for w in sync.warnings {
            self.warn(w);
        }
        self.ctx.emit_changed(&self.id, "updated");

        if self.translate_on {
            self.translate(JobMode::Full).await?;
        }
        let stored_newest = source != "telegram" || super::telegram::source::stored_newest(self);
        self.finish(stored_newest).await
    }

    /// Recompute title / transcript and mark the thread `ready`. `fetched`:
    /// this job fetched the source (a translate-only job keeps `fetched_at`).
    pub(super) async fn finish(&mut self, fetched: bool) -> Result<JobEnd, Fail> {
        self.refresh_derived().await?;
        let r = sqlx::query(
            "UPDATE slack_threads SET fetch_status = 'ready', fetch_error_code = NULL, \
             fetch_error = NULL, fetched_at = COALESCE(?, fetched_at), warnings = ? \
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(fetched.then(|| chrono::Utc::now().to_rfc3339()))
        .bind(self.warnings_json())
        .bind(&self.id)
        .execute(self.db())
        .await?;
        if r.rows_affected() == 0 {
            return Err(Fail::Deleted);
        }
        self.status = "ready";
        self.phase = "done";
        self.ctx.emit_changed(&self.id, "updated");
        self.progress(0, None);
        Ok(JobEnd::Finished {
            ready: true,
            title: self.title().await,
        })
    }
}

/// Merge rule for two rows of the same thread: the most recently updated row
/// is kept; on a tie the smaller id wins, so concurrent jobs on both rows
/// always agree on the survivor.
pub(crate) fn keep_other(mine: &str, my_id: &str, theirs: &str, their_id: &str) -> bool {
    (theirs, std::cmp::Reverse(their_id)) > (mine, std::cmp::Reverse(my_id))
}

/// [`keep_other`] behind one more rule: when exactly one of the two rows has
/// messages, that row is kept (a fetched thread never loses to an empty twin).
pub(crate) fn keeps_other(
    mine_has_msgs: bool,
    theirs_has_msgs: bool,
    mine: &str,
    my_id: &str,
    theirs: &str,
    their_id: &str,
) -> bool {
    if mine_has_msgs != theirs_has_msgs {
        return theirs_has_msgs;
    }
    keep_other(mine, my_id, theirs, their_id)
}

async fn has_messages(db: &crate::db::Db, id: &str) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slack_messages WHERE thread_id = ?")
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(n > 0)
}

async fn updated_at(db: &crate::db::Db, id: &str) -> Result<String, sqlx::Error> {
    Ok(
        sqlx::query_scalar::<_, String>("SELECT updated_at FROM slack_threads WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?
            .unwrap_or_default(),
    )
}
