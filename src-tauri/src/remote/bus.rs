//! Event tap at the source.
//!
//! Rather than re-subscribing to dynamically-named Tauri events
//! (`run:event:<id>` …) from the forwarder, `drain_sidecar` publishes every run
//! event onto this in-process broadcast bus as it emits to the frontend. The
//! Remote Control forwarder (when a room is ACTIVE) subscribes and seals each
//! event for the Controller. When no forwarder is listening the send is a
//! no-op — a `broadcast::Sender` with no receivers simply drops the value — so
//! there is ZERO cost on the local run path when remote is disabled.

use serde_json::Value;
use tokio::sync::broadcast;

/// One run event tapped at `drain_sidecar`. Mirrors the three frontend channels.
#[derive(Debug, Clone)]
pub enum RemoteRunEvent {
    /// Raw stream-json SDK message (was `run:event:<id>`).
    Event { run_id: String, event: Value },
    /// A console/output line (was `run:output:<id>`).
    Output {
        run_id: String,
        line: String,
        is_stderr: bool,
    },
    /// A tool permission request (was `run:permission_request:<id>`). Carries the
    /// full context the Controller needs to decide.
    PermissionRequest {
        run_id: String,
        request_id: String,
        tool: String,
        input: Value,
        cwd: Option<String>,
        /// A broker prompt: once-only, never Always.
        once_only: bool,
    },
    /// The run finished (was `run:done:<id>`). `worker`: a Conductor worker
    /// (`runs.role`) or a side chat (`runs.side_of_run_id`): no push of its
    /// own (`push::kind_of`). `end_reason`: `runs.end_reason`, e.g. `quota` for a
    /// session the quota stop cancelled.
    Done {
        run_id: String,
        status: String,
        worker: bool,
        end_reason: Option<String>,
    },
    /// The run's engine/model/permission-mode selection changed (was
    /// `run:meta:<id>`). Published whenever the desktop composer OR a remote
    /// controller updates a selector, so both surfaces stay in lock-step.
    Meta {
        run_id: String,
        engine: Option<String>,
        model: Option<String>,
        permission_mode: Option<String>,
    },
    /// A permission request was answered at the desktop (by hand or by a
    /// standing Always choice), so a Controller can drop its copy.
    PermissionResolved { run_id: String, request_id: String },
    /// A watchdog notice was shown or cleared (was `run:attention:<id>`).
    /// `kind` is the notice's kind (`unresponsive`, `quiet`…) while shown, and
    /// `None` once cleared: a clear only knows the notice's `key`.
    Attention {
        run_id: String,
        key: String,
        kind: Option<String>,
        active: bool,
    },
    /// Runs or projects went to / came back from the Trash: the browse lists
    /// changed. Not tied to one run; the forwarder re-sends its list snapshots.
    ListsChanged,
    /// A schedule came due but could not start its session, so there is no
    /// run. Counts as a failed push only (a push carries counts, no names): the
    /// Controller gets no frame, as it has no row in Needs you.
    ScheduleFailed,
    /// The models that are on changed (V3-62): the forwarder re-sends its
    /// `engine_model_options` frame. Not tied to one run.
    ModelOptionsChanged,
    /// A run's log was rewritten on the host outside a live drain
    /// (`runs::log_changed`); the forwarder replays it to a Controller that has
    /// it open.
    LogChanged { run_id: String },
}

impl RemoteRunEvent {
    /// The run this event belongs to (used to gate on the share allow-list).
    pub fn run_id(&self) -> &str {
        match self {
            RemoteRunEvent::Event { run_id, .. }
            | RemoteRunEvent::Output { run_id, .. }
            | RemoteRunEvent::PermissionRequest { run_id, .. }
            | RemoteRunEvent::Done { run_id, .. }
            | RemoteRunEvent::Meta { run_id, .. }
            | RemoteRunEvent::PermissionResolved { run_id, .. }
            | RemoteRunEvent::Attention { run_id, .. }
            | RemoteRunEvent::LogChanged { run_id } => run_id,
            RemoteRunEvent::ListsChanged | RemoteRunEvent::ScheduleFailed | RemoteRunEvent::ModelOptionsChanged => "",
        }
    }
}

/// The shared broadcast channel. Held in Tauri managed state; cloned into the
/// forwarder as a subscriber. Capacity is generous so a briefly-slow forwarder
/// lags rather than drops the newest live events (a lagging receiver is told via
/// `RecvError::Lagged` and can trigger a history replay).
#[derive(Clone)]
pub struct RemoteBus {
    tx: broadcast::Sender<RemoteRunEvent>,
}

impl RemoteBus {
    /// Create a bus with a bounded ring buffer.
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(1024);
        RemoteBus { tx }
    }

    /// Publish an event. No-op when there are no subscribers (remote disabled).
    pub fn publish(&self, event: RemoteRunEvent) {
        // Ignore the "no receivers" error — that is the normal disabled state.
        let _ = self.tx.send(event);
    }

    /// Publish a stream event (`Event` / `Output` only), built only when
    /// someone listens. These fire for every line of every run, and building
    /// one deep-clones the line or the whole JSON event: with Remote off there
    /// is no receiver, so that clone would be thrown away by `send`.
    pub fn publish_stream(&self, event: impl FnOnce() -> RemoteRunEvent) {
        if self.tx.receiver_count() == 0 {
            return;
        }
        let event = event();
        debug_assert!(matches!(event, RemoteRunEvent::Event { .. } | RemoteRunEvent::Output { .. }));
        let _ = self.tx.send(event);
    }

    /// How many forwarders listen: tests wait for one before publishing.
    #[cfg(test)]
    pub fn receivers(&self) -> usize {
        self.tx.receiver_count()
    }

    /// Subscribe to the live stream (called by the forwarder when a room opens).
    pub fn subscribe(&self) -> broadcast::Receiver<RemoteRunEvent> {
        self.tx.subscribe()
    }
}

impl Default for RemoteBus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn output(built: &Cell<u32>) -> impl FnOnce() -> RemoteRunEvent + '_ {
        move || {
            built.set(built.get() + 1);
            RemoteRunEvent::Output { run_id: "r1".into(), line: "hi".into(), is_stderr: false }
        }
    }

    #[test]
    fn publish_stream_skips_building_without_receivers() {
        let bus = RemoteBus::new();
        let built = Cell::new(0);
        bus.publish_stream(output(&built));
        assert_eq!(built.get(), 0);
    }

    #[test]
    fn publish_stream_builds_once_for_a_receiver() {
        let bus = RemoteBus::new();
        let mut rx = bus.subscribe();
        let built = Cell::new(0);
        bus.publish_stream(output(&built));
        assert_eq!(built.get(), 1);
        match rx.try_recv() {
            Ok(RemoteRunEvent::Output { run_id, line, is_stderr }) => {
                assert_eq!((run_id.as_str(), line.as_str(), is_stderr), ("r1", "hi", false));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn publish_stream_skips_again_after_the_receiver_drops() {
        let bus = RemoteBus::new();
        let built = Cell::new(0);
        let rx = bus.subscribe();
        bus.publish_stream(output(&built));
        drop(rx);
        bus.publish_stream(output(&built));
        assert_eq!(built.get(), 1);
    }
}
