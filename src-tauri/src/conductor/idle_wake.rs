//! A worker's turn ended while its sidecar lives on (idle, BG-04): its card is
//! drawn at once, but the conductor is not woken for it (CF-02). Most idle
//! workers wake again, or another worker finishes, within minutes; a wake per
//! idle end cost a whole model call that mostly answered "still waiting".
//!
//! The idle turn stays unreported (behind the conductor's mark), so the next
//! wake for any reason names it and carries its report, without a second card
//! (`nudge_delivery::uncarded`). A safety timer bounds the wait: if the worker
//! is still idle and unreported [`IDLE_WAKE_DELAY`] after its FIRST unreported
//! idle end, the conductor is woken through the normal path. A later idle end
//! of the same worker keeps that deadline, so a worker that keeps going idle
//! cannot put the wake off forever; one that is busy when the deadline passes
//! wakes the conductor at its next idle end.
//!
//! Whether a turn is still unreported is read where a wake reads it: the mark
//! (`worker_results::collect`) and the conductor's reads (`nudge_reports`).
//! Nothing here is told when those move; the timer checks them when it fires.
//!
//! The deadlines live in memory only. After an app restart a pending idle
//! worker is picked up by the next wake, because `collect` reads the persisted
//! mark (`conductor_sessions.reported_until`): losing the timer only delays the
//! report, it never loses it.

use std::collections::HashMap;
use std::slice;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use super::worker_results::{self, WorkerResult};
use super::{idle, nudge_reports, ConductorState, WakeEvent};
use crate::db::Db;
use crate::runs::RunRegistry;

/// How long an idle worker's report may wait for another wake.
pub(super) const IDLE_WAKE_DELAY: Duration = Duration::from_secs(10 * 60);

/// An idle worker's deadline: when its first still unreported idle turn
/// ended, and when the timer wakes its conductor.
#[derive(Clone)]
struct Pending {
    conductor: String,
    first_end: String,
    deadline: Instant,
}

/// Worker id → its deadline.
static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn with<R>(f: impl FnOnce(&mut HashMap<String, Pending>) -> R) -> R {
    f(&mut PENDING.lock().unwrap_or_else(|e| e.into_inner()))
}

fn pending(worker: &str) -> Option<Pending> {
    with(|m| m.get(worker).cloned())
}

fn remove(worker: &str) {
    with(|m| m.remove(worker));
}

/// What an idle end leaves to do.
#[derive(Debug, PartialEq)]
pub(super) enum IdleEnd {
    /// Not idle any more, not a tracked worker, or the mark passed the turn.
    Nothing,
    /// Its card is drawn (now or before); no wake.
    Held { conductor: String, cards_in_file: bool },
    /// Its deadline passed while it was busy: wake the conductor now.
    Wake { conductor: String, cards_in_file: bool },
}

/// The idle turn of `worker` that ended at `ended_at`, as the next nudge
/// would name it; None once the mark passed it.
async fn turn_since_mark(db: &Db, conductor: &str, worker: &str, ended_at: &str) -> Option<WorkerResult> {
    let idle = HashMap::from([(worker.to_string(), ended_at.to_string())]);
    worker_results::collect(db, conductor, &idle).await.into_iter().find(|r| r.id == worker && r.status == "idle")
}

/// That turn is behind the mark and not read by the conductor.
async fn unreported(db: &Db, conductor: &str, worker: &str, ended_at: &str) -> Option<WorkerResult> {
    turn_since_mark(db, conductor, worker, ended_at).await.filter(|t| !nudge_reports::all_read(slice::from_ref(t)))
}

