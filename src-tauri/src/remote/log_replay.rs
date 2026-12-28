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
use crate::remote::forwarder::{seal_stream, send_run_list, ForwardScope, SeqCounter};
use crate::remote::handler::HandlerCtx;
use crate::remote::outbound::OutboundTx;
use crate::remote::protocol::StreamPayload;
use crate::remote::replay_live::{self, LiveLog};
use crate::remote::room_session::RoomSession;
use futures_util::FutureExt;
use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, MutexGuard};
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

pub(crate) async fn replay_turn() -> MutexGuard<'static, ()> {
    TURN.lock().await
}

/// Which runs changed, and when they may be replayed. No clock inside: the
/// caller passes the time, so the timing is tested without waiting.
#[derive(Default)]
pub(crate) struct Coalescer {
    dirty: BTreeSet<String>,
    first: Option<Instant>,
    last_fire: Option<Instant>,
    /// Runs that were mid-turn at a fire, waiting for their turn's end.
    busy: BTreeSet<String>,
}

impl Coalescer {
    /// `at`: when the change was announced, not when the worker got to it.
    pub(crate) fn note(&mut self, run_id: String, at: Instant) {
        self.first = Some(self.first.map_or(at, |first| first.min(at)));
        self.busy.remove(&run_id);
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

    /// Put taken runs back for the next gap (a congested link).
    pub(crate) fn defer(&mut self, runs: Vec<String>, now: Instant) {
        self.dirty.extend(runs);
        self.first.get_or_insert(now);
        self.last_fire = Some(now);
    }

    /// A run that was mid-turn at a fire: set aside, its status not read again
    /// until its turn ends ([`Self::ended`]), its log changes again, or the bus
    /// lags ([`Self::wake_parked`]).
    pub(crate) fn park(&mut self, run_id: String) {
        self.busy.insert(run_id);
    }

    /// `run_id`'s turn ended: a parked run is due once more; any other, nothing.
    pub(crate) fn ended(&mut self, run_id: &str, at: Instant) {
        if self.busy.remove(run_id) {
            self.note(run_id.to_string(), at);
        }
    }

    /// The bus dropped events (a lag): a parked run's `Done` may be among
    /// them, so every parked run is due again; one still mid-turn is parked again.
    pub(crate) fn wake_parked(&mut self, at: Instant) {
        for run_id in std::mem::take(&mut self.busy) {
            self.note(run_id, at);
        }
    }
}

/// What the forward loop tells the worker.
enum Change {
    Log(String),
    Ended(String),
    WakeParked,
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
    tx: mpsc::UnboundedSender<(Change, Instant)>,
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
        let _ = self.tx.send((Change::Log(run_id), Instant::now()));
    }

    /// `run_id`'s turn ended (its `Done`). Never waits, like [`Self::changed`].
    pub(crate) fn run_ended(&self, run_id: String) {
        let _ = self.tx.send((Change::Ended(run_id), Instant::now()));
    }

