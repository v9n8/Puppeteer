//! What still drives a run once its registry entry is gone.
//!
//! A drain (`sidecar::drain_sidecar`) lives from its first statement to the
//! end of its tail ([`DrainLife`]). Its tail is the run's final row, the
//! unread mark and `run:done`. It used to run under the registry lock, so a
//! busy database stalled every run's send, Stop and permission answer. Now
//! only the generation-checked remove is under the lock; at the same moment
//! the drain enters its **Tail** phase here, and a start / resume / rewind /
//! fork of that run waits for the Tail to end (`claim::take`). So a resume's
//! `run:activated` still comes after this turn's `run:done`, and it reads the
//! row after the final write, while other runs never wait.
//!
//! A final write that failed is parked here as **pending** while
//! `final_write`'s retry task owns it; a resume of a stale `running` row
//! applies it instead (`stale_running`).
//!
//! Rows are kept per registry, keyed like claims (`claim`). Lock order:
//! registry lock, then this module's mutex, never the other way, and never
//! with the claims mutex held.

use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, MutexGuard, OnceLock};

use tokio::sync::Notify;

use crate::runs::final_write::FinalWrite;
use crate::runs::{RunHandles, RunRegistry};

type Map = HashMap<String, RunHandles>;
type Key = (usize, String);

#[derive(Default)]
struct Rows {
    /// Live drains per run: generation → in its Tail.
    drains: HashMap<Key, HashMap<u64, bool>>,
    /// The final write a retry task holds, with the generation it ends.
    pending: HashMap<Key, (u64, FinalWrite)>,
}

fn rows() -> MutexGuard<'static, Rows> {
    static ROWS: OnceLock<StdMutex<Rows>> = OnceLock::new();
    ROWS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn key(table: usize, run_id: &str) -> Key {
    (table, run_id.to_string())
}

/// Woken whenever a Tail ends.
pub(crate) fn tail_done() -> &'static Notify {
    static DONE: OnceLock<Notify> = OnceLock::new();
    DONE.get_or_init(Notify::new)
}

/// One drain of one sidecar generation; dropping it (the drain's end, an
/// early return or a panic) removes its row and wakes the waiters of its Tail.
pub(crate) struct DrainLife {
    table: usize,
    run_id: String,
    generation: u64,
    /// Keeps the map whose address keys the row from being reused (`claim`).
    _registry: RunRegistry,
}

/// The drain's first statement.
pub(crate) async fn begin(registry: &RunRegistry, run_id: &str, generation: u64) -> DrainLife {
    let table = super::claim::table_of(&*registry.lock().await);
    rows().drains.entry(key(table, run_id)).or_default().insert(generation, false);
    DrainLife { table, run_id: run_id.to_string(), generation, _registry: registry.clone() }
}

impl DrainLife {
    /// From here on a claim of the run waits for this drain's end. Called
    /// under the registry lock, with the remove of its entry.
    pub(crate) fn enter_tail(&self) {
        if let Some(phase) = rows().drains.get_mut(&key(self.table, &self.run_id)).and_then(|g| g.get_mut(&self.generation)) {
            *phase = true;
        }
    }

    pub(crate) fn table(&self) -> usize {
        self.table
    }
}

impl Drop for DrainLife {
    fn drop(&mut self) {
        let was_tail = {
            let mut rows = rows();
            let k = key(self.table, &self.run_id);
            let Some(gens) = rows.drains.get_mut(&k) else { return };
            let was_tail = gens.remove(&self.generation).unwrap_or(false);
            if gens.is_empty() {
                rows.drains.remove(&k);
            }
            was_tail
        };
        if was_tail {
            tail_done().notify_waiters();
        }
    }
}

/// A drain of the run is in its Tail. Under the registry lock.
pub(crate) fn tail_running(reg: &Map, run_id: &str) -> bool {
    rows().drains.get(&key(super::claim::table_of(reg), run_id)).is_some_and(|g| g.values().any(|tail| *tail))
}

/// A drain of the run is still alive, in its Tail or before it. The drain of
/// a parked process (`warm_idle::is_quiet`) does not count: it ends without a
/// word, so it ends no turn.
pub(crate) fn drain_alive(reg: &Map, run_id: &str) -> bool {
    let generations: Vec<u64> =
        rows().drains.get(&key(super::claim::table_of(reg), run_id)).map(|g| g.keys().copied().collect()).unwrap_or_default();
    generations.into_iter().any(|g| !super::warm_idle::is_quiet(g))
}

/// Returns once no drain of the run is in its Tail (its `run:done` is out).
pub(crate) async fn tail_settled(registry: &RunRegistry, run_id: &str) {
    loop {
        // Registered before the check, so a Tail ending in between still wakes it.
        let ended = tail_done().notified();
        tokio::pin!(ended);
        ended.as_mut().enable();
        if !tail_running(&*registry.lock().await, run_id) {
            return;
        }
        ended.await;
    }
}

pub(crate) fn park_pending(table: usize, run_id: &str, generation: u64, write: FinalWrite) {
    rows().pending.insert(key(table, run_id), (generation, write));
}

pub(crate) fn pending(reg: &Map, run_id: &str) -> Option<(u64, FinalWrite)> {
    rows().pending.get(&key(super::claim::table_of(reg), run_id)).cloned()
}

pub(crate) fn pending_is(table: usize, run_id: &str, generation: u64) -> bool {
    rows().pending.get(&key(table, run_id)).is_some_and(|(g, _)| *g == generation)
}

