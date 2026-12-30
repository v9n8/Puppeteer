//! Rewind on a fork (`runs::fork`): a fork's log starts with turns copied from
//! its source session S, whose `system`/`init` records name S, not the fork's
//! own session. A cut there cannot go on in the fork's session (its transcript
//! may not hold those turns any more, e.g. after a compact), so the rewind forks
//! S again at the cut: the log is cut and a new `_puppeteer_fork` record, made
//! by [`fork::analyze`] the way Fork makes it, takes the place of the rewind
//! record. The run then leaves its own session, so its next resume takes the
//! fork-start path. A cut at the fork's first own turn is re-forked too: going
//! back there in the fork's session would start it afresh and lose the copy.
//!
//! The fork boundary is the log's last fork record; older ones belong to an
//! ancestor. A cut in an ancestor's part finds no turn of S before it, so the
//! re-fork starts a new session, as does one at the log's first turn.

use std::io::{BufReader, Read};
use std::path::Path;

use serde_json::Value;

use super::fork::{self, ForkStart};
use super::rewind::{init_session, is_prompt, kind, open_log};
use crate::db::Db;

/// What one pass over the log tells about the fork, if the run is one.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ForkFacts {
    /// The last fork record: its offset and what it started.
    record: Option<(u64, ForkStart)>,
    /// The first prompt after that record: the fork's first own turn.
    first_own: Option<u64>,
    /// The last prompt before the cut.
    kept_prompt: Option<u64>,
    pub(super) prompts_after: u32,
    pub(super) inits_after: u32,
}

impl ForkFacts {
    /// Take in the record at byte `at`; `cut` is the cut's offset once found.
    pub(super) fn see(&mut self, at: u64, v: &Value, cut: Option<u64>) {
        let after = cut.is_some_and(|c| at >= c);
        if kind(v) == Some(fork::MARKER) {
            if let Ok(start) = serde_json::from_value(v.clone()) {
                self.record = Some((at, start));
                self.first_own = None;
            }
        } else if is_prompt(v) {
            if self.record.is_some() && self.first_own.is_none() {
                self.first_own = Some(at);
            }
            if after {
                self.prompts_after += 1;
            } else {
                self.kept_prompt = Some(at);
            }
        } else if after && init_session(v).is_some() {
            self.inits_after += 1;
        }
    }

    /// The prompt whose turn a re-fork at `cut` keeps through (None: no turn is
    /// kept); None when the cut lies in the fork's own turns, or the run is no fork.
    fn through(&self, cut: u64) -> Option<Option<u64>> {
        let (at, _) = self.record.as_ref()?;
        (cut < *at || self.first_own == Some(cut)).then_some(self.kept_prompt)
    }

    /// Whether going back to a new session (`new_session`) drops history the
    /// agent had: some prompt is kept before the cut, or the run is a fork.
    pub(super) fn loses_history(&self, new_session: bool) -> bool {
        new_session && (self.kept_prompt.is_some() || self.record.is_some())
    }
}

/// The record a rewind to `cut` writes instead of its own: the source session
/// forked again through the last kept turn. None when the cut is not re-forked.
pub(super) fn start(path: &Path, engine: &str, facts: &ForkFacts, cut: u64) -> std::io::Result<Option<ForkStart>> {
    if !matches!(engine, "claude" | "codex") {
        return Ok(None);
    }
    let (Some(through), Some((_, old))) = (facts.through(cut), facts.record.as_ref()) else {
        return Ok(None);
    };
    let (Some(kept), Some(source)) = (through, old.session_id.as_deref()) else {
        return Ok(Some(ForkStart::default()));
    };
    // Only the kept part is read again: what follows the cut is going.
    let file = open_log(path, std::fs::OpenOptions::new().read(true))?;
    let cut_at = fork::analyze(BufReader::new(file.take(cut)), engine, Some(source), Some(kept))?;
    let mut start = cut_at.map(|c| c.start).unwrap_or_default();
    if start.session_id.is_some() {
        start.transcript_path = old.transcript_path.clone();
    }
    Ok(Some(start))
}

/// Cut the log at `offset` and record the re-fork its next resume applies.
/// No `_puppeteer_rewind` record goes with it: one after the fork record would
/// win over it at resume (`fork::rewound_after`).
pub(super) fn cut_log(path: &Path, offset: u64, start: &ForkStart, turn: i64) -> Result<(), String> {
    let mut record = serde_json::to_value(start).map_err(|e| e.to_string())?;
    record["type"] = Value::from(fork::MARKER);
    record["turn"] = Value::from(turn);
    record["at"] = Value::from(chrono::Utc::now().to_rfc3339());
    super::rewind::replace_tail(path, offset, &record)
}

/// The run leaves its own session after a re-fork: the next resume starts from
/// the fork record, like a fork not started yet. The session and the earlier
/// files of its chain are tombstoned, else the transcript watcher, finding no run
/// for them, would import them as new session cards. A failure only leaves the
/// session linked: the pending fork record still wins at resume ([`resume_source`]).
pub(super) async fn leave_session(db: &Db, run_id: &str, project_id: &str, engine: &str, session: Option<&str>) {
    if let Err(e) = leave(db, run_id, project_id, engine, session).await {
        tracing::warn!(event = "run_refork_session_failed", run_id = %run_id, error = %e);
    }
}

async fn leave(db: &Db, run_id: &str, project_id: &str, engine: &str, session: Option<&str>) -> Result<(), String> {
    // No Claude sync between the unlink and the tombstones, as for a delete.
    let _walks = crate::commands::session_continuation::purge_guard().await;
    let links = match session {
        Some(_) => crate::commands::transcript_chain::links(db, run_id).await?,
        None => Vec::new(),
    };
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().to_rfc3339();
    for sid in session.into_iter().chain(links.iter().map(|l| l.session_id.as_str())) {
        sqlx::query(
            "INSERT OR IGNORE INTO deleted_sessions (project_id, session_id, engine, deleted_at) VALUES (?, ?, ?, ?)",
        )
        .bind(project_id)
        .bind(sid)
        .bind(engine)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    if session.is_some() {
        sqlx::query("DELETE FROM run_transcript_chain WHERE run_id = ?")
            .bind(run_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    sqlx::query("UPDATE runs SET session_id = NULL, transcript_path = NULL, transcript_synced_size = NULL WHERE id = ?")
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())
}

/// The session a resume goes on from, and its transcript: a pending fork
/// record that names a session wins over the run's own pair. After a re-fork the
/// run's columns are cleared, but a warm process closing late can still write
/// its old transcript back, and S must not be resumed from that file.
pub fn resume_source(
    session_id: Option<String>,
    transcript_path: Option<String>,
    fork: Option<&ForkStart>,
) -> (Option<String>, Option<String>) {
    match fork.filter(|f| f.session_id.is_some()) {
        Some(f) => (f.session_id.clone(), f.transcript_path.clone()),
        None => (session_id, transcript_path),
    }
}
