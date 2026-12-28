//! Fewer DB reads in the Remote forward loop. A busy DB (WAL checkpoint, usage
//! writes) used to stall the loop on every signal and every finished run, so the
//! bus overflowed and the Controller got a `stream_gap` and a replay.
//! [`SideCache`] asks once per run whether it is a side chat (a miss still awaits
//! in the loop); [`ListRefresher`] sends the run / project / model lists from a
//! task of the room's own, once per short window, read at send time so the
//! Controller still gets the latest state. `send_plan_usage` stays in the loop:
//! its place after a `Done` is what FU-19 relies on.

use crate::db::Db;
use crate::remote::forwarder::{send_engine_model_options, send_project_list, send_run_list, SeqCounter};
use crate::remote::outbound::OutboundTx;
use crate::remote::room_session::RoomSession;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// Which runs of one forward loop are side chats.
#[derive(Default)]
pub(crate) struct SideCache(HashMap<String, bool>);

impl SideCache {
    /// Whether `run_id` is a side chat, asking the DB only the first time.
    pub(crate) async fn is_side(&mut self, db: &Db, run_id: &str) -> bool {
        self.is_side_with(run_id, || crate::runs::side_of::lookup(db, run_id)).await
    }

    async fn is_side_with<F, Fut>(&mut self, run_id: &str, lookup: F) -> bool
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Option<String>, sqlx::Error>>,
    {
        if let Some(&side) = self.0.get(run_id) {
            return side;
        }
        match lookup().await {
            Ok(main) => {
                let side = main.is_some();
                self.0.insert(run_id.to_string(), side);
                side
            }
            // Fail closed as `side_scope::is_side_chat` does (`lookup` logged
            // it), and keep nothing, so the next signal asks again.
            Err(_) => true,
        }
    }

    /// Forget every answer. The lists changed, which is how a side chat kept as
    /// a session announces itself (`side_chat_keep`).
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// How long marks gather before one round of lists goes out.
const LIST_REFRESH_WINDOW: Duration = Duration::from_millis(100);

/// Which lists a round sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Due {
    runs: bool,
    projects: bool,
    models: bool,
}

/// The lists marked since the last round.
#[derive(Default)]
struct Dirty {
    runs: AtomicBool,
    projects: AtomicBool,
    models: AtomicBool,
    wake: Notify,
}

impl Dirty {
    fn mark(&self, due: Due) {
        for (flag, set) in [(&self.runs, due.runs), (&self.projects, due.projects), (&self.models, due.models)] {
            if set {
                flag.store(true, SeqCst);
            }
        }
        // Kept as a permit while the task sleeps or sends, so the mark goes out
        // in this round (flags are taken after the window) or the next.
        self.wake.notify_one();
    }

    fn take(&self) -> Due {
        Due {
            runs: self.runs.swap(false, SeqCst),
            projects: self.projects.swap(false, SeqCst),
            models: self.models.swap(false, SeqCst),
        }
    }
}

/// Where a round sends its lists.
struct Sink {
    session: RoomSession,
    room_id: String,
    out: OutboundTx,
    seq: Arc<SeqCounter>,
    db: Db,
    only_run_id: Option<String>,
}

impl Sink {
    /// Send the due lists; `false` once the room is gone.
    async fn send(&self, due: Due) -> bool {
        let (db, session, room_id, out, seq) = (&self.db, &self.session, self.room_id.as_str(), &self.out, &*self.seq);
        // Run list first: the order the forward loop used to send them in.
        if due.runs {
            send_run_list(db, session, room_id, out, seq, self.only_run_id.as_deref()).await;
        }
        if due.projects {
            send_project_list(db, session, room_id, out, seq).await;
        }
        if due.models {
            send_engine_model_options(db, session, room_id, out, seq).await;
        }
        // The list helpers drop their send result.
        !out.is_closed()
    }
}

/// The list task of one forward loop; it ends when this is dropped.
pub(crate) struct ListRefresher {
    dirty: Arc<Dirty>,
    task: JoinHandle<()>,
}

impl ListRefresher {
    /// `only_run_id` scopes the run list as [`send_run_list`] does.
    pub(crate) fn start(
        session: RoomSession,
        room_id: String,
        out: OutboundTx,
        seq: Arc<SeqCounter>,
        db: Db,
        only_run_id: Option<&str>,
    ) -> Self {
        let dirty = Arc::new(Dirty::default());
        let only_run_id = only_run_id.map(str::to_string);
        let sink = Arc::new(Sink { session, room_id, out, seq, db, only_run_id });
        let send = move |due| {
            let sink = sink.clone();
            async move { sink.send(due).await }
        };
        ListRefresher { task: tokio::spawn(refresh_loop(dirty.clone(), LIST_REFRESH_WINDOW, send)), dirty }
    }

    /// A run or project went to / came back from the Trash. Never waits.
    pub(crate) fn lists_changed(&self) {
        self.dirty.mark(Due { runs: true, projects: true, models: false });
    }

    /// A run finished, so its status in the run list changed. Never waits.
    pub(crate) fn run_ended(&self) {
        self.dirty.mark(Due { runs: true, ..Due::default() });
    }

    /// The model catalog or a model policy changed. Never waits.
    pub(crate) fn models_changed(&self) {
        self.dirty.mark(Due { models: true, ..Due::default() });
    }

    #[cfg(test)]
    fn abort_handle(&self) -> tokio::task::AbortHandle {
        self.task.abort_handle()
    }
}

impl Drop for ListRefresher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One round per wake, `window` after it, with every list marked by then.
async fn refresh_loop<S, Fut>(dirty: Arc<Dirty>, window: Duration, mut send: S)
where
    S: FnMut(Due) -> Fut,
    Fut: Future<Output = bool>,
{
    loop {
        dirty.wake.notified().await;
        tokio::time::sleep(window).await;
        let due = dirty.take();
        // A permit left by a mark the last round already sent.
        if due == Due::default() {
            continue;
        }
        if !send(due).await {
            return; // the room is gone
        }
    }
}

#[cfg(test)]
#[path = "forward_reads_tests.rs"]
mod tests;