/// A worker's turn ended with its sidecar up: draw its card, and arm its
/// deadline `delay` from now unless an earlier one still stands.
pub(super) async fn idle_end(db: &Db, registry: &RunRegistry, cst: &ConductorState, worker: &str, delay: Duration) -> IdleEnd {
    // A new turn began before this event was read: its own end comes back here.
    let Some(ended_at) = idle::idle_turn(registry, worker).await.and_then(|s| s.turn_ended_at) else {
        return IdleEnd::Nothing;
    };
    let Some(conductor) = super::wake::tracked_conductor(db, cst, worker).await else {
        return IdleEnd::Nothing;
    };
    let Some(turn) = turn_since_mark(db, &conductor, worker, &ended_at).await else {
        return IdleEnd::Nothing;
    };
    // `draw_read` draws only a turn not carded yet, with the status a nudge
    // for it would give (`idle`, or `unfinished` once read so, CO-13).
    let cards_in_file = worker_results::draw_read(db, registry, &conductor, slice::from_ref(&turn)).await;
    // The conductor read it already: nothing to report, nothing to arm.
    if nudge_reports::all_read(slice::from_ref(&turn)) {
        return IdleEnd::Held { conductor, cards_in_file };
    }
    // An earlier deadline stands while the turn it was armed for is still
    // unreported; once that turn was reported, this end arms a fresh one.
    let mut kept = pending(worker).filter(|p| p.conductor == conductor);
    if let Some(p) = &kept {
        if unreported(db, &p.conductor, worker, &p.first_end).await.is_none() {
            kept = None;
        }
    }
    match kept {
        Some(p) if Instant::now() >= p.deadline => {
            remove(worker);
            IdleEnd::Wake { conductor, cards_in_file }
        }
        Some(_) => IdleEnd::Held { conductor, cards_in_file },
        None => {
            let p = Pending { conductor: conductor.clone(), first_end: ended_at, deadline: Instant::now() + delay };
            with(|m| m.insert(worker.to_string(), p));
            spawn_timer(cst.clone(), worker.to_string(), delay);
            IdleEnd::Held { conductor, cards_in_file }
        }
    }
}

/// The timer goes back through the wake channel, so every wake stays on its
/// one serial consumer.
fn spawn_timer(cst: ConductorState, worker: String, delay: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        cst.send_wake(WakeEvent::IdleDue(worker));
    });
}

/// The timer of `worker` went off: the conductor to wake, if any. A timer
/// whose deadline was replaced, or is gone, does nothing.
pub(super) async fn due(db: &Db, registry: &RunRegistry, cst: &ConductorState, worker: &str) -> Option<String> {
    let p = pending(worker).filter(|p| Instant::now() >= p.deadline)?;
    if cst.session(&p.conductor).is_none() {
        remove(worker);
        return None;
    }
    let Some(ended_at) = idle::idle_turn(registry, worker).await.and_then(|s| s.turn_ended_at) else {
        // Exited: its exit reports it. Busy: the deadline stays, for its next idle end.
        if !registry.lock().await.contains_key(worker) {
            remove(worker);
        }
        return None;
    };
    // Taken before the wake: one deferred or failed is the conductor's own to
    // retry, and the turn, still behind the mark, is named by it.
    remove(worker);
    unreported(db, &p.conductor, worker, &ended_at).await.map(|_| p.conductor)
}

/// A deleted run, worker or conductor, has no deadline left.
pub(crate) fn forget(run_id: &str) {
    with(|m| m.retain(|worker, p| worker != run_id && p.conductor != run_id));
}

/// The wake consumer's `TurnEnded`.
pub async fn on_turn_ended(app: &tauri::AppHandle, run_id: &str) {
    use tauri::Manager;
    let Some(cst) = app.try_state::<ConductorState>() else {
        return;
    };
    let cst = cst.inner();
    let (db, registry) = (super::wake::db_from(app), super::wake::registry_from(app));
    let (conductor, cards_in_file, wake) = match idle_end(&db, &registry, cst, run_id, IDLE_WAKE_DELAY).await {
        IdleEnd::Nothing => return,
        IdleEnd::Held { conductor, cards_in_file } => (conductor, cards_in_file, false),
        IdleEnd::Wake { conductor, cards_in_file } => (conductor, cards_in_file, true),
    };
    if cards_in_file {
        super::wake::cards_written(app, cst, &conductor);
    }
    if wake {
        super::wake::wake_conductor(app, cst, &conductor).await;
    }
}

/// The wake consumer's `IdleDue`.
pub async fn on_due(app: &tauri::AppHandle, worker: &str) {
    use tauri::Manager;
    let Some(cst) = app.try_state::<ConductorState>() else {
        return;
    };
    let (db, registry) = (super::wake::db_from(app), super::wake::registry_from(app));
    if let Some(conductor) = due(&db, &registry, cst.inner(), worker).await {
        super::wake::wake_conductor(app, cst.inner(), &conductor).await;
    }
}

#[cfg(test)]
#[path = "idle_wake_tests.rs"]
mod tests;