pub(crate) fn clear_pending(table: usize, run_id: &str, generation: u64) {
    let mut rows = rows();
    let k = key(table, run_id);
    if rows.pending.get(&k).is_some_and(|(g, _)| *g == generation) {
        rows.pending.remove(&k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::new_registry;
    use std::time::Duration;

    async fn in_tail(registry: &RunRegistry, run_id: &str, generation: u64) -> DrainLife {
        let life = begin(registry, run_id, generation).await;
        let _reg = registry.lock().await;
        life.enter_tail();
        life
    }

    /// A Tail holds a claim of its run back until the drain ends; then the
    /// claim goes through. Another run is not held.
    #[tokio::test]
    async fn a_claim_waits_for_the_tail_then_proceeds() {
        let registry = new_registry();
        let tail = in_tail(&registry, "fin-wait", 1).await;
        assert!(tail_running(&*registry.lock().await, "fin-wait"));
        let other = tokio::time::timeout(Duration::from_millis(300), super::super::claim::take(&registry, "fin-other")).await;
        assert!(other.is_ok_and(|c| c.is_ok()), "another run is not held");

        let claim = tokio::spawn({
            let registry = registry.clone();
            async move { super::super::claim::take(&registry, "fin-wait").await.map(drop) }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!claim.is_finished(), "waits for the tail");
        drop(tail);
        let got = tokio::time::timeout(Duration::from_millis(500), claim).await.expect("woken");
        assert_eq!(got.unwrap(), Ok(()));
        assert!(!drain_alive(&*registry.lock().await, "fin-wait"));
    }

    /// A drain still reading (a Stop removed its entry, no Tail yet) does not
    /// hold a claim: the Stop → resume flow refuses on the row, as before.
    #[tokio::test]
    async fn a_drain_before_its_tail_does_not_hold_a_claim() {
        let registry = new_registry();
        let life = begin(&registry, "fin-draining", 2).await;
        assert!(drain_alive(&*registry.lock().await, "fin-draining"));
        assert!(!tail_running(&*registry.lock().await, "fin-draining"));
        let claim = tokio::time::timeout(Duration::from_millis(300), super::super::claim::take(&registry, "fin-draining")).await;
        assert!(claim.is_ok_and(|c| c.is_ok()));
        drop(life);
        assert!(!drain_alive(&*registry.lock().await, "fin-draining"));
    }

    /// Rows are per registry and per generation: one drain's end leaves the
    /// other generation's row.
    #[tokio::test]
    async fn rows_are_per_registry_and_generation() {
        let (a, b) = (new_registry(), new_registry());
        let old = in_tail(&a, "fin-gen", 3).await;
        let next = begin(&a, "fin-gen", 4).await;
        assert!(!drain_alive(&*b.lock().await, "fin-gen"));
        drop(old);
        assert!(!tail_running(&*a.lock().await, "fin-gen"));
        assert!(drain_alive(&*a.lock().await, "fin-gen"));
        drop(next);
        assert!(!drain_alive(&*a.lock().await, "fin-gen"));
    }

    #[tokio::test]
    async fn tail_settled_returns_once_the_tail_ends() {
        let registry = new_registry();
        let quick = tokio::time::timeout(Duration::from_millis(300), tail_settled(&registry, "fin-settled")).await;
        assert!(quick.is_ok(), "no Tail: at once");
        let tail = in_tail(&registry, "fin-settled", 5).await;
        let waiting = tokio::spawn({
            let registry = registry.clone();
            async move { tail_settled(&registry, "fin-settled").await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!waiting.is_finished());
        drop(tail);
        assert!(tokio::time::timeout(Duration::from_millis(500), waiting).await.is_ok());
    }

    /// A resume's drain announces its run (`run:activated`) only once an
    /// older drain's tail is over (its `run:done` out); with no older tail,
    /// its own life (before its tail) does not hold it.
    #[tokio::test]
    async fn a_new_drain_announces_after_an_older_tail() {
        let src = include_str!("sidecar.rs").replace("\r\n", "\n");
        let drain = &src[src.find("pub async fn drain_sidecar(").unwrap()..];
        let begun = drain.find("let life = super::finishing::begin(&registry, &run_id, generation).await;").expect("begin");
        let wait = drain.find("super::finishing::tail_settled(&registry, &run_id).await;").expect("the wait");
        let announce = drain.find("\"run:activated\"").expect("announce");
        assert!(begun < wait && wait < announce);

        let registry = new_registry();
        let own = begin(&registry, "fin-announce", 11).await;
        let quick = tokio::time::timeout(Duration::from_millis(300), tail_settled(&registry, "fin-announce")).await;
        assert!(quick.is_ok(), "no older tail: no wait");
        let older = in_tail(&registry, "fin-announce", 10).await;
        let announcing = tokio::spawn({
            let registry = registry.clone();
            async move { tail_settled(&registry, "fin-announce").await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!announcing.is_finished(), "waits for the older tail");
        drop(older);
        assert!(tokio::time::timeout(Duration::from_millis(500), announcing).await.is_ok());
        drop(own);
    }

    #[tokio::test]
    async fn a_pending_write_is_cleared_only_by_its_generation() {
        let registry = new_registry();
        let table = super::super::claim::table_of(&*registry.lock().await);
        let write = FinalWrite { status: "done", finished_at: "f".into(), output_path: "o".into(), guard_at: "g".into(), end_reason: None };
        park_pending(table, "fin-pending", 6, write);
        assert!(pending_is(table, "fin-pending", 6) && !pending_is(table, "fin-pending", 7));
        clear_pending(table, "fin-pending", 7);
        assert_eq!(pending(&*registry.lock().await, "fin-pending").map(|(g, w)| (g, w.status)), Some((6, "done")));
        clear_pending(table, "fin-pending", 6);
        assert!(pending(&*registry.lock().await, "fin-pending").is_none());
    }
}
