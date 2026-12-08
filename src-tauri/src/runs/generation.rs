//! One run can have several sidecar processes over its life (the start, then
//! one per resume), each drained by its own `drain_sidecar` task. Everything
//! live is keyed by `run_id`, so the drain of a process a Stop already
//! replaced could read, close, kill or remove the NEXT process' entry, write
//! the run's final status over a running session and announce it finished.
//!
//! Each spawn takes a generation here, stores it on its registry entry and
//! hands it to its drain. A drain reaches the entry only through
//! [`RegistryGen`]: an entry of another generation reads as absent, so every
//! caller falls into the absent-entry path it already has.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::oneshot;

use crate::runs::RunHandles;

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A new sidecar spawn of some run: greater than every one before it in this
/// process. Ordered, not only unique, so the webview can tell older from newer.
pub fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The generation the next spawn will get; nothing is taken. A run's claim
/// records it (`claim`), so a drain can tell its own spawn's claim from a newer one.
pub(crate) fn peek() -> u64 {
    NEXT.load(Ordering::Relaxed)
}

/// Registry access scoped to one generation of a run.
pub trait RegistryGen {
    /// The generation of the run's entry registered now (None: no entry).
    fn generation_of(&self, run_id: &str) -> Option<u64>;
    /// The run's entry when it belongs to `generation`; another generation reads as absent.
    fn own(&self, run_id: &str, generation: u64) -> Option<&RunHandles>;
    fn own_mut(&mut self, run_id: &str, generation: u64) -> Option<&mut RunHandles>;
    fn remove_own(&mut self, run_id: &str, generation: u64) -> Option<RunHandles>;
    /// A spawn's insert, refused while the run has an entry: every inserter
    /// holds the run's claim (`claim`), so this only guards against a bug. The
    /// refused process tree is killed rather than orphaned.
    fn register(&mut self, run_id: String, handles: RunHandles) -> Result<(), String>;
}

impl RegistryGen for HashMap<String, RunHandles> {
    fn generation_of(&self, run_id: &str) -> Option<u64> {
        self.get(run_id).map(|h| h.generation)
    }

    fn own(&self, run_id: &str, generation: u64) -> Option<&RunHandles> {
        self.get(run_id).filter(|h| h.generation == generation)
    }

    fn own_mut(&mut self, run_id: &str, generation: u64) -> Option<&mut RunHandles> {
        self.get_mut(run_id).filter(|h| h.generation == generation)
    }

    fn remove_own(&mut self, run_id: &str, generation: u64) -> Option<RunHandles> {
        if self.generation_of(run_id) != Some(generation) {
            return None;
        }
        self.remove(run_id)
    }

    fn register(&mut self, run_id: String, handles: RunHandles) -> Result<(), String> {
        if self.contains_key(&run_id) {
            // Dropping the handles kills the sidecar (`kill_on_drop`); its group goes first.
            if let Some(pgid) = handles.pgid {
                crate::runs::sidecar::kill_process_group(pgid);
            }
            return Err("Run already has an active subprocess".into());
        }
        self.insert(run_id, handles);
        Ok(())
    }
}

/// A Stop's wait, bound to the generation it began on: its later wait and
/// kill leave a newer generation's entry and process alone.
pub(crate) struct StopWait {
    pub ack: oneshot::Receiver<()>,
    pub generation: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_spawn_gets_a_greater_generation() {
        let (start, first_resume, second_resume) = (next(), next(), next());
        assert!(start < first_resume && first_resume < second_resume);
    }

    #[test]
    fn an_absent_run_has_no_generation() {
        let mut reg: HashMap<String, RunHandles> = HashMap::new();
        assert_eq!(reg.generation_of("gen-none"), None);
        assert!(reg.own("gen-none", 1).is_none());
        assert!(reg.own_mut("gen-none", 1).is_none());
        assert!(reg.remove_own("gen-none", 1).is_none());
    }

