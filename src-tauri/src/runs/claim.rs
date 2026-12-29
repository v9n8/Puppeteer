//! One start, resume, rewind, fork or side-chat close of a run at a time. Each of
//! them read the run's status and then acted on it, so two resumes racing (the
//! composer and a conductor wake) both passed the "already active" check, both
//! marked the row `running` and both spawned a sidecar, the second registry
//! insert orphaning the first CLI. A rewind or fork rewriting the run's files
//! and log could be raced by a resume starting on them.
//!
//! Start and resume take a [`RunClaim`] as their first statement; rewind, fork
//! and a side chat's close take it before they touch the run. Each holds it to
//! its end. It is taken under the registry lock and refused while the run is
//! registered or claimed by another path. The `running` mark is conditional
//! too ([`won`]), so exactly one caller changes the row.
//!
//! Claims are kept per registry (tests build their own and reuse run ids),
//! keyed by the address of its map. A claim keeps its registry alive, so that
//! address cannot be reused while the claim is held.

use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, OnceLock};

use sqlx::sqlite::SqliteQueryResult;

use crate::runs::account_switch::Engine;
use crate::runs::{RunHandles, RunRegistry};

type Map = HashMap<String, RunHandles>;
type Key = (usize, String);

/// The loser's error: what a resume of a running run always answered.
pub(crate) const ALREADY_ACTIVE: &str = "Run is already active";

struct Taken {
    /// RFC 3339 UTC from chrono, like `started_at`, so the two compare as text.
    at: String,
    /// The generation the next sidecar spawn would get when it was taken.
    next_generation: u64,
    /// A Stop found no registry entry while this claim was held: the launch
    /// holding it must not start the run (`launch_cancel`).
    cancelled: bool,
    /// The account the launch resolved ([`RunClaim::set_accounts`]): a delete
    /// of it waits for this launch. None until then, and for a rewind, fork or
    /// side-chat close.
    claude_account: Option<String>,
    codex_account: Option<String>,
}

fn claims() -> &'static StdMutex<HashMap<Key, Taken>> {
    static CLAIMS: OnceLock<StdMutex<HashMap<Key, Taken>>> = OnceLock::new();
    CLAIMS.get_or_init(Default::default)
}

pub(super) fn table_of(reg: &Map) -> usize {
    reg as *const Map as usize
}

/// Held for a whole start / resume / rewind / fork / side-chat close; dropping it releases the run.
pub(crate) struct RunClaim {
    table: usize,
    run_id: String,
    _registry: RunRegistry,
}

impl RunClaim {
    /// A Stop reached this launch before its registry insert ([`cancel_launch`]).
    pub(crate) fn cancelled(&self) -> bool {
        let claims = claims().lock().unwrap_or_else(|e| e.into_inner());
        claims.get(&(self.table, self.run_id.clone())).is_some_and(|t| t.cancelled)
    }

    /// The accounts the start or resume resolved: a delete of either now waits
    /// for this launch, which is not in the registry yet.
    pub(crate) fn set_accounts(&self, claude: Option<&str>, codex: Option<&str>) {
        let mut claims = claims().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = claims.get_mut(&(self.table, self.run_id.clone())) {
            t.claude_account = claude.map(Into::into);
            t.codex_account = codex.map(Into::into);
        }
    }
}

impl Drop for RunClaim {
    fn drop(&mut self) {
        let key = (self.table, std::mem::take(&mut self.run_id));
        claims().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    }
}

/// Claims `run_id`; refused while it has a registry entry or another claim.
/// Waits while a drain of the run is in its tail (`finishing`).
pub(crate) async fn take(registry: &RunRegistry, run_id: &str) -> Result<RunClaim, String> {
    // Under the registry lock: ordered against every insert and against the
    // remove that starts a drain's tail. That tail writes the final row and
    // emits `run:done` unlocked, so the claim waits for its end.
    let reg = loop {
        let ended = super::finishing::tail_done().notified();
        tokio::pin!(ended);
        ended.as_mut().enable();
        let reg = registry.lock().await;
        if !super::finishing::tail_running(&reg, run_id) {
            break reg;
        }
        drop(reg);
        ended.await;
    };
    let key = (table_of(&reg), run_id.to_string());
    // A rewind, fork or any other claimant: a warm process of the run closes.
    super::warm_idle::discard_in(key.0, run_id);
    let mut claims = claims().lock().unwrap_or_else(|e| e.into_inner());
    if reg.contains_key(run_id) || claims.contains_key(&key) {
        return Err(ALREADY_ACTIVE.into());
    }
    let taken = Taken {
        at: chrono::Utc::now().to_rfc3339(),
        next_generation: super::generation::peek(),
        cancelled: false,
        claude_account: None,
        codex_account: None,
    };
    claims.insert(key.clone(), taken);
    Ok(RunClaim { table: key.0, run_id: key.1, _registry: registry.clone() })
}

