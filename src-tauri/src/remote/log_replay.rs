//! Replays a run to an open Controller when the host rewrote its log outside
//! a live drain (RT-82): a mirrored CLI turn, an appended context reading, the
//! transcript tail at exit, conductor cards (`runs::log_changed`). The Controller
//! applies an unsolicited `history` stream like a reconnect's: the transcript is
//! rebuilt once, with no new frame or action.
//!
//! The forward loop only hands the run id over; a worker task of its own
//! coalesces the changes and does the reading, so a 2 MB replay never holds the
//! live stream of other runs up (no bus lag, no `stream_gap`).

use crate::db::Db;
use crate::remote::forwarder::{replay_history, send_run_list, ForwardScope, SeqCounter};
use crate::remote::outbound::OutboundTx;
use crate::remote::room_session::RoomSession;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Lets back-to-back announces (a sync, then its window line; the rebuild at a
/// run's exit) share one replay.
pub(crate) const SETTLE: Duration = Duration::from_millis(300);
/// At most one fire, so one replay per run and one run list, per this gap.
pub(crate) const MIN_GAP: Duration = Duration::from_secs(2);

/// One replay at a time, from its read to its last batch: the Controller
/// buffers one history stream per run, so two at once would interleave their
/// batches or land the older one last.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) async fn replay_turn() -> tokio::sync::MutexGuard<'static, ()> {
    TURN.lock().await
}

/// Which runs changed, and when they may be replayed. No clock inside: the
/// caller passes the time, so the timing is tested without waiting.
#[derive(Default)]
pub(crate) struct Coalescer {
    dirty: BTreeSet<String>,
    first: Option<Instant>,
    last_fire: Option<Instant>,
}

impl Coalescer {
    /// `at`: when the change was announced, not when the worker got to it.
    pub(crate) fn note(&mut self, run_id: String, at: Instant) {
        self.first = Some(self.first.map_or(at, |first| first.min(at)));
        self.dirty.insert(run_id);
    }

    /// When the noted runs are due: a settle after the first change, and never
    /// sooner than a gap after the last fire. `None` with nothing noted.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        let settled = self.first? + SETTLE;
        Some(self.last_fire.map_or(settled, |fired| settled.max(fired + MIN_GAP)))
    }

    /// The due runs (none before the deadline).
    pub(crate) fn take(&mut self, now: Instant) -> Vec<String> {
        if self.deadline().is_none_or(|at| at > now) {
            return Vec::new();
        }
        self.first = None;
        std::mem::take(&mut self.dirty).into_iter().collect()
    }

    /// The fire's last frame is out: the gap counts from here, so a slow fire
    /// (waiting on another replay, reading a big log) still leaves a full gap.
    pub(crate) fn fired(&mut self, now: Instant) {
        self.last_fire = Some(now);
    }

    /// Put taken runs back for the next gap (a congested link, a run mid-turn).
    pub(crate) fn defer(&mut self, runs: Vec<String>, now: Instant) {
        self.dirty.extend(runs);
        self.first.get_or_insert(now);
        self.last_fire = Some(now);
    }
}

/// Where a fire sends its frames.
struct Sink {
    session: RoomSession,
    room_id: String,
    out: OutboundTx,
    seq: Arc<SeqCounter>,
    db: Db,
    scope: ForwardScope,
}

/// The replay worker of one forward loop; it ends when this is dropped.
pub(crate) struct Replays {
    tx: mpsc::UnboundedSender<(String, Instant)>,
    task: JoinHandle<()>,
}

impl Replays {
    pub(crate) fn start(
        session: RoomSession,
        room_id: String,
        out: OutboundTx,
        seq: Arc<SeqCounter>,
        db: Db,
        scope: ForwardScope,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let sink = Sink { session, room_id, out, seq, db, scope };
        Replays { tx, task: tokio::spawn(worker(sink, rx)) }
    }

    /// `run_id`'s log changed. Never waits, so the forward loop keeps reading.
    pub(crate) fn changed(&self, run_id: String) {
        let _ = self.tx.send((run_id, Instant::now()));
    }

    #[cfg(test)]
    fn abort_handle(&self) -> tokio::task::AbortHandle {
        self.task.abort_handle()
    }
}

impl Drop for Replays {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn worker(sink: Sink, mut rx: mpsc::UnboundedReceiver<(String, Instant)>) {
    let mut co = Coalescer::default();
    loop {
        let deadline = co.deadline();
        tokio::select! {
            changed = rx.recv() => match changed {
                Some((run_id, at)) => co.note(run_id, at),
                None => return,
            },
            _ = async {
                match deadline {
                    Some(at) => tokio::time::sleep_until(at.into()).await,
                    None => std::future::pending::<()>().await,
                }
            } => fire(&sink, &mut co).await,
        }
    }
}

/// Replay every due run the Controller has open, then send one run list.
async fn fire(sink: &Sink, co: &mut Coalescer) {
    let now = Instant::now();
    let runs = co.take(now);
    if runs.is_empty() {
        return;
    }
    // History is never shed: on a link that is already behind it would pile up.
    if sink.out.congested() {
        tracing::debug!(event = "remote_log_replay_deferred", runs = runs.len());
        co.defer(runs, now);
        return;
    }
    let Sink { session, room_id, out, seq, db, scope } = sink;
    let (mut listed, mut busy) = (Vec::new(), Vec::new());
    for run_id in runs {
        // Same scope as the live transcript; a side chat stays on the computer.
        if !scope.streams(&run_id).await || crate::remote::side_scope::is_side_chat(db, &run_id).await {
            listed.push(run_id);
            continue;
        }
        // Mid-turn (a woken conductor, a drain-end rebuild before its status
        // settles): the live stream shows the turn, and a live frame sent after
        // this read but before the first batch would be lost (the Controller
        // holds live frames only from that batch on). Replayed once it ends.
        if is_running(db, &run_id).await {
            busy.push(run_id);
            continue;
        }
        if let Some(path) = crate::remote::handler::resolve_run_log(db, &run_id).await {
            let log = crate::remote::replay_live::live_log(&scope.registry, &run_id).await;
            let sent = replay_history(session, room_id, &run_id, &path, log, out, seq).await;
            tracing::debug!(event = "remote_log_replay", run_id = %run_id, lines = sent);
        }
        listed.push(run_id);
    }
    // A new mirrored session shows in the run browser; a legacy Controller
    // lists its one run, so only a change of that run is news to it.
    match scope.list_filter() {
        None if !listed.is_empty() => send_run_list(db, session, room_id, out, seq, None).await,
        Some(linked) if listed.iter().any(|r| r == linked) => {
            send_run_list(db, session, room_id, out, seq, Some(linked)).await;
        }
        _ => {}
    }
    co.fired(Instant::now());
    if !busy.is_empty() {
        tracing::debug!(event = "remote_log_replay_busy", runs = busy.len());
        co.defer(busy, Instant::now());
    }
}

/// Whether `run_id` is mid-turn (`runs.status`, as the sync and the readers
/// check it). A failed read is logged and counts as not running: replaying is
/// the normal path.
async fn is_running(db: &Db, run_id: &str) -> bool {
    let status = sqlx::query_scalar::<_, String>("SELECT status FROM runs WHERE id = ?").bind(run_id).fetch_optional(db).await;
    match status {
        Ok(status) => status.as_deref() == Some("running"),
        Err(e) => {
            tracing::debug!(event = "remote_log_replay_status_failed", run_id, error = %e);
            false
        }
    }
}

#[cfg(test)]
#[path = "log_replay_tests.rs"]
mod tests;
