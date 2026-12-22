//! When a `session_wait` call returns (CO-01). Shared by the streaming path
//! (`mcp_http::session_wait_stream`) and the blocking fallback
//! (`tools::session_wait`) so the two cannot drift apart.
//!
//! By default the call returns as soon as ONE worker finishes: waiting for the
//! slowest worker left the conductor blind to a finished one for minutes, unable
//! to read its result and hand out the next piece of work.

use serde_json::Value;
use std::future::Future;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// Longest a wait sleeps without a status signal: catches a worker that stopped
/// without one (a row marked cancelled while nothing ran, a stale row repaired).
pub(crate) const SAFETY_POLL: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReturnOn {
    /// A worker that was running when the call began has finished.
    Any,
    /// Every worker is idle (the behaviour before CO-01).
    All,
}

/// The call's `return_on`: `"any"` (also when absent) or `"all"`.
pub(crate) fn return_on(args: &Value) -> Result<ReturnOn, String> {
    match args.get("return_on") {
        None | Some(Value::Null) => Ok(ReturnOn::Any),
        Some(v) => match v.as_str() {
            Some("any") => Ok(ReturnOn::Any),
            Some("all") => Ok(ReturnOn::All),
            _ => Err("`return_on` must be \"any\" or \"all\"".to_string()),
        },
    }
}

/// Why a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Settled,
    /// The ceiling was reached first; the result says `timed_out: true`.
    TimedOut,
}

/// Whether the wait ends on this snapshot. `running_at_start` is the `pending`
/// list of the call's first snapshot, `pending` the current one, `expired`
/// whether the ceiling has passed. A settled wait wins over an expired one, so
/// `timed_out` is only set when the call returns for lack of time.
pub(crate) fn verdict(
    return_on: ReturnOn,
    running_at_start: &[String],
    pending: &[String],
    expired: bool,
) -> Option<End> {
    let settled = match return_on {
        ReturnOn::All => pending.is_empty(),
        // Only a worker running when the call began counts. One that was idle
        // before would end every call at once, and a conductor waiting on a
        // group that has one would loop on `session_wait`.
        ReturnOn::Any => {
            running_at_start.is_empty() || running_at_start.iter().any(|id| !pending.contains(id))
        }
    };
    if settled {
        Some(End::Settled)
    } else if expired {
        Some(End::TimedOut)
    } else {
        None
    }
}

/// One wait in progress: remembers which workers were running at its first
/// snapshot and judges each snapshot with [`verdict`].
pub(crate) struct Watch {
    return_on: ReturnOn,
    running_at_start: Option<Vec<String>>,
}

impl Watch {
    pub(crate) fn new(return_on: ReturnOn) -> Self {
        Self { return_on, running_at_start: None }
    }

    pub(crate) fn check(&mut self, pending: &[String], expired: bool) -> Option<End> {
        let start = self.running_at_start.get_or_insert_with(|| pending.to_vec());
        verdict(self.return_on, start, pending, expired)
    }

    /// Workers running at the first snapshot that no longer are: those that
    /// finished while the call waited. One idle before the call is not among
    /// them: its report is not news, like it is no reason to return.
    pub(crate) fn finished(&self, pending: &[String]) -> Vec<String> {
        self.running_at_start
            .iter()
            .flatten()
            .filter(|id| !pending.contains(id))
            .cloned()
            .collect()
    }
}

/// What one [`next_step`] ended with.
pub(crate) enum Step<D> {
    /// The wait is over, on this snapshot (`done`, `pending`).
    End(End, D, Vec<String>),
    /// Time for a progress heartbeat; workers in `pending` still run.
    Heartbeat(Vec<String>),
}

/// How long to sleep before the next snapshot: until the deadline, the
/// heartbeat or the safety poll, whichever comes first.
fn next_nap(now: Instant, deadline: Instant, beat_at: Option<Instant>) -> Duration {
    let mut until = deadline.min(now + SAFETY_POLL);
    if let Some(beat_at) = beat_at {
        until = until.min(beat_at);
    }
    until.saturating_duration_since(now)
}