    /// The forward loop lagged: every parked run is due again. Never waits.
    pub(crate) fn wake_parked(&self) {
        let _ = self.tx.send((Change::WakeParked, Instant::now()));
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

async fn worker(sink: Sink, mut rx: mpsc::UnboundedReceiver<(Change, Instant)>) {
    let mut co = Coalescer::default();
    loop {
        let deadline = co.deadline();
        tokio::select! {
            changed = rx.recv() => match changed {
                Some((Change::Log(run_id), at)) => co.note(run_id, at),
                Some((Change::Ended(run_id), at)) => co.ended(&run_id, at),
                Some((Change::WakeParked, at)) => co.wake_parked(at),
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
    let (mut listed, mut busy) = (Vec::new(), 0usize);
    for run_id in runs {
        // Same scope as the live transcript; a side chat stays on the computer.
        if !scope.streams(&run_id).await || crate::remote::side_scope::is_side_chat(db, &run_id).await {
            listed.push(run_id);
            continue;
        }
        // The turn first, then the status: a turn that starts while this waits
        // for another replay would send live frames before our first batch, and
        // the Controller holds live frames only from that batch on. Mid-turn (a
        // woken conductor, a drain-end rebuild before its status settles), the
        // live stream shows the turn; the run is replayed once its `Done` comes,
        // or its log changes (a final write that lands late announces one).
        let turn = replay_turn().await;
        if is_running(db, &run_id).await {
            co.park(run_id);
            busy += 1;
            continue;
        }
        if let Some(path) = crate::remote::handler::resolve_run_log(db, &run_id).await {
            let log = replay_live::live_log(&scope.registry, &run_id).await;
            let (total, batches) = replay_live::replay_batches(path, log).await;
            // A turn that started during the read streamed live frames ahead
            // of our first batch, which the Controller would drop: set the run
            // aside, so its `Done` replays it whole.
            if is_running(db, &run_id).await {
                co.park(run_id);
                busy += 1;
                continue;
            }
            let sent = send_batches(&turn, session, room_id, &run_id, total, batches, out, seq);
            tracing::debug!(event = "remote_log_replay", run_id = %run_id, lines = sent);
        }
        drop(turn);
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
    if busy > 0 {
        tracing::debug!(event = "remote_log_replay_busy", runs = busy);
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

/// Reads and sends one replay of `run_id` under a turn its caller already
/// holds: [`spawn_replay`] and the test-only `forwarder::replay_history`. The
/// unsolicited replay ([`fire`]) reads and sends in two steps instead, so it
/// can read the status in between.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn replay_held(
    turn: &MutexGuard<'static, ()>,
    session: &RoomSession,
    room_id: &str,
    run_id: &str,
    log_path: &Path,
    log: LiveLog,
    out: &OutboundTx,
    seq: &SeqCounter,
) -> usize {
    let (total, batches) = replay_live::replay_batches(log_path.to_path_buf(), log).await;
    send_batches(turn, session, room_id, run_id, total, batches, out, seq)
}

/// Sends a read replay (`replay_live::replay_batches`) as one history stream,
/// under the turn its caller holds: `total` lines sent.
#[allow(clippy::too_many_arguments)]
fn send_batches(
    _turn: &MutexGuard<'static, ()>,
    session: &RoomSession,
    room_id: &str,
    run_id: &str,
    total: usize,
    batches: Vec<Vec<String>>,
    out: &OutboundTx,
    seq: &SeqCounter,
) -> usize {
    let mut chunks = batches.into_iter().peekable();
    if chunks.peek().is_none() {
        // No history — still signal completion so the Controller stops waiting.
        let payload = StreamPayload::History {
            run_id: run_id.to_string(),
            lines: Vec::new(),
            done: true,
        };
        if let Some(env) = seal_stream(session, room_id, &payload, seq.next()) {
            let _ = out.send(env);
        }
        return 0;
    }

    while let Some(chunk) = chunks.next() {
        let done = chunks.peek().is_none();
        let payload = StreamPayload::History {
            run_id: run_id.to_string(),
            lines: chunk,
            done,
        };
        if let Some(env) = seal_stream(session, room_id, &payload, seq.next()) {
            if out.send(env).is_err() {
                break;
            }
        }
    }
    total
}

/// The room a detached replay writes to. Plain clones, so a test builds one
/// without a [`HandlerCtx`] (which needs an `AppHandle`).
pub(crate) struct ReplayTo {
    pub(crate) session: RoomSession,
    pub(crate) room_id: String,
    pub(crate) out: OutboundTx,
    pub(crate) seq: Arc<SeqCounter>,
}

impl ReplayTo {
    pub(crate) fn of(ctx: &HandlerCtx) -> Self {
        ReplayTo { session: ctx.session.clone(), room_id: ctx.room_id.clone(), out: ctx.out.clone(), seq: ctx.seq.clone() }
    }
}

type Tail = Pin<Box<dyn Future<Output = ()> + Send>>;
type Then<C> = Box<dyn FnOnce(Arc<C>, usize) -> Tail + Send>;

/// What a detached replay answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplayKind {
    /// `open_run`: dropped at its turn when the run was closed since, or opened
    /// again further down the queue.
    OpenRun,
    /// `request_history`: always served (the reconnect gate, a backfill after
    /// `stream_gap`).
    History,
}

/// What the replay worker asks the room at a job's turn, not when it was
/// queued: a phone that switches runs fast queues opens it no longer shows.
pub(crate) trait ReplayRoom: Send + Sync + 'static {
    /// Whether the Controller still has `run_id` open (asked for an open only).
    fn subscribes(&self, run_id: &str) -> impl Future<Output = bool> + Send;
    /// The run's buffer now: a run that resumed while the job waited has a new one.
    fn live_log(&self, run_id: &str) -> impl Future<Output = LiveLog> + Send;
}

impl ReplayRoom for HandlerCtx {
    async fn subscribes(&self, run_id: &str) -> bool {
        self.subscriptions.lock().await.contains(run_id)
    }

    async fn live_log(&self, run_id: &str) -> LiveLog {
        replay_live::live_log(&self.registry, run_id).await
    }
}

/// One queued detached replay ([`spawn_replay`]).
struct Job<C> {
    to: ReplayTo,
    run_id: String,
    path: Option<PathBuf>,
    kind: ReplayKind,
    then: Then<C>,
}

/// A room's detached replays, served one at a time in the order they were
/// queued: a send on an unbounded channel never waits, so the command loop
/// queues them in its own order, which tasks spawned in a row and racing for
/// the turn do not keep. Its worker starts with the room's first replay and
/// ends with the room: its sender drops with it, and a replay still queued
/// finds the room gone.
pub(crate) struct ReplayQueue<C> {
    tx: OnceLock<mpsc::UnboundedSender<Job<C>>>,
    #[cfg(test)]
    worker: OnceLock<tokio::task::AbortHandle>,
}

impl<C> Default for ReplayQueue<C> {
    fn default() -> Self {
        ReplayQueue {
            tx: OnceLock::new(),
            #[cfg(test)]
            worker: OnceLock::new(),
        }
    }
}

#[cfg(test)]
impl<C> ReplayQueue<C> {
    fn worker(&self) -> tokio::task::AbortHandle {
        self.worker.get().expect("a replay was queued").clone()
    }
}

/// Replay `run_id` (when it has a log) on the room's replay worker, then run
/// `then(room, lines sent)` under the same turn. A command answered meanwhile
/// (an Allow on the phone) does not wait behind a 2 MB replay or another
/// replay's turn. A room's replays are served in the order queued, each with
/// what follows it (`plan_usage` has no run id, so the last open's must land
/// last). `queue` is `room`'s own. An open the room closed, or opened again
/// later in the queue, is dropped at its turn with its tail: the phone would
/// throw that replay away, after waiting for it on mobile data.
pub(crate) fn spawn_replay<C, F, Fut>(room: &Arc<C>, queue: &ReplayQueue<C>, to: ReplayTo, run_id: String, path: Option<PathBuf>, kind: ReplayKind, then: F)
where
    C: ReplayRoom,
    F: FnOnce(Arc<C>, usize) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let tx = queue.tx.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(serve(Arc::downgrade(room), rx));
        #[cfg(test)]
        let _ = queue.worker.set(task.abort_handle());
        drop(task);
        tx
    });
    let then: Then<C> = Box::new(move |room, sent| -> Tail { Box::pin(then(room, sent)) });
    if let Err(mpsc::error::SendError(job)) = tx.send(Job { to, run_id, path, kind, then }) {
        // Only when its worker is gone: the room is gone (and queues nothing
        // more) or the runtime is shutting down.
        tracing::debug!(event = "remote_log_replay_worker_gone", run_id = %job.run_id);
    }
}

/// Serves a room's queued replays. `room` is held weakly: its relay connection
/// outlives a kicked or dropped room and still takes frames, so a gone room
/// stops the worker instead.
async fn serve<C: ReplayRoom>(room: Weak<C>, mut rx: mpsc::UnboundedReceiver<Job<C>>) {
    // Jobs taken off the channel ahead of their turn, still in queue order. It
    // lives here, so a panic in one job's tail keeps the jobs behind it.
    let mut later = VecDeque::new();
    loop {
        let job = match later.pop_front() {
            Some(job) => job,
            None => match rx.recv().await {
                Some(job) => job,
                None => return,
            },
        };
        let run_id = job.run_id.clone();
        // As with a task per replay, a panic (in a tail) loses that replay
        // only, not the room's later ones; the turn is released on the way out.
        match AssertUnwindSafe(serve_one(&room, job, &mut rx, &mut later)).catch_unwind().await {
            Ok(true) => {}
            Ok(false) => return,
            Err(_) => tracing::warn!(event = "remote_log_replay_panicked", run_id = %run_id),
        }
    }
}

/// One replay under the turn, from its read to the end of its tail. `false`:
/// the room is gone.
async fn serve_one<C: ReplayRoom>(
    room: &Weak<C>,
    Job { to, run_id, path, kind, then }: Job<C>,
    rx: &mut mpsc::UnboundedReceiver<Job<C>>,
    later: &mut VecDeque<Job<C>>,
) -> bool {
    let turn = replay_turn().await;
    let Some(alive) = room.upgrade() else { return false };
    // What was queued while this job waited for the turn decides whether it
    // is still wanted.
    while let Ok(job) = rx.try_recv() {
        later.push_back(job);
    }
    let reopened = later.iter().any(|job| job.kind == ReplayKind::OpenRun && job.run_id == run_id);
    if let Some(reason) = stale(&*alive, kind, &run_id, reopened).await {
        tracing::debug!(event = "remote_log_replay_skipped", run_id = %run_id, reason);
        return true;
    }
    let log = match path {
        Some(_) => alive.live_log(&run_id).await,
        None => None,
    };
    // Not held through the read: a room dropped meanwhile runs no tail.
    drop(alive);
    let sent = match path {
        Some(path) => replay_held(&turn, &to.session, &to.room_id, &run_id, &path, log, &to.out, &to.seq).await,
        None => 0,
    };
    let Some(alive) = room.upgrade() else { return false };
    then(alive, sent).await;
    drop(turn);
    true
}

/// Why an open is no longer worth its replay at its turn: opened again further
/// down the queue (`reopened`: only the last one's tail must land last), or
/// closed since.
async fn stale(room: &impl ReplayRoom, kind: ReplayKind, run_id: &str, reopened: bool) -> Option<&'static str> {
    if kind == ReplayKind::History {
        return None;
    }
    if reopened {
        return Some("superseded");
    }
    if !room.subscribes(run_id).await {
        return Some("closed");
    }
    None
}

#[cfg(test)]
#[path = "log_replay_tests.rs"]
mod tests;