/// When the run was claimed after the sidecar of `generation` spawned (by the
/// next start / resume / rewind / fork). None: unclaimed, or claimed by the
/// start or resume that spawned it, still in its tail. Called under the lock.
pub(crate) fn taken_after(reg: &Map, run_id: &str, generation: u64) -> Option<String> {
    let claims = claims().lock().unwrap_or_else(|e| e.into_inner());
    let taken = claims.get(&(table_of(reg), run_id.to_string()))?;
    (taken.next_generation > generation).then(|| taken.at.clone())
}

/// A Stop found no live entry for `run_id`: flags the launch holding its claim,
/// if any (false: none). Called under the registry lock, which the launch's
/// insert decides under too, so the Stop either finds the entry or the flag
/// is set before the insert. Dies with the claim: a later launch starts clean.
pub(crate) fn cancel_launch(reg: &Map, run_id: &str) -> bool {
    let mut claims = claims().lock().unwrap_or_else(|e| e.into_inner());
    let Some(taken) = claims.get_mut(&(table_of(reg), run_id.to_string())) else { return false };
    taken.cancelled = true;
    true
}

/// Under the registry lock: the launch holding `run_id`'s claim was stopped.
pub(crate) fn cancelled_in(reg: &Map, run_id: &str) -> bool {
    let claims = claims().lock().unwrap_or_else(|e| e.into_inner());
    claims.get(&(table_of(reg), run_id.to_string())).is_some_and(|t| t.cancelled)
}

/// Under the registry lock: the runs of this registry a start, resume, rewind,
/// fork or side chat holds a claim on.
pub(crate) fn claimed_in(reg: &Map) -> Vec<String> {
    let table = table_of(reg);
    let claims = claims().lock().unwrap_or_else(|e| e.into_inner());
    claims.keys().filter(|(t, _)| *t == table).map(|(_, id)| id.clone()).collect()
}

/// Under the registry lock: a start or resume of this registry resolved
/// account `id` of `engine` and is still launching.
pub(crate) fn account_claimed_in(reg: &Map, engine: Engine, id: &str) -> bool {
    let table = table_of(reg);
    let claims = claims().lock().unwrap_or_else(|e| e.into_inner());
    claims.iter().filter(|((t, _), _)| *t == table).any(|(_, taken)| {
        let account = match engine {
            Engine::Claude => &taken.claude_account,
            Engine::Codex => &taken.codex_account,
        };
        account.as_deref() == Some(id)
    })
}

