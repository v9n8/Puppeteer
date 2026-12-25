//! The drain's side of a warm park (`runs::warm_idle`): the input held at a
//! qualifying `result`, the park itself, and its idle deadline.

use super::*;
use crate::runs::stdin_writer::SidecarInput;
use crate::runs::warm_idle;

pub(super) struct Warm {
    /// The input taken at a `result` that may park the process. The run's
    /// entry has none meanwhile, so a send is refused as after a close today.
    held: Option<SidecarInput>,
    /// When the current park closes for idleness.
    pub(super) deadline: Option<tokio::time::Instant>,
    token: u64,
    output_path: String,
}

impl Warm {
    pub(super) fn new(log_path: &Path) -> Self {
        Warm { held: None, deadline: None, token: 0, output_path: log_path.to_string_lossy().into_owned() }
    }

    /// At a closing `result`: keep the input when the turn may park the
    /// process, else drop it (today's close).
    pub(super) fn close_or_hold(&mut self, stdin: Option<SidecarInput>, engine: &str, v: &Value, stopping: bool, generation: u64) {
        let key = warm_idle::spawned_key(generation);
        if warm_idle::wants_park(engine, v, true, stopping, false, key.as_ref()) {
            self.held = stdin;
        }
    }

    pub(super) fn park_pending(&self) -> bool {
        self.held.is_some()
    }
}

/// After the `result` line went out: write the run `done`, move the process
/// out of the registry and announce the run's end, once. Any refusal drops
/// the held input, which closes the session as today.
#[allow(clippy::too_many_arguments)]
pub(super) async fn park(
    app: &AppHandle,
    run_id: &String,
    db_pool: &sqlx::SqlitePool,
    registry: &RunRegistry,
    generation: u64,
    log_buf: &Arc<TokioMutex<LogBuf>>,
    remote_bus: &Option<crate::remote::RemoteBus>,
    deltas: &mut delta_coalesce::DeltaStream,
    live: &mut crate::runs::live_records::LiveRecords,
    log_file: &mut crate::runs::log_flusher::LogFlusher,
    unresolved_error: bool,
    warm: &mut Warm,
) {
    let Some(stdin) = warm.held.take() else { return };
    if unresolved_error || !warm_idle::enabled(db_pool).await {
        return;
    }
    // The sync leaves the run alone from before it reads `done` until the
    // process' drain ends: the CLI's writes meanwhile are its own. Recorded now
    // too, since an app quit kills a parked process without a drain end.
    crate::commands::transcript_baseline::hold(run_id, generation);
    crate::commands::transcript_baseline::record(db_pool, run_id).await;
    // What an exit persists before its final write.
    deltas.flush();
    live.flush(app, run_id, log_buf, log_file, true).await;
    // Written while the entry is still registered, so no claim slips in.
    let write = crate::runs::final_write::FinalWrite {
        status: "done",
        finished_at: crate::conductor::turn_key::exit_stamp(run_id, "done"),
        output_path: warm.output_path.clone(),
        guard_at: chrono::Utc::now().to_rfc3339(),
        end_reason: None,
    };
    let written = crate::runs::final_write::first_try(db_pool, run_id, &write).await;
    if !written.is_some_and(|r| r.rows_affected() > 0) {
        return;
    }
    let Some(token) = warm_idle::park(registry, run_id, generation, stdin).await else { return };
    // Lets a waiting lease in right after `run:done` (`warm_idle::announced`).
    super::drain_tail::announce_end(app, db_pool, run_id, generation, remote_bus, "done", None, None).await;
    warm.token = token;
    warm.deadline = Some(tokio::time::Instant::now() + warm_idle::IDLE);
}

/// The park's idle deadline.
pub(super) fn on_idle(generation: u64, warm: &mut Warm) {
    warm.deadline = None;
    warm_idle::expire(generation, warm.token);
}

#[cfg(test)]
mod tests {
    /// The held delta batch goes out before the run's end is announced.
    #[test]
    fn deltas_flush_before_the_end_is_announced() {
        let src = include_str!("drain_warm.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        let park = &body[body.find("pub(super) async fn park(").unwrap()..];
        let flush = park.find("deltas.flush()").expect("park flushes the deltas");
        let announce = park.find("announce_end(").expect("park announces");
        assert!(flush < announce);
    }

    /// The run is held, with its transcript size recorded, before it reads `done`.
    #[test]
    fn the_run_is_held_and_recorded_before_it_is_written_done() {
        let src = include_str!("drain_warm.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        let park = &body[body.find("pub(super) async fn park(").unwrap()..];
        let hold = park.find("transcript_baseline::hold(").expect("park holds the run");
        let record = park.find("transcript_baseline::record(").expect("park records the baseline");
        let written = park.find("final_write::first_try(").expect("park writes done");
        assert!(hold < record && record < written);
    }
}