/// One step of a wait: snapshots until the wait ends or, with `heartbeat`, a
/// heartbeat is due that long after the step began. Between snapshots it
/// sleeps on the status signal (`ConductorState::status_notify`), so a worker
/// that ends is seen at once rather than at a fixed poll.
pub(crate) async fn next_step<D, F, Fut>(
    notify: &Notify,
    watch: &mut Watch,
    deadline: Instant,
    heartbeat: Option<Duration>,
    mut snapshot: F,
) -> Result<Step<D>, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(D, Vec<String>), String>>,
{
    let beat_at = heartbeat.map(|h| Instant::now() + h);
    loop {
        // Registered before the read: a signal fired while the snapshot runs
        // still ends the sleep below (`notify_waiters` stores no permit).
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let (done, pending) = snapshot().await?;
        let now = Instant::now();
        if let Some(end) = watch.check(&pending, now >= deadline) {
            return Ok(Step::End(end, done, pending));
        }
        if beat_at.is_some_and(|t| now >= t) {
            return Ok(Step::Heartbeat(pending));
        }
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(next_nap(now, deadline, beat_at)) => {}
        }
    }
}

/// The wait's result with the reports of the workers in `finished` (CO-12):
/// read and framed like an auto-resume nudge's, and counted as read like a
/// `session_read`. Without them the conductor's next call was a `session_read`
/// of each, one more model call over its whole context.
pub(crate) async fn with_reports(
    mut result: Value,
    state: &super::mcp_http::HttpState,
    conductor_run_id: &str,
    finished: &[String],
) -> Value {
    use tauri::Manager;
    if finished.is_empty() {
        return result;
    }
    let db = state.app.state::<crate::db::Db>().inner().clone();
    let registry = state.app.state::<crate::runs::RunRegistry>().inner().clone();
    let reports = super::nudge_reports::for_wait(&db, &registry, conductor_run_id, finished).await;
    if !reports.is_empty() {
        result["reports"] = Value::String(reports);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn any_returns_when_one_worker_finishes() {
        let start = ids(&["a", "b"]);
        assert_eq!(verdict(ReturnOn::Any, &start, &ids(&["a", "b"]), false), None);
        assert_eq!(verdict(ReturnOn::Any, &start, &ids(&["b"]), false), Some(End::Settled));
    }

    #[test]
    fn any_ignores_a_worker_idle_before_the_call() {
        // `c` was idle at the start: it is in `done`, but not a reason to return.
        let mut w = Watch::new(ReturnOn::Any);
        assert_eq!(w.check(&ids(&["a", "b"]), false), None);
        assert_eq!(w.check(&ids(&["a", "b"]), false), None);
        assert_eq!(w.check(&ids(&["a"]), false), Some(End::Settled));
    }

    #[test]
    fn any_returns_at_once_when_nothing_is_running() {
        let mut w = Watch::new(ReturnOn::Any);
        assert_eq!(w.check(&[], false), Some(End::Settled));
        assert_eq!(verdict(ReturnOn::Any, &[], &[], false), Some(End::Settled));
    }

    #[test]
    fn all_waits_for_every_worker() {
        let mut w = Watch::new(ReturnOn::All);
        assert_eq!(w.check(&ids(&["a", "b"]), false), None);
        assert_eq!(w.check(&ids(&["b"]), false), None);
        assert_eq!(w.check(&[], false), Some(End::Settled));
        let mut idle = Watch::new(ReturnOn::All);
        assert_eq!(idle.check(&[], false), Some(End::Settled));
    }

    #[test]
    fn the_ceiling_ends_the_wait_as_timed_out_unless_it_settled() {
        let start = ids(&["a", "b"]);
        for on in [ReturnOn::Any, ReturnOn::All] {
            assert_eq!(verdict(on, &start, &start, true), Some(End::TimedOut), "{on:?}");
        }
        assert_eq!(verdict(ReturnOn::All, &start, &ids(&["b"]), true), Some(End::TimedOut));
        // Settled on the same snapshot the ceiling passed: not a timeout.
        assert_eq!(verdict(ReturnOn::Any, &start, &ids(&["b"]), true), Some(End::Settled));
        assert_eq!(verdict(ReturnOn::All, &start, &[], true), Some(End::Settled));
    }

    #[test]
    fn finished_names_only_workers_that_were_running_at_the_start() {
        let mut w = Watch::new(ReturnOn::Any);
        assert!(w.finished(&ids(&["a"])).is_empty(), "no snapshot yet");
        // `c` was idle at the start: it never counts as finished during the wait.
        assert_eq!(w.check(&ids(&["a", "b"]), false), None);
        assert_eq!(w.check(&ids(&["b"]), false), Some(End::Settled));
        assert_eq!(w.finished(&ids(&["b"])), ids(&["a"]));
        let mut all = Watch::new(ReturnOn::All);
        all.check(&ids(&["a", "b"]), false);
        assert_eq!(all.finished(&[]), ids(&["a", "b"]));
    }

    /// A fake worker set for [`next_step`]: `running` until flipped.
    #[derive(Clone)]
    struct Fake {
        running: std::sync::Arc<std::sync::atomic::AtomicBool>,
        notify: std::sync::Arc<Notify>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                running: std::sync::Arc::new(true.into()),
                notify: std::sync::Arc::new(Notify::new()),
            }
        }

        fn finish(&self) {
            self.running.store(false, std::sync::atomic::Ordering::SeqCst);
        }

        async fn snapshot(&self) -> Result<((), Vec<String>), String> {
            let running = self.running.load(std::sync::atomic::Ordering::SeqCst);
            Ok(((), if running { ids(&["a"]) } else { vec![] }))
        }

        /// Runs one step against `deadline_in` / `heartbeat`, and says how
        /// it ended and when (paused clock, from the call).
        async fn step(&self, deadline_in: Duration, heartbeat: Option<Duration>) -> (&'static str, Duration) {
            let t0 = Instant::now();
            let mut watch = Watch::new(ReturnOn::Any);
            let step = next_step(&self.notify, &mut watch, t0 + deadline_in, heartbeat, || self.snapshot())
                .await
                .unwrap();
            let kind = match step {
                Step::End(End::Settled, ..) => "settled",
                Step::End(End::TimedOut, ..) => "timed_out",
                Step::Heartbeat(_) => "heartbeat",
            };
            (kind, t0.elapsed())
        }
    }

    const LONG: Duration = Duration::from_secs(600);

    #[tokio::test(start_paused = true)]
    async fn a_signal_ends_the_wait_at_once_not_at_the_safety_poll() {
        let fake = Fake::new();
        let f = fake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            f.finish();
            f.notify.notify_waiters();
        });
        assert_eq!(fake.step(LONG, None).await, ("settled", Duration::from_secs(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_signal_fired_during_the_snapshot_is_not_lost() {
        // The worker ends right after the first read saw it running.
        let fake = &Fake::new();
        let reads = &std::sync::atomic::AtomicUsize::new(0);
        let t0 = Instant::now();
        let mut watch = Watch::new(ReturnOn::Any);
        let step = next_step(&fake.notify, &mut watch, t0 + LONG, None, || async move {
            let snap = fake.snapshot().await;
            if reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                fake.finish();
                fake.notify.notify_waiters();
            }
            snap
        })
        .await
        .unwrap();
        assert!(matches!(step, Step::End(End::Settled, ..)));
        assert_eq!(t0.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_signal_the_safety_poll_sees_the_change() {
        let fake = Fake::new();
        let f = fake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            f.finish();
        });
        assert_eq!(fake.step(LONG, None).await, ("settled", SAFETY_POLL));
    }

    #[tokio::test(start_paused = true)]
    async fn a_deadline_before_the_safety_poll_times_out_on_time() {
        let fake = Fake::new();
        assert_eq!(fake.step(Duration::from_secs(2), None).await, ("timed_out", Duration::from_secs(2)));
    }

    #[tokio::test(start_paused = true)]
    async fn the_heartbeat_keeps_its_rhythm_after_a_signal_that_settles_nothing() {
        let fake = Fake::new();
        let f = fake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            f.notify.notify_waiters();
        });
        let beat = Duration::from_secs(15);
        assert_eq!(fake.step(LONG, Some(beat)).await, ("heartbeat", beat));
    }

    #[test]
    fn the_nap_is_the_nearest_of_deadline_heartbeat_and_safety_poll() {
        let now = Instant::now();
        let s = Duration::from_secs;
        assert_eq!(next_nap(now, now + s(600), None), SAFETY_POLL);
        assert_eq!(next_nap(now, now + s(2), None), s(2));
        assert_eq!(next_nap(now, now + s(600), Some(now + s(1))), s(1));
        assert_eq!(next_nap(now, now - s(1), None), Duration::ZERO, "a past deadline does not underflow");
    }

    #[test]
    fn return_on_defaults_to_any_and_rejects_other_values() {
        assert_eq!(return_on(&json!({})), Ok(ReturnOn::Any));
        assert_eq!(return_on(&json!({ "return_on": null })), Ok(ReturnOn::Any));
        assert_eq!(return_on(&json!({ "return_on": "any" })), Ok(ReturnOn::Any));
        assert_eq!(return_on(&json!({ "return_on": "all" })), Ok(ReturnOn::All));
        assert!(return_on(&json!({ "return_on": "first" })).is_err());
        assert!(return_on(&json!({ "return_on": 1 })).is_err());
    }
}