/// The `running` mark of a start or resume (`… AND status != 'running'`):
/// exactly one caller changes the row, the other gets [`ALREADY_ACTIVE`].
pub(crate) fn won(marked: Result<SqliteQueryResult, sqlx::Error>) -> Result<(), String> {
    if marked.map_err(|e| e.to_string())?.rows_affected() == 0 {
        return Err(ALREADY_ACTIVE.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::runs::new_registry;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::Barrier;

    const MARK: &str = "UPDATE runs SET status = 'running' WHERE id = ? AND status != 'running'";

    async fn db_with(run_id: &str, status: &str) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES (?, 'p1', 'session', ?, 'claude', 'c')")
            .bind(run_id)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn status_of(db: &Db, run_id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    async fn mark(db: &Db, run_id: &str) -> Result<(), String> {
        won(sqlx::query(MARK).bind(run_id).execute(db).await)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn racing_claims_have_one_winner() {
        let registry = new_registry();
        let barrier = Arc::new(Barrier::new(8));
        let racers: Vec<_> = (0..8)
            .map(|_| {
                let (registry, barrier) = (registry.clone(), barrier.clone());
                tokio::spawn(async move {
                    barrier.wait().await;
                    take(&registry, "c-race").await
                })
            })
            .collect();
        let mut won = Vec::new();
        for r in racers {
            match r.await.unwrap() {
                Ok(claim) => won.push(claim),
                Err(e) => assert_eq!(e, ALREADY_ACTIVE),
            }
        }
        assert_eq!(won.len(), 1);
        drop(won);
        assert!(take(&registry, "c-race").await.is_ok(), "released with the winner");
    }

    /// Two callers that got past every check: only one changes the row.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_running_mark_has_one_winner() {
        let db = db_with("c-mark", "done").await;
        let barrier = Arc::new(Barrier::new(2));
        let racers: Vec<_> = (0..2)
            .map(|_| {
                let (db, barrier) = (db.clone(), barrier.clone());
                tokio::spawn(async move {
                    barrier.wait().await;
                    mark(&db, "c-mark").await
                })
            })
            .collect();
        let mut results = Vec::new();
        for r in racers {
            results.push(r.await.unwrap());
        }
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
        assert!(results.contains(&Err(ALREADY_ACTIVE.to_string())));
        assert_eq!(status_of(&db, "c-mark").await, "running");
    }

    /// The resume's critical section: claim, status check, mark, spawn.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_racing_resumes_spawn_once() {
        let db = db_with("c-resume", "done").await;
        let registry = new_registry();
        let spawned = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(2));
        let resume = |db: Db, registry: RunRegistry, spawned: Arc<AtomicUsize>, barrier: Arc<Barrier>| async move {
            barrier.wait().await;
            let _claim = take(&registry, "c-resume").await?;
            if status_of(&db, "c-resume").await == "running" {
                return Err(ALREADY_ACTIVE.to_string());
            }
            tokio::task::yield_now().await;
            mark(&db, "c-resume").await?;
            spawned.fetch_add(1, Ordering::SeqCst);
            Ok::<(), String>(())
        };
        let a = tokio::spawn(resume(db.clone(), registry.clone(), spawned.clone(), barrier.clone()));
        let b = tokio::spawn(resume(db.clone(), registry.clone(), spawned.clone(), barrier.clone()));
        let (a, b) = (a.await.unwrap(), b.await.unwrap());
        assert_eq!(spawned.load(Ordering::SeqCst), 1, "{a:?} {b:?}");
        assert!(a.is_ok() != b.is_ok());
    }

    /// A rewind or fork holds the claim while it rewrites the run.
    #[tokio::test]
    async fn a_restore_claim_refuses_a_resume() {
        let registry = new_registry();
        let restoring = take(&registry, "c-restore").await.unwrap();
        assert_eq!(take(&registry, "c-restore").await.err().as_deref(), Some(ALREADY_ACTIVE));
        assert!(take(&new_registry(), "c-restore").await.is_ok(), "another registry is not affected");
        drop(restoring);
        assert!(take(&registry, "c-restore").await.is_ok());
    }

    /// An error before the mark (any `?`) leaves the row as it was and the run claimable.
    #[tokio::test]
    async fn a_failed_resume_releases_its_claim() {
        let db = db_with("c-fail", "done").await;
        let registry = new_registry();
        let resume = async {
            let _claim = take(&registry, "c-fail").await?;
            Err::<(), String>("the assigned account was deleted".into())
        };
        assert!(resume.await.is_err());
        assert_eq!(status_of(&db, "c-fail").await, "done");
        assert!(take(&registry, "c-fail").await.is_ok(), "a retry works");
    }

    #[tokio::test]
    async fn a_lost_mark_releases_the_claim() {
        let db = db_with("c-lost", "running").await;
        let registry = new_registry();
        let claim = take(&registry, "c-lost").await.unwrap();
        assert_eq!(mark(&db, "c-lost").await, Err(ALREADY_ACTIVE.to_string()));
        drop(claim);
        assert!(take(&registry, "c-lost").await.is_ok());
    }

    /// The claim of the start or resume that spawned a sidecar is not newer
    /// than that sidecar; the next one, taken after it spawned, is.
    #[tokio::test]
    async fn only_a_claim_after_the_spawn_is_newer() {
        let registry = new_registry();
        let own = take(&registry, "c-gen").await.unwrap();
        let spawned = super::super::generation::next();
        assert_eq!(taken_after(&*registry.lock().await, "c-gen", spawned), None);
        drop(own);
        let next = take(&registry, "c-gen").await.unwrap();
        assert!(taken_after(&*registry.lock().await, "c-gen", spawned).is_some());
        drop(next);
        assert_eq!(taken_after(&*registry.lock().await, "c-gen", spawned), None);
    }

    /// A Stop that finds no entry flags the launch holding the claim; the
    /// flag dies with that claim, so the next launch starts clean.
    #[tokio::test]
    async fn a_stop_reaches_a_launch_in_flight() {
        use crate::commands::runs::{begin_stop, StopOutcome, StopStart};
        let registry = new_registry();
        assert!(!cancel_launch(&*registry.lock().await, "c-stop"), "nothing to flag");
        let launch = take(&registry, "c-stop").await.unwrap();
        assert!(!launch.cancelled());
        assert!(matches!(begin_stop(&registry, "c-stop").await, StopStart::Done(StopOutcome::NotLive)));
        assert!(launch.cancelled());
        assert!(cancelled_in(&*registry.lock().await, "c-stop"));
        assert!(!cancelled_in(&*new_registry().lock().await, "c-stop"), "another registry is not affected");
        drop(launch);
        let next = take(&registry, "c-stop").await.unwrap();
        assert!(!next.cancelled(), "a new claim carries no old Stop");
        assert!(!cancelled_in(&*registry.lock().await, "c-stop"));
    }

    /// A launch's claim names its account to a delete check until it is dropped.
    #[tokio::test]
    async fn a_launch_holds_its_account_until_dropped() {
        let registry = new_registry();
        let claimed = |engine: Engine, id: &'static str| {
            let registry = registry.clone();
            async move { account_claimed_in(&*registry.lock().await, engine, id) }
        };
        let plain = take(&registry, "c-acc-plain").await.unwrap();
        assert!(!claimed(Engine::Claude, "acc-a").await, "no account resolved yet");
        let launch = take(&registry, "c-acc").await.unwrap();
        launch.set_accounts(Some("acc-a"), None);
        assert!(claimed(Engine::Claude, "acc-a").await);
        assert!(!claimed(Engine::Codex, "acc-a").await, "another engine");
        assert!(!claimed(Engine::Claude, "acc-b").await, "another account");
        assert!(!account_claimed_in(&*new_registry().lock().await, Engine::Claude, "acc-a"), "another registry");
        launch.set_accounts(None, Some("acc-c"));
        assert!(claimed(Engine::Codex, "acc-c").await);
        assert!(!claimed(Engine::Claude, "acc-a").await, "replaced");
        drop(launch);
        assert!(!claimed(Engine::Codex, "acc-c").await, "released with the claim");
        drop(plain);
    }

    fn body_of(src: &str, head: &str, end: &str) -> String {
        let from = src.find(head).unwrap_or_else(|| panic!("missing {head}"));
        let rest = &src[from..];
        rest[..rest.find(end).unwrap_or(rest.len())].to_string()
    }

    /// Start and resume need an AppHandle (no mock runtime here), so check in
    /// the source that each claims the run before it reads, marks, spawns or
    /// registers anything, marks it `running` only through [`won`], and hands
    /// the claim to its start guard.
    #[test]
    fn starts_and_resumes_claim_first() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs/log_page.rs"), include_str!("../commands/runs/log_records.rs"), include_str!("../commands/runs/trash_ops.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let cases = [
            // The start's conditional mark lives in `start_mark::mark_running`.
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]", "let claim = crate::runs::claim::take(registry, &payload.run_id).await?;", 0),
            ("pub(crate) async fn resume_run_with(", "\n}\n", "let claim = crate::runs::claim::take(&registry, &run_id).await?;", 2),
        ];
        for (head, end, claim, marks) in cases {
            let body = body_of(&src, head, end);
            assert_eq!(body.matches("crate::runs::claim::take(").count(), 1, "{head}");
            let at = body.find(claim).unwrap_or_else(|| panic!("{head}: missing {claim}"));
            for later in ["sqlx::query", "crate::runs::claim::won(marked)?;", ".spawn()", "crate::runs::launch_cancel::register("] {
                let first = body.find(later).unwrap_or_else(|| panic!("{head}: missing {later}"));
                assert!(at < first, "{head}: the claim comes before {later}");
            }
            assert_eq!(body.matches("crate::runs::claim::won(marked)?;").count(), 1, "{head}");
            assert_eq!(body.matches("WHERE id = ? AND status != 'running'\"").count(), marks, "{head}: conditional mark");
            assert!(body.contains("crate::runs::start_failed::arm(") && body.contains(", claim);"), "{head}: the guard holds the claim");
            assert!(!body.contains("reg.insert("), "{head}: inserts go through register");
            // A delete of the resolved account waits for the launch (`account_claimed_in`).
            assert_eq!(body.matches("claim.set_accounts(").count(), 1, "{head}");
            let named = body.find("claim.set_accounts(").unwrap();
            // Before the mark, so before every registry insert (a warm resume adopts without a spawn).
            let marked = body.find("crate::runs::claim::won(marked)?;").unwrap();
            assert!(at < named && named < marked, "{head}: accounts named before the mark");
        }
        assert_eq!(src.matches("crate::runs::launch_cancel::register(").count(), 3, "every spawn site registers");
        assert_eq!(src.matches("reg.register(").count(), 0, "only through launch_cancel, which honours a Stop");
        assert!(include_str!("../commands/runs/start_mark.rs").contains("WHERE id = ? AND status != 'running'\""), "the start's mark is conditional");
        assert!(body_of(&src, "pub(crate) async fn start_run_inner(", "#[tauri::command]").contains("super::start_mark::mark_running("));
    }

    /// A resume holds the run: a rewind or fork of it is refused, and once the
    /// claim is gone they get past that point (and fail on what follows).
    #[tokio::test]
    async fn rewind_and_fork_refuse_a_claimed_run() {
        let db = db_with("c-rw", "done").await;
        let registry = new_registry();
        let resuming = take(&registry, "c-rw").await.unwrap();
        let rewind = super::super::rewind::rewind(&db, &registry, "c-rw", 1, "fp").await;
        assert_eq!(rewind.err().as_deref(), Some("run_active"));
        let fork = super::super::fork::fork(&db, &registry, "c-rw", None).await;
        assert_eq!(fork.err().as_deref(), Some("run_active"));
        drop(resuming);
        let rewind = super::super::rewind::rewind(&db, &registry, "c-rw", 1, "fp").await.err();
        assert!(rewind.is_some_and(|e| e != "run_active"));
        let fork = super::super::fork::fork(&db, &registry, "c-rw", None).await.err();
        assert!(fork.is_some_and(|e| e != "run_active"));
        assert!(take(&registry, "c-rw").await.is_ok(), "both released the run");
    }

    /// The claim covers the whole rewrite: the log read and cut of a rewind,
    /// the log copy and row save of a fork (a side chat holds a read guard instead, `log_reads`).
    #[test]
    fn rewind_and_fork_hold_the_claim_throughout() {
        let cases = [
            (include_str!("rewind.rs"), "pub(crate) async fn rewind(", "let _claim = super::claim::take(", ["log_cut(", "cut_log("]),
            (
                include_str!("fork_core.rs"),
                "pub(crate) async fn fork_at(",
                "ForkMode::Regular => Some(super::claim::take(",
                ["write_log(", "save("],
            ),
        ];
        for (src, head, claim, rewrites) in cases {
            let body = body_of(&src.replace("\r\n", "\n"), head, "\n}\n");
            let at = body.find(claim).unwrap_or_else(|| panic!("{head}: no claim"));
            for rewrite in rewrites {
                let first = body.find(rewrite).unwrap_or_else(|| panic!("{head}: missing {rewrite}"));
                assert!(at < first, "{head}: claimed before {rewrite}");
            }
            assert!(!body.contains("drop(_claim)") && !body.contains("let _ = super::claim::take("), "{head}");
        }
    }

    // The stand-in sidecar is `cat`, which Windows does not ship.
    #[cfg(unix)]
    mod live {
        use super::*;
        use crate::runs::bg_tasks::stop_tests::insert_live;
        use crate::runs::TurnGate;

        #[tokio::test]
        async fn a_registered_run_refuses_a_claim() {
            let registry = new_registry();
            let _out = insert_live(&registry, "c-live", TurnGate::default()).await;
            assert_eq!(take(&registry, "c-live").await.err().as_deref(), Some(ALREADY_ACTIVE));
            registry.lock().await.remove("c-live");
            assert!(take(&registry, "c-live").await.is_ok());
        }
    }
}
