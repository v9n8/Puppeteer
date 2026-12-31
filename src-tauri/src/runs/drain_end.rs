//! The end of a run's drain (`sidecar::drain_sidecar`): the follow-ups that
//! never started, how its process exited, and the run's final row.
//!
//! Each step is scoped to the drain's sidecar generation (`generation`). A
//! Stop removes the entry and a resume can register the run's next process
//! before an older drain gets here; that drain then leaves the entry, the
//! next process and the run row alone, and announces nothing.

use std::collections::HashMap;
use std::path::Path;
use std::process::ExitStatus;

use crate::runs::final_write::{FinalWrite, BACKOFF};
use crate::runs::finishing::DrainLife;
use crate::runs::generation::RegistryGen;
use crate::runs::{RunHandles, RunRegistry};

type Map = HashMap<String, RunHandles>;

/// Follow-ups that can never start now: its own entry's queue (taken) plus
/// the count a Stop parked for its generation.
pub(crate) fn lost_follow_ups(reg: &mut Map, run_id: &str, generation: u64) -> usize {
    reg.own_mut(run_id, generation)
        .map(|h| std::mem::take(&mut h.turn_gate.queued).len())
        .unwrap_or(0)
        + crate::runs::queued_lost::take(run_id, generation)
}

/// One poll of its own process' exit. `Some(status)`: settled (`Some(None)`
/// when the entry is absent or another generation's). None: not exited yet.
pub(crate) fn poll_exit(reg: &mut Map, run_id: &str, generation: u64) -> Option<Option<ExitStatus>> {
    match reg.own_mut(run_id, generation) {
        Some(h) => h.child.try_wait().ok().flatten().map(Some),
        None => Some(None), // cancelled: removed by cancel_run
    }
}

/// `runs.end_reason` of a run whose engine exited in the middle of a turn,
/// without that turn's `result` and without an error.
pub(crate) const NO_RESULT: &str = "no_result";
/// The run log's line for that end.
pub(crate) const NO_RESULT_NOTICE: &str = "⚠ The session ended in the middle of a turn without a result.";

/// What the drain saw of the session's end.
pub(crate) struct ExitFacts<'a> {
    pub unresolved_error: bool,
    /// Main-thread turn content came after the last `result` (the turn was cut).
    pub mid_turn: bool,
    pub closed_code: Option<i64>,
    pub closed_signal: Option<&'a str>,
    pub exit_status: Option<ExitStatus>,
    /// An unattended limit stopped the turn and no later turn succeeded:
    /// its `end_reason` (`unattended::LimitStop`).
    pub limit_stop: Option<&'static str>,
}

/// A tail that owns its run: the status for `run:done`. Holding it keeps the
/// run's claims waiting (`finishing`), so drop it once `run:done` is out.
pub(crate) struct Settled {
    pub status: &'static str,
    /// Set by the drain only for a cut turn ([`NO_RESULT`]) or a limit stop.
    pub end_reason: Option<&'static str>,
    _life: DrainLife,
}

/// The run's final status and the `end_reason` the drain adds: as
/// `final_run_status`, except a cut turn that would read `done` ends
/// `failed` / [`NO_RESULT`], and a `failed` run an unattended limit stopped
/// gets that limit's reason. Cancelled (a Stop wins over the limit) or failed
/// otherwise: unchanged, no reason.
pub(crate) fn final_end(was_cancelled: bool, f: &ExitFacts<'_>) -> (&'static str, Option<&'static str>) {
    let status = super::sidecar::final_run_status(was_cancelled, f.unresolved_error, f.closed_code, f.closed_signal, f.exit_status);
    match (status, f.limit_stop) {
        ("failed", Some(limit)) => ("failed", Some(limit)),
        ("done", _) if f.mid_turn => ("failed", Some(NO_RESULT)),
        _ => (status, None),
    }
}

