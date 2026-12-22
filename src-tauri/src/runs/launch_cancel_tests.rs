//! A Stop between a launch's claim and its registry insert, on the real
//! claim, Stop, `running` marks and insert, for both engines. Start and resume
//! need an AppHandle, so their order of calls is pinned in the source.

use super::*;
use crate::commands::runs::cancel_run_inner;
use crate::runs::stand_in::{self, Echo};
use crate::runs::{claim, new_registry, TurnGate};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Child;
use tokio::sync::Mutex;

const ENGINES: [&str; 2] = ["claude", "codex"];

/// The mark of a resume (`resume_run_with`): conditional, like the start's.
/// `started_at` first: the HD-04 scan (`db.rs`) counts only real run starts.
const RESUME_MARK: &str = "UPDATE runs SET started_at = ?, status = 'running', finished_at = NULL WHERE id = ? AND status != 'running'";

async fn db_with(run_id: &str, engine: &str, status: &str) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')").execute(&db).await.unwrap();
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('cx-a', 'a', '/a', 'c')").execute(&db).await.unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES (?, 'p1', 'session', ?, ?, 'c')")
        .bind(run_id)
        .bind(status)
        .bind(engine)
        .execute(&db)
        .await
        .unwrap();
    db
}

async fn status_of(db: &Db, run_id: &str) -> String {
    sqlx::query_scalar("SELECT status FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
}

/// The start's own mark (`start_mark::mark_running`) and its claim check.
async fn start_mark(db: &Db, run_id: &str, engine: &str) {
    let account = (engine == "codex").then_some("cx-a");
    let at = chrono::Utc::now().to_rfc3339();
    let marked = crate::commands::runs::start_mark::mark_running(db, run_id, engine, Some("m"), None, None, &at, account).await;
    claim::won(marked).unwrap();
}

async fn resume_mark(db: &Db, run_id: &str) {
    let marked = sqlx::query(RESUME_MARK).bind(chrono::Utc::now().to_rfc3339()).bind(run_id).execute(db).await;
    claim::won(marked).unwrap();
}

/// What a spawn site hands its insert; a Claude spawn records how it was spawned.
fn handles_of(child: Child, engine: &str) -> RunHandles {
    let generation = crate::runs::generation::next();
    if engine == "claude" {
        crate::runs::warm_idle::record_spawn(generation, Default::default());
    }
    RunHandles {
        proc: None,
        pgid: child.id(),
        child,
        stdin: None,
        session_id: Arc::new(Mutex::new(None)),
        log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
        broker_run: None,
        ssh_access: None,
        claude_account_id: None,
        codex_account_id: (engine == "codex").then(|| "cx-a".to_string()),
        turn_gate: TurnGate::default(),
        generation,
    }
}

/// Kills the stand-in tree when a test ends, also a failing one.
struct Reap(u32);

impl Drop for Reap {
    fn drop(&mut self) {
        crate::runs::sidecar::kill_process_group(self.0);
    }
}

/// A stand-in sidecar tree, spawned as a run's is, with its reaper.
async fn spawn() -> (Child, Echo, Reap) {
    let (child, out) = stand_in::spawn_tree().await;
    let reap = Reap(child.id().unwrap());
    (child, out, reap)
}

/// The whole tree is gone: its stdout reached EOF.
async fn gone(out: &mut Echo) -> bool {
    let eof = async { while let Ok(Some(_)) = out.next_line().await {} };
    tokio::time::timeout(Duration::from_secs(10), eof).await.is_ok()
}

/// Stopped: not registered, the tree killed, the row `cancelled`, and a
/// Claude spawn's record forgotten (its drain never runs).
async fn assert_stopped(registry: &RunRegistry, db: &Db, run_id: &str, generation: u64, registered: bool, out: &mut Echo) {
    assert!(!registered, "{run_id}: a stopped launch is not registered");
    assert!(!registry.lock().await.contains_key(run_id), "{run_id}: no registry entry");
    assert!(gone(out).await, "{run_id}: the process tree was killed");
    assert_eq!(status_of(db, run_id).await, "cancelled", "{run_id}");
    assert!(crate::runs::warm_idle::spawned_key(generation).is_none(), "{run_id}: spawn record forgotten");
}

/// Gap 1: the Stop came before the `running` mark, which then overwrote its
/// `cancelled` (`status != 'running'`).
#[tokio::test]
async fn a_stop_before_the_running_mark_is_not_lost() {
    for engine in ENGINES {
        let run_id = &format!("lc-before-{engine}");
        let (registry, db) = (new_registry(), db_with(run_id, engine, "fetched").await);
        let launch = claim::take(&registry, run_id).await.unwrap();
        cancel_run_inner(&registry, &db, run_id, true).await.unwrap();
        start_mark(&db, run_id, engine).await;
        let (child, mut out, _reap) = spawn().await;
        let handles = handles_of(child, engine);
        let generation = handles.generation;
        let registered = register(&registry, &db, run_id, handles).await.unwrap();
        assert_stopped(&registry, &db, run_id, generation, registered, &mut out).await;
        drop(launch);
    }
}

/// Gap 2: the Stop came after the mark (its own write already says
/// `cancelled`), before the insert.
#[tokio::test]
async fn a_stop_after_the_running_mark_is_not_lost() {
    for engine in ENGINES {
        let run_id = &format!("lc-after-{engine}");
        let (registry, db) = (new_registry(), db_with(run_id, engine, "fetched").await);
        let launch = claim::take(&registry, run_id).await.unwrap();
        start_mark(&db, run_id, engine).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        cancel_run_inner(&registry, &db, run_id, true).await.unwrap();
        let (child, mut out, _reap) = spawn().await;
        let handles = handles_of(child, engine);
        let generation = handles.generation;
        let registered = register(&registry, &db, run_id, handles).await.unwrap();
        assert_stopped(&registry, &db, run_id, generation, registered, &mut out).await;
        drop(launch);
    }
}

/// Both gaps through a resume's mark, for both engines.
#[tokio::test]
async fn a_resume_launch_honours_a_stop() {
    for (engine, stop_first) in [("claude", true), ("claude", false), ("codex", true), ("codex", false)] {
        let run_id = &format!("lc-resume-{engine}-{stop_first}");
        let (registry, db) = (new_registry(), db_with(run_id, engine, "done").await);
        let launch = claim::take(&registry, run_id).await.unwrap();
        if stop_first {
            cancel_run_inner(&registry, &db, run_id, true).await.unwrap();
            resume_mark(&db, run_id).await;
        } else {
            resume_mark(&db, run_id).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
            cancel_run_inner(&registry, &db, run_id, true).await.unwrap();
        }
        let (child, mut out, _reap) = spawn().await;
        let handles = handles_of(child, engine);
        let generation = handles.generation;
        let registered = register(&registry, &db, run_id, handles).await.unwrap();
        assert_stopped(&registry, &db, run_id, generation, registered, &mut out).await;
        drop(launch);
    }
}

/// A Stop after the insert is an ordinary Stop; once that launch's claim is
/// gone, the next launch carries no old Stop and runs.
#[tokio::test]
async fn a_stop_after_the_insert_and_the_next_launch_behave_as_before() {
    for engine in ENGINES {
        let run_id = &format!("lc-live-{engine}");
        let (registry, db) = (new_registry(), db_with(run_id, engine, "fetched").await);
        let launch = claim::take(&registry, run_id).await.unwrap();
        start_mark(&db, run_id, engine).await;
        let (child, mut out, _reap) = spawn().await;
        assert!(register(&registry, &db, run_id, handles_of(child, engine)).await.unwrap());
        assert!(registry.lock().await.contains_key(run_id));
        tokio::time::sleep(Duration::from_millis(5)).await;
        cancel_run_inner(&registry, &db, run_id, true).await.unwrap();
        assert!(!registry.lock().await.contains_key(run_id));
        assert!(gone(&mut out).await, "{run_id}: the Stop killed the tree");
        assert_eq!(status_of(&db, run_id).await, "cancelled");
        drop(launch);

        let next = claim::take(&registry, run_id).await.unwrap();
        assert!(!next.cancelled());
        resume_mark(&db, run_id).await;
        let (child, mut out, _reap) = spawn().await;
        assert!(register(&registry, &db, run_id, handles_of(child, engine)).await.unwrap(), "{run_id}: the resume runs");
        assert_eq!(status_of(&db, run_id).await, "running");
        let handles = registry.lock().await.remove(run_id).expect("registered");
        crate::runs::sidecar::kill_process_group(handles.pgid.unwrap());
        drop(handles);
        assert!(gone(&mut out).await);
        drop(next);
    }
}

fn body_of(src: &str, head: &str) -> String {
    let from = src.find(head).unwrap_or_else(|| panic!("missing {head}"));
    let rest = &src[from..];
    rest[..rest.find("\n}\n").unwrap_or(rest.len())].to_string()
}

fn positions(body: &str, needle: &str) -> Vec<usize> {
    body.match_indices(needle).map(|(at, _)| at).collect()
}

/// Start (both engines) and resume: a Stop is checked before the mark, and
/// every insert goes through [`register`] after the spawn's
/// `process_tree::adopt` (the Windows job the kill needs), returns `Ok(())`
/// when stopped and only then spawns its drain. The decision has no `cfg`.
#[test]
fn every_launch_checks_for_a_stop_in_order() {
    let start = include_str!("../commands/runs/start.rs").replace("\r\n", "\n");
    let resume = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
    let cases = [
        (body_of(&start, "pub(crate) async fn start_run_inner("), "super::start_mark::mark_running(", 2),
        (body_of(&resume, "pub(crate) async fn resume_run_with("), "sqlx::query(&mark_running)", 1),
    ];
    for (body, mark, sites) in cases {
        let check = body.find("if claim.cancelled() {\n        return Ok(());").expect("the check before the mark");
        assert!(check < body.find(mark).expect("the mark"), "{mark}: checked first");
        let adopts = positions(&body, "crate::runs::process_tree::adopt(child.id());");
        let inserts = positions(&body, "if !crate::runs::launch_cancel::register(");
        let drains = positions(&body, "tokio::spawn(drain_sidecar(");
        assert_eq!((adopts.len(), inserts.len(), drains.len()), (sites, sites, sites), "{mark}");
        for i in 0..sites {
            assert!(adopts[i] < inserts[i] && inserts[i] < drains[i], "{mark}: adopt, insert, drain");
            assert!(adopts.get(i + 1).is_none_or(|next| drains[i] < *next), "{mark}: one site at a time");
            let rest = &body[inserts[i]..];
            let stopped = rest[rest.find('{').unwrap() + 1..].trim_start();
            assert!(stopped.starts_with("return Ok(());"), "{mark}: a stopped launch returns Ok");
        }
    }
    let resume_body = body_of(&resume, "pub(crate) async fn resume_run_with(");
    assert!(resume_body.contains("Adopt::Cancelled => return crate::runs::launch_cancel::settle(db.inner(), &run_id).await,"));
    let src = include_str!("launch_cancel.rs").replace("\r\n", "\n");
    let decision = &src[..src.find("#[cfg(test)]").unwrap()];
    for os_specific in ["#[cfg", "cfg!(", "libc::", "std::os::", "SIGKILL", "SIGTERM"] {
        assert!(!decision.contains(os_specific), "one path for every OS: {os_specific}");
    }
}
