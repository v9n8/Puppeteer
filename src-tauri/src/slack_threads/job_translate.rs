//! The translation step of a job, and the translate-only jobs (switching
//! translation on, "Retry failed translations"): messages go to
//! `SlackCtx.engine` (the shared `TranslateEngine`, whatever engine the
//! settings pick); results are written as they arrive.

use super::job::{coded, Fail, Job, JobEnd};
use super::CodedError;
use super::translate::{run_translation, MsgInput, MsgOutcome, MsgResult, Stop, TranslateSink};
use async_trait::async_trait;

/// What a queued job does. Two requests for one thread merge into the larger
/// one (`Full > Translate > RetryFailed`), so a full refresh is never lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JobMode {
    /// Translate only the messages whose translation failed; no source call.
    RetryFailed,
    /// Translate what is not translated yet (`pending` + `error`); no source call.
    Translate,
    /// Fetch the source, store, then translate.
    Full,
}

impl Job<'_> {
    /// `translating → ready | error` without calling the source. The fetch's
    /// warnings (`truncated`, …) and `fetched_at` are kept; `translate_partial`
    /// is decided again.
    pub(super) async fn run_translate_only(&mut self, mode: JobMode) -> Result<JobEnd, Fail> {
        type Row = (i64, String, String, Option<String>, Option<String>);
        let row: Option<Row> = sqlx::query_as(
            "SELECT translate, warnings, fetch_status, fetch_error_code, fetch_error \
             FROM slack_threads WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&self.id)
        .fetch_optional(self.db())
        .await?;
        let (translate, warnings, status, code, detail) = row.ok_or(Fail::Deleted)?;
        self.translate_on = translate != 0;
        let kept: Vec<String> = serde_json::from_str(&warnings).unwrap_or_default();
        for w in kept.iter().filter(|w| *w != "translate_partial") {
            self.warn(w);
        }
        // The last fetch failed (not the translation): the source was not fetched
        // again, so its error outlives this job.
        let fetch_error = code
            .filter(|c| status == "error" && *c != "translate_failed")
            .map(|c| CodedError::new(c, detail.unwrap_or_default()));
        let translated = if self.translate_on {
            self.translate(mode).await
        } else {
            Ok(())
        };
        if let Some(e) = fetch_error {
            if let Err(f @ (Fail::Deleted | Fail::Merged(_))) = translated {
                return Err(f);
            }
            self.refresh_derived().await?;
            return Err(Fail::Error(e));
        }
        translated?;
        self.finish(false).await
    }

    /// Translate what is not translated yet (`RetryFailed`: only the failed
    /// messages). All failed → `translate_failed` (the title / transcript are
    /// still derived from the originals); some failed → `translate_partial`.
    pub(super) async fn translate(&mut self, mode: JobMode) -> Result<(), Fail> {
        self.set_status("translating", "translate").await?;
        let statuses = match mode {
            JobMode::RetryFailed => "('error')",
            JobMode::Translate | JobMode::Full => "('pending', 'error')",
        };
        let inputs: Vec<MsgInput> = sqlx::query_as::<_, (String, i64, String)>(&format!(
            "SELECT ts, seq, text_raw FROM slack_messages WHERE thread_id = ? \
             AND translate_status IN {statuses} ORDER BY seq ASC"
        ))
        .bind(&self.id)
        .fetch_all(self.db())
        .await?
        .into_iter()
        .map(|(ts, seq, text_raw)| MsgInput { ts, seq, text_raw })
        .collect();
        let mut sink = DbSink { job: self };
        let summary = run_translation(self.ctx.engine.as_ref(), &mut sink, &inputs)
            .await
            .map_err(|Stop| Fail::Deleted)?;
        if summary.all_failed {
            // Originals stay searchable and the title is still derived.
            self.refresh_derived().await?;
            let detail: Option<String> = sqlx::query_scalar(
                "SELECT translate_error FROM slack_messages WHERE thread_id = ? \
                 AND translate_status = 'error' AND translate_error IS NOT NULL LIMIT 1",
            )
            .bind(&self.id)
            .fetch_optional(self.db())
            .await?
            .flatten();
            return Err(coded(
                "translate_failed",
                detail.unwrap_or_else(|| "translation failed".into()),
            ));
        }
        if summary.failed > 0 {
            self.warn("translate_partial");
        }
        Ok(())
    }
}

/// Writes translation results as they arrive.
struct DbSink<'a, 'b> {
    job: &'a Job<'b>,
}

#[async_trait]
impl TranslateSink for DbSink<'_, '_> {
    async fn progress(&mut self, done: usize, total: usize) {
        self.job.progress(done, Some(total));
    }

    async fn apply(&mut self, results: Vec<MsgResult>) -> Result<(), Stop> {
        for r in &results {
            let (vi, status, err) = match &r.outcome {
                MsgOutcome::Done(t) => (Some(t.as_str()), "done", None),
                MsgOutcome::Skipped(t) => (Some(t.as_str()), "skipped", None),
                MsgOutcome::Error(e) => (None, "error", Some(e.as_str())),
            };
            // A failed re-translation keeps the previous text_vi (edited text
            // already had it cleared by the upsert).
            sqlx::query(
                "UPDATE slack_messages SET text_vi = COALESCE(?1, text_vi), \
                 translate_status = ?2, translate_error = ?3 WHERE thread_id = ?4 AND ts = ?5",
            )
            .bind(vi)
            .bind(status)
            .bind(err)
            .bind(&self.job.id)
            .bind(&r.ts)
            .execute(self.job.db())
            .await
            .map_err(|_| Stop)?;
        }
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM slack_threads WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&self.job.id)
        .fetch_one(self.job.db())
        .await
        .map_err(|_| Stop)?;
        if exists == 0 {
            return Err(Stop);
        }
        self.job.ctx.emit_changed(&self.job.id, "updated");
        Ok(())
    }
}