/// The run's final row. The registry lock is held only for the
/// generation-checked remove, the claim snapshot and the start of the tail
/// (`finishing`); the database is read and written after it. None: a newer
/// session owns the run, so nothing is removed or written and the caller
/// announces nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn settle(
    life: DrainLife,
    registry: &RunRegistry,
    db: &sqlx::SqlitePool,
    run_id: &str,
    generation: u64,
    facts: &ExitFacts<'_>,
    log_path: &Path,
    remote_bus: Option<&crate::remote::RemoteBus>,
) -> Option<Settled> {
    let (stopping, claimed_at, tail_at) = {
        let mut reg = registry.lock().await;
        // Cancelled iff the entry was already removed by cancel_run (not by an
        // account switch), or a Stop ended the session by interrupting its turn.
        let stopping = match reg.generation_of(run_id) {
            Some(g) if g != generation => return None,
            Some(_) => reg.remove(run_id).map(|h| h.turn_gate.stopping),
            None => None,
        };
        // No claim starts from here on, so this snapshot stays true. The next
        // start / resume may have claimed the run once this entry was gone. A
        // turn it marked running started after its claim: that turn is not
        // this drain's to end. Before its mark the write goes ahead, and the
        // mark lands after it.
        life.enter_tail();
        (stopping, super::claim::taken_after(&reg, run_id, generation), chrono::Utc::now().to_rfc3339())
    };
    let was_cancelled = super::account_switch::ended_as_cancelled(db, run_id, stopping).await;
    let (final_status, end_reason) = final_end(was_cancelled, facts);
    let write = FinalWrite {
        status: final_status,
        finished_at: crate::conductor::turn_key::exit_stamp(run_id, final_status),
        output_path: log_path.to_string_lossy().into_owned(),
        guard_at: claimed_at.clone().unwrap_or(tail_at),
        end_reason,
    };
    match super::final_write::first_try(db, run_id, &write).await {
        Some(r) if claimed_at.is_some() && r.rows_affected() == 0 => return None,
        Some(_) => {}
        // `run:done` still goes out with the status known here; the row
        // catches up in the background.
        None => {
            let (db, registry) = (db.clone(), registry.clone());
            super::final_write::spawn_retry(db, registry, life.table(), run_id.to_string(), generation, write, &BACKOFF, remote_bus.cloned());
        }
    }
    Some(Settled { status: final_status, end_reason, _life: life })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::busy_db_tests::{busy_db, install_status_switch, refuse_status_writes};
    use std::time::Duration;

    const CLEAN: ExitFacts<'static> = ExitFacts {
        unresolved_error: false,
        mid_turn: false,
        closed_code: None,
        closed_signal: None,
        exit_status: None,
        limit_stop: None,
    };
    /// What the drain hands over after an unattended limit stopped the turn.
    const LIMITED: ExitFacts<'static> =
        ExitFacts { unresolved_error: true, limit_stop: Some(crate::runs::unattended::TURNS_END_REASON), ..CLEAN };
    const CUT: ExitFacts<'static> = ExitFacts { mid_turn: true, ..CLEAN };

    async fn db() -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn running_row(db: &sqlx::SqlitePool, run_id: &str) {
        sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES (?, 'p1', 'session', 'running', 'claude', 'c')")
            .bind(run_id)
            .execute(db)
            .await
            .unwrap();
    }

    async fn row(db: &sqlx::SqlitePool, run_id: &str) -> (String, Option<String>) {
        sqlx::query_as("SELECT status, finished_at FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    /// The drain's tail for `generation`, from its life's start; the tail
    /// ends (claims released) when this returns.
    async fn settle_now(registry: &RunRegistry, db: &sqlx::SqlitePool, run_id: &str, generation: u64) -> Option<&'static str> {
        let life = crate::runs::finishing::begin(registry, run_id, generation).await;
        settle(life, registry, db, run_id, generation, &CLEAN, Path::new("/tmp/de.log"), None).await.map(|end| end.status)
    }

    /// As [`settle_now`] with `facts`: the status and the drain's end reason.
    async fn settle_with(
        registry: &RunRegistry,
        db: &sqlx::SqlitePool,
        run_id: &str,
        generation: u64,
        facts: &ExitFacts<'_>,
    ) -> Option<(&'static str, Option<&'static str>)> {
        let life = crate::runs::finishing::begin(registry, run_id, generation).await;
        settle(life, registry, db, run_id, generation, facts, Path::new("/tmp/de.log"), None).await.map(|end| (end.status, end.end_reason))
    }

    async fn end_reason(db: &sqlx::SqlitePool, run_id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT end_reason FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    /// A cut turn fails only a run that would read `done`; a Stop, an error
    /// or a bad close keep their status and get no reason. Without a cut turn
    /// it is `final_run_status` (a turn that got its `result`, too).
    #[test]
    fn a_cut_turn_fails_only_a_run_that_would_read_done() {
        let closed_ok = ExitFacts { closed_code: Some(0), ..CUT };
        assert_eq!(final_end(false, &CUT), ("failed", Some(NO_RESULT)));
        assert_eq!(final_end(false, &closed_ok), ("failed", Some(NO_RESULT)));
        assert_eq!(final_end(true, &CUT), ("cancelled", None));
        for failed in [
            ExitFacts { unresolved_error: true, ..CUT },
            ExitFacts { closed_code: Some(1), ..CUT },
            ExitFacts { closed_signal: Some("SIGTERM"), ..CUT },
        ] {
            assert_eq!(final_end(false, &failed), ("failed", None));
        }
        for whole in [
            CLEAN,
            ExitFacts { closed_code: Some(0), ..CLEAN },
            ExitFacts { unresolved_error: true, ..CLEAN },
            ExitFacts { closed_code: Some(1), ..CLEAN },
            ExitFacts { closed_signal: Some("SIGTERM"), ..CLEAN },
        ] {
            for cancelled in [false, true] {
                let today = crate::runs::sidecar::final_run_status(
                    cancelled,
                    whole.unresolved_error,
                    whole.closed_code,
                    whole.closed_signal,
                    whole.exit_status,
                );
                assert_eq!(final_end(cancelled, &whole), (today, None));
            }
        }
    }

    /// A turn an unattended limit stopped ends `failed` with that limit's
    /// reason, cut or not; a Stop still reads `cancelled` with none; a clean
    /// exit gets none (both are cleared together, so it cannot carry one).
    #[test]
    fn an_unattended_limit_names_a_failed_end_only() {
        use crate::runs::unattended::TIME_END_REASON;
        let time = ExitFacts { unresolved_error: true, limit_stop: Some(TIME_END_REASON), ..CLEAN };
        assert_eq!(final_end(false, &time), ("failed", Some("unattended_time")));
        assert_eq!(final_end(false, &ExitFacts { mid_turn: true, ..time }), ("failed", Some("unattended_time")));
        assert_eq!(final_end(false, &ExitFacts { closed_signal: Some("SIGKILL"), ..LIMITED }), ("failed", Some("unattended_turns")));
        assert_eq!(final_end(true, &time), ("cancelled", None));
        assert_eq!(final_end(true, &LIMITED), ("cancelled", None));
        assert_eq!(final_end(false, &ExitFacts { limit_stop: Some(TIME_END_REASON), ..CLEAN }), ("done", None));
    }

    /// A cut turn whose entry a Stop or a quota stop already removed ends
    /// `cancelled`, and the quota stop's reason stays on the row.
    #[tokio::test]
    async fn a_stopped_cut_turn_is_cancelled_and_keeps_its_reason() {
        let db = db().await;
        running_row(&db, "de-cut-quota").await;
        sqlx::query("UPDATE runs SET end_reason = 'quota' WHERE id = 'de-cut-quota'").execute(&db).await.unwrap();
        let registry = crate::runs::new_registry();
        assert_eq!(settle_with(&registry, &db, "de-cut-quota", 1, &CUT).await, Some(("cancelled", None)));
        assert_eq!(row(&db, "de-cut-quota").await.0, "cancelled");
        assert_eq!(end_reason(&db, "de-cut-quota").await.as_deref(), Some("quota"));
    }

    /// With no process registered (a Stop removed it, no resume), the drain
    /// ends the run `cancelled`, as before.
    #[tokio::test]
    async fn an_absent_entry_ends_the_run_cancelled() {
        let db = db().await;
        running_row(&db, "de-absent").await;
        let registry = crate::runs::new_registry();
        assert_eq!(poll_exit(&mut *registry.lock().await, "de-absent", 1), Some(None));
        assert_eq!(lost_follow_ups(&mut *registry.lock().await, "de-absent", 1), 0);
        let status = settle_now(&registry, &db, "de-absent", 1).await;
        assert_eq!(status, Some("cancelled"));
        let (status, finished_at) = row(&db, "de-absent").await;
        assert_eq!(status, "cancelled");
        assert!(finished_at.is_some());
    }

    async fn start_turn(db: &sqlx::SqlitePool, run_id: &str) {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        sqlx::query("UPDATE runs SET started_at = ? WHERE id = ?")
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(run_id)
            .execute(db)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    /// A Stop removed the entry, a resume claimed the run and marked its new
    /// turn running before the old drain's tail: the tail writes nothing and
    /// announces nothing.
    #[tokio::test]
    async fn a_claimed_and_marked_run_keeps_its_new_turn() {
        let db = db().await;
        running_row(&db, "de-claimed").await;
        let registry = crate::runs::new_registry();
        let old = crate::runs::generation::next();
        let _resume = crate::runs::claim::take(&registry, "de-claimed").await.unwrap();
        start_turn(&db, "de-claimed").await;
        assert_eq!(settle_now(&registry, &db, "de-claimed", old).await, None);
        assert_eq!(row(&db, "de-claimed").await, ("running".to_string(), None));
    }

    /// Claimed but not marked yet (or refused later): the old turn still gets
    /// its final row, and the resume's mark lands after it.
    #[tokio::test]
    async fn a_claim_before_the_mark_keeps_the_final_write() {
        let db = db().await;
        running_row(&db, "de-early").await;
        start_turn(&db, "de-early").await;
        let registry = crate::runs::new_registry();
        let old = crate::runs::generation::next();
        let _resume = crate::runs::claim::take(&registry, "de-early").await.unwrap();
        assert_eq!(settle_now(&registry, &db, "de-early", old).await, Some("cancelled"));
        let (status, finished_at) = row(&db, "de-early").await;
        assert_eq!(status, "cancelled");
        assert!(finished_at.is_some());
    }

    /// A Stop during the start's tail (its snapshot), the start still holding
    /// its claim: that claim is the drain's own session's, so the drain still
    /// ends its turn.
    #[tokio::test]
    async fn the_own_starts_claim_keeps_the_final_write() {
        let db = db().await;
        running_row(&db, "de-own-claim").await;
        let registry = crate::runs::new_registry();
        let _start = crate::runs::claim::take(&registry, "de-own-claim").await.unwrap();
        start_turn(&db, "de-own-claim").await;
        let own = crate::runs::generation::next();
        assert_eq!(settle_now(&registry, &db, "de-own-claim", own).await, Some("cancelled"));
        assert_eq!(row(&db, "de-own-claim").await.0, "cancelled");
    }

    /// A busy database at the turn's end: the final write waits for it with
    /// the registry free, so every other run's send, Stop and answer go on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn settle_leaves_the_registry_free_during_its_write() {
        let mut busy = busy_db(Duration::from_secs(5)).await;
        running_row(&busy.db, "de-busy").await;
        let registry = crate::runs::new_registry();
        busy.hold().await;
        let tail = tokio::spawn({
            let (registry, db) = (registry.clone(), busy.db.clone());
            async move { settle_now(&registry, &db, "de-busy", 20).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let free = tokio::time::timeout(Duration::from_millis(300), registry.lock()).await;
        assert!(free.is_ok(), "the registry is free while the write waits");
        drop(free);
        assert!(!tail.is_finished(), "still waiting on the database");
        busy.release().await;
        let status = tokio::time::timeout(Duration::from_secs(5), tail).await.expect("written").unwrap();
        assert_eq!(status, Some("cancelled"));
        assert_eq!(row(&busy.db, "de-busy").await.0, "cancelled");
    }

    /// A write that fails after the short retry: `run:done` still gets the
    /// status, the write is parked as pending and lands in the background.
    #[tokio::test]
    async fn settle_hands_a_failed_write_to_the_retry() {
        let db = db().await;
        running_row(&db, "de-retry").await;
        install_status_switch(&db).await;
        refuse_status_writes(&db, true).await;
        let registry = crate::runs::new_registry();
        assert_eq!(settle_now(&registry, &db, "de-retry", 22).await, Some("cancelled"));
        assert_eq!(row(&db, "de-retry").await.0, "running");
        let parked = crate::runs::finishing::pending(&*registry.lock().await, "de-retry");
        assert_eq!(parked.map(|(g, w)| (g, w.status)), Some((22, "cancelled")));
        refuse_status_writes(&db, false).await;
        let landed = tokio::time::timeout(Duration::from_secs(3), async {
            while row(&db, "de-retry").await.0 == "running" {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(landed.is_ok(), "the first retry (1 s) lands it");
        let (status, finished_at) = row(&db, "de-retry").await;
        assert_eq!(status, "cancelled");
        assert!(finished_at.is_some());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(crate::runs::finishing::pending(&*registry.lock().await, "de-retry").is_none());
    }

    /// The tail announces nothing unless `settle` says the run is its own:
    /// its stale branch returns before the unread mark, the phone's `Done`,
    /// `run:done` and the conductor's notice; no registry access in the drain
    /// bypasses the generation.
    #[test]
    fn the_drain_announces_only_its_own_end() {
        let src = include_str!("sidecar.rs").replace("\r\n", "\n");
        let b = &src[src.find("pub async fn drain_sidecar(").unwrap()..];
        let b = &b[..b.find("\n}\n").unwrap()];
        let b = &format!("{b}{}", concat!(include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n"));
        let settle = b.find("super::drain_end::settle(").expect("settle");
        let stale = &b[settle..];
        let ret = stale.find("return;").expect("stale return");
        assert!(stale[..ret].contains("else {"), "{}", &stale[..ret]);
        for after in ["unread::mark_finished_unread(", "RemoteRunEvent::Done", "run:done:", "notify_run_finished("] {
            let at = b.find(after).unwrap_or_else(|| panic!("{after}"));
            assert!(settle + ret < at, "{after} comes after the stale return");
        }
        assert!(!b.contains("UPDATE runs SET status"), "the final write lives here");
        for unscoped in [".get(&run_id)", ".get_mut(&run_id)", ".remove(&run_id)"] {
            assert!(!b.contains(unscoped), "unscoped registry access: {unscoped}");
        }
        assert!(b.contains("crate::runs::permission::clear_pending(&run_id, generation);"));
    }

    // The stand-in sidecars are `cat` and `false`, which Windows does not ship.
    #[cfg(unix)]
    mod live {
        use super::*;
        use crate::runs::bg_tasks::stop_tests::insert_live;
        use crate::runs::{QueuedPrompt, TurnGate};

        fn queued(n: usize) -> TurnGate {
            let mut gate = TurnGate { busy: true, ..Default::default() };
            for i in 0..n {
                gate.queued.push_back(QueuedPrompt { text: format!("f{i}"), images: Vec::new(), quote_set: None, sender: None });
            }
            gate
        }

        async fn set_generation(registry: &RunRegistry, run_id: &str, generation: u64) {
            registry.lock().await.get_mut(run_id).unwrap().generation = generation;
        }

        /// Generation N's tail, with N+1 registered: N+1's entry, input and
        /// turn gate stay as they are, the run row stays `running`, and the
        /// caller is told to announce nothing.
        #[tokio::test]
        async fn a_stale_tail_leaves_the_next_session_and_its_row() {
            let db = db().await;
            running_row(&db, "de-stale").await;
            let registry = crate::runs::new_registry();
            let _out = insert_live(&registry, "de-stale", queued(2)).await;
            set_generation(&registry, "de-stale", 11).await;

            assert_eq!(settle_now(&registry, &db, "de-stale", 10).await, None);
            assert!(!crate::runs::finishing::drain_alive(&*registry.lock().await, "de-stale"), "no tail left behind");
            let reg = registry.lock().await;
            let next = reg.get("de-stale").expect("still registered");
            assert_eq!(next.generation, 11);
            assert!(next.stdin.is_some());
            assert!(next.turn_gate.busy && next.turn_gate.queued.len() == 2);
            drop(reg);
            assert_eq!(row(&db, "de-stale").await, ("running".to_string(), None));
        }

        /// Its own entry: removed and the row written, `done`, or `cancelled`
        /// when a Stop ended the session.
        #[tokio::test]
        async fn its_own_tail_removes_the_entry_and_writes_the_row() {
            let db = db().await;
            for (run_id, stopping, want) in [("de-own", false, "done"), ("de-own-stop", true, "cancelled")] {
                running_row(&db, run_id).await;
                let registry = crate::runs::new_registry();
                let _out = insert_live(&registry, run_id, TurnGate { stopping, ..Default::default() }).await;
                set_generation(&registry, run_id, 12).await;
                assert_eq!(settle_now(&registry, &db, run_id, 12).await, Some(want));
                assert!(registry.lock().await.is_empty());
                let (status, finished_at) = row(&db, run_id).await;
                assert_eq!(status, want);
                assert!(finished_at.is_some());
            }
        }

        /// Its own entry, the engine gone mid-turn with code 0: `failed` with
        /// the reason on the row; a Stop still reads `cancelled` with no
        /// reason; a turn that got its `result` reads `done`. A limit stop
        /// likewise: `failed` with the limit's reason, unless stopped.
        #[tokio::test]
        async fn its_own_cut_turn_fails_unless_stopped() {
            let db = db().await;
            let closed_ok = ExitFacts { closed_code: Some(0), ..CUT };
            for (run_id, stopping, facts, want, reason) in [
                ("de-cut", false, &closed_ok, ("failed", Some(NO_RESULT)), Some("no_result")),
                ("de-cut-stop", true, &closed_ok, ("cancelled", None), None),
                ("de-whole", false, &CLEAN, ("done", None), None),
                ("de-limit", false, &LIMITED, ("failed", Some("unattended_turns")), Some("unattended_turns")),
                ("de-limit-stop", true, &LIMITED, ("cancelled", None), None),
            ] {
                running_row(&db, run_id).await;
                let registry = crate::runs::new_registry();
                let _out = insert_live(&registry, run_id, TurnGate { stopping, ..Default::default() }).await;
                set_generation(&registry, run_id, 17).await;
                assert_eq!(settle_with(&registry, &db, run_id, 17, facts).await, Some(want), "{run_id}");
                let (status, finished_at) = row(&db, run_id).await;
                assert_eq!(status, want.0, "{run_id}");
                assert!(finished_at.is_some());
                assert_eq!(end_reason(&db, run_id).await.as_deref(), reason, "{run_id}");
            }
        }

        /// A limit stop never replaces a reason already on the row.
        #[tokio::test]
        async fn a_limit_stop_keeps_an_earlier_reason() {
            let db = db().await;
            running_row(&db, "de-limit-kept").await;
            sqlx::query("UPDATE runs SET end_reason = 'quota' WHERE id = 'de-limit-kept'").execute(&db).await.unwrap();
            let registry = crate::runs::new_registry();
            let _out = insert_live(&registry, "de-limit-kept", TurnGate::default()).await;
            set_generation(&registry, "de-limit-kept", 18).await;
            assert_eq!(settle_with(&registry, &db, "de-limit-kept", 18, &LIMITED).await.map(|end| end.0), Some("failed"));
            assert_eq!(row(&db, "de-limit-kept").await.0, "failed");
            assert_eq!(end_reason(&db, "de-limit-kept").await.as_deref(), Some("quota"));
        }

        /// Run A's tail waits on a busy database; run B's follow-up is
        /// written to its sidecar meanwhile (the registry part of `send`).
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn another_runs_send_is_not_blocked_by_a_busy_tail() {
            let mut busy = busy_db(Duration::from_secs(5)).await;
            running_row(&busy.db, "de-tail-a").await;
            let registry = crate::runs::new_registry();
            let mut echo = insert_live(&registry, "de-send-b", TurnGate::default()).await;
            busy.hold().await;
            let tail = tokio::spawn({
                let (registry, db) = (registry.clone(), busy.db.clone());
                async move { settle_now(&registry, &db, "de-tail-a", 21).await }
            });
            tokio::time::sleep(Duration::from_millis(50)).await;
            let sent = tokio::time::timeout(
                Duration::from_millis(300),
                crate::commands::runs::write_run_stdin(&registry, "de-send-b", "x\n", "not accepting"),
            )
            .await;
            assert_eq!(sent.expect("not blocked by A's tail"), Ok(crate::runs::stdin_writer::SendOutcome::Written));
            let line = tokio::time::timeout(Duration::from_secs(2), echo.next_line()).await.expect("echoed");
            assert_eq!(line.unwrap().as_deref(), Some("x"));
            assert!(!tail.is_finished(), "A still waits on the database");
            busy.release().await;
            assert_eq!(tokio::time::timeout(Duration::from_secs(5), tail).await.expect("written").unwrap(), Some("cancelled"));
        }

        /// N+1's queued follow-ups are not N's to report, nor is a count
        /// parked for N+1; N's own parked count is told by N.
        #[tokio::test]
        async fn lost_follow_ups_are_counted_per_generation() {
            let registry = crate::runs::new_registry();
            let _out = insert_live(&registry, "de-lost", queued(2)).await;
            set_generation(&registry, "de-lost", 14).await;
            crate::runs::queued_lost::record("de-lost", 13, 3);
            crate::runs::queued_lost::record("de-lost", 14, 1);

            assert_eq!(lost_follow_ups(&mut *registry.lock().await, "de-lost", 13), 3);
            assert_eq!(registry.lock().await.get("de-lost").unwrap().turn_gate.queued.len(), 2);
            assert_eq!(lost_follow_ups(&mut *registry.lock().await, "de-lost", 14), 2 + 1);
        }

        /// N never reads N+1's exit as its own.
        #[tokio::test]
        async fn the_exit_poll_ignores_another_generations_process() {
            let registry = crate::runs::new_registry();
            let _out = insert_live(&registry, "de-exit", TurnGate::default()).await;
            {
                let mut reg = registry.lock().await;
                let h = reg.get_mut("de-exit").unwrap();
                h.child = tokio::process::Command::new("false").kill_on_drop(true).spawn().unwrap();
                h.generation = 16;
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert_eq!(poll_exit(&mut *registry.lock().await, "de-exit", 15), Some(None));
            let own = poll_exit(&mut *registry.lock().await, "de-exit", 16).expect("exited");
            assert!(!own.expect("its status").success());
        }
    }
}