    /// Every spawn site takes a generation and hands it to the drain it spawns.
    #[test]
    fn every_spawn_site_takes_a_generation() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs/log_page.rs"), include_str!("../commands/runs/log_records.rs"), include_str!("../commands/runs/trash_ops.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        assert_eq!(src.matches("let generation = crate::runs::generation::next();").count(), 3);
        assert_eq!(src.matches("tokio::spawn(drain_sidecar(").count(), 3);
    }

    // The stand-in sidecar is `cat`, which Windows does not ship.
    #[cfg(unix)]
    mod live {
        use super::super::*;
        use crate::commands::runs::{begin_stop, finish_stop, StopOutcome, StopStart};
        use crate::runs::bg_tasks::stop_tests::insert_live;
        use crate::runs::TurnGate;
        use std::time::Duration;

        #[tokio::test]
        async fn another_generation_reads_as_absent() {
            let registry = crate::runs::new_registry();
            let _out = insert_live(&registry, "gen-own", TurnGate::default()).await;
            registry.lock().await.get_mut("gen-own").unwrap().generation = 8;
            let mut reg = registry.lock().await;
            assert_eq!(reg.generation_of("gen-own"), Some(8));
            assert!(reg.own("gen-own", 7).is_none());
            assert!(reg.own_mut("gen-own", 7).is_none());
            assert!(reg.remove_own("gen-own", 7).is_none());
            assert!(reg.contains_key("gen-own"), "left in place");
            assert!(reg.own("gen-own", 8).is_some());
            assert!(reg.remove_own("gen-own", 8).is_some());
            assert!(reg.is_empty());
        }

        /// A second insert over a live entry: refused, the live entry is kept
        /// and the refused sidecar is killed, not left running unowned.
        #[tokio::test]
        async fn register_refuses_a_live_entry() {
            let registry = crate::runs::new_registry();
            let _live = insert_live(&registry, "gen-reg", TurnGate::default()).await;
            registry.lock().await.get_mut("gen-reg").unwrap().generation = 30;
            let spare = crate::runs::new_registry();
            let mut refused_out = insert_live(&spare, "gen-reg", TurnGate::default()).await;
            let refused = spare.lock().await.remove("gen-reg").unwrap();

            let mut reg = registry.lock().await;
            assert_eq!(reg.register("gen-reg".into(), refused), Err("Run already has an active subprocess".into()));
            let live = reg.get_mut("gen-reg").expect("the live entry stays");
            assert_eq!(live.generation, 30);
            assert!(live.child.try_wait().unwrap().is_none(), "the live process is untouched");
            let eof = tokio::time::timeout(Duration::from_secs(1), refused_out.next_line()).await;
            assert!(matches!(eof, Ok(Ok(None))), "the refused sidecar was killed: {eof:?}");

            let fresh = insert_live(&spare, "gen-new", TurnGate::default()).await;
            let handles = spare.lock().await.remove("gen-new").unwrap();
            assert_eq!(reg.register("gen-new".into(), handles), Ok(()));
            assert!(reg.contains_key("gen-new"));
            drop(fresh);
        }

        /// A Stop began on generation N; N's turn ended and N left, and a
        /// resume registered N+1 before the Stop's wait ran out. The Stop is
        /// over: N+1 is neither killed nor removed.
        #[tokio::test]
        async fn a_stop_leaves_the_next_generation_alone() {
            let registry = crate::runs::new_registry();
            let _old = insert_live(&registry, "gen-stop", TurnGate { busy: true, ..Default::default() }).await;
            registry.lock().await.get_mut("gen-stop").unwrap().generation = 20;
            let StopStart::Waiting(wait) = begin_stop(&registry, "gen-stop").await else {
                panic!("a turn is running: the stop waits for it");
            };
            assert_eq!(wait.generation, 20);
            {
                let mut reg = registry.lock().await;
                assert!(reg.get_mut("gen-stop").unwrap().turn_gate.stop_turn_ended());
                reg.remove("gen-stop");
            }
            let _new = insert_live(&registry, "gen-stop", TurnGate::default()).await;
            registry.lock().await.get_mut("gen-stop").unwrap().generation = 21;

            assert_eq!(finish_stop(&registry, "gen-stop", wait, Duration::from_millis(200)).await, StopOutcome::Ended);
            let mut reg = registry.lock().await;
            let next = reg.get_mut("gen-stop").expect("the next generation stays registered");
            assert_eq!(next.generation, 21);
            assert!(next.child.try_wait().unwrap().is_none(), "the next generation's process is not killed");
        }
    }
}
