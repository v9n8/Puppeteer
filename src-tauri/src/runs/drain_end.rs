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

use crate::runs::generation::RegistryGen;
use crate::runs::RunHandles;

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

/// What the drain saw of the session's end.
pub(crate) struct ExitFacts<'a> {
    pub unresolved_error: bool,
    pub closed_code: Option<i64>,
    pub closed_signal: Option<&'a str>,
    pub exit_status: Option<ExitStatus>,
}

/// The run's final row, under the registry lock the drain holds until its
/// `run:done` is out. None: a newer session owns the run, so nothing is
/// removed or written and the caller announces nothing.
pub(crate) async fn settle(
    reg: &mut Map,
    db: &sqlx::SqlitePool,
    run_id: &str,
    generation: u64,
    facts: &ExitFacts<'_>,
    log_path: &Path,
) -> Option<&'static str> {
    // Cancelled iff the entry was already removed by cancel_run (not by an
    // account switch), or a Stop ended the session by interrupting its turn.
    let stopping = match reg.generation_of(run_id) {
        Some(g) if g != generation => return None,
        Some(_) => reg.remove(run_id).map(|h| h.turn_gate.stopping),
        None => None,
    };
    let was_cancelled = super::account_switch::ended_as_cancelled(db, run_id, stopping).await;
    let final_status = super::sidecar::final_run_status(
        was_cancelled,
        facts.unresolved_error,
        facts.closed_code,
        facts.closed_signal,
        facts.exit_status,
    );
    let finished_at = crate::conductor::turn_key::exit_stamp(run_id, final_status);
    // The next start / resume may have claimed the run (`claim`) once this
    // entry was gone. A turn it marked running started after its claim: that
    // turn is not this drain's to end. Before its mark the write goes ahead,
    // and the mark lands after it.
    let claimed_at = super::claim::taken_after(reg, run_id, generation);
    // A turn finishing is not user activity, so it must not float the run in
    // History. last_activity_at is only pinned to the run's existing sort key
    // (old row values) so the new finished_at can't take over the COALESCE.
    let written = crate::runs::db_retry::execute_with_retry("status", run_id, || sqlx::query(
        "UPDATE runs SET status = ?, finished_at = ?, \
         last_activity_at = COALESCE(last_activity_at, finished_at, started_at, created_at, ?), \
         output_path = ? WHERE id = ? AND (? IS NULL OR started_at IS NULL OR started_at <= ?)",
    )
    .bind(final_status)
    .bind(&finished_at)
    .bind(&finished_at)
    .bind(log_path.to_string_lossy().into_owned())
    .bind(run_id)
    .bind(&claimed_at)
    .bind(&claimed_at)
    .execute(db))
    .await;
    if claimed_at.is_some() && written.is_some_and(|r| r.rows_affected() == 0) {
        return None;
    }
    Some(final_status)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN: ExitFacts<'static> =
        ExitFacts { unresolved_error: false, closed_code: None, closed_signal: None, exit_status: None };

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

    /// With no process registered (a Stop removed it, no resume), the drain
    /// ends the run `cancelled`, as before.
    #[tokio::test]
    async fn an_absent_entry_ends_the_run_cancelled() {
        let db = db().await;
        running_row(&db, "de-absent").await;
        let mut reg = Map::new();
        assert_eq!(poll_exit(&mut reg, "de-absent", 1), Some(None));
        assert_eq!(lost_follow_ups(&mut reg, "de-absent", 1), 0);
        let status = settle(&mut reg, &db, "de-absent", 1, &CLEAN, Path::new("/tmp/de.log")).await;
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
        let mut reg = registry.lock().await;
        assert_eq!(settle(&mut reg, &db, "de-claimed", old, &CLEAN, Path::new("/tmp/de.log")).await, None);
        drop(reg);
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
        let mut reg = registry.lock().await;
        assert_eq!(settle(&mut reg, &db, "de-early", old, &CLEAN, Path::new("/tmp/de.log")).await, Some("cancelled"));
        drop(reg);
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
        let mut reg = registry.lock().await;
        assert_eq!(settle(&mut reg, &db, "de-own-claim", own, &CLEAN, Path::new("/tmp/de.log")).await, Some("cancelled"));
        drop(reg);
        assert_eq!(row(&db, "de-own-claim").await.0, "cancelled");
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
        use crate::runs::{QueuedPrompt, RunRegistry, TurnGate};

        fn queued(n: usize) -> TurnGate {
            let mut gate = TurnGate { busy: true, ..Default::default() };
            for i in 0..n {
                gate.queued.push_back(QueuedPrompt { text: format!("f{i}"), images: Vec::new(), quote_set: None });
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

            let mut reg = registry.lock().await;
            assert_eq!(settle(&mut reg, &db, "de-stale", 10, &CLEAN, Path::new("/tmp/de.log")).await, None);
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
                let mut reg = registry.lock().await;
                assert_eq!(settle(&mut reg, &db, run_id, 12, &CLEAN, Path::new("/tmp/de.log")).await, Some(want));
                assert!(reg.is_empty());
                drop(reg);
                let (status, finished_at) = row(&db, run_id).await;
                assert_eq!(status, want);
                assert!(finished_at.is_some());
            }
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
