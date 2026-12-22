use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex as StdMutex};

use super::*;
use crate::conductor::worktree::tests::{db_with_workers, fixture, sh, Fixture};
use crate::conductor::worktree_scripts::{self as wt_scripts, Phase, Recheck, ScriptInput};

// ---- Fixtures ----------------------------------------------------------------

fn spec(engine: &str, model: Option<&str>, effort: Option<&str>) -> MemberSpec {
    MemberSpec { engine: engine.into(), model: model.map(str::to_string), effort: effort.map(str::to_string) }
}

fn two() -> Vec<MemberSpec> {
    vec![spec("claude", Some("claude-opus-4-1"), Some("high")), spec("codex", Some("gpt-5"), None)]
}

fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A git project `p1` (feature on by default) and its DB.
async fn project() -> (Fixture, Db) {
    let f = fixture();
    let db = db_with_workers(&[]).await;
    set_project_path(&db, &f.project).await;
    (f, db)
}

async fn set_project_path(db: &Db, path: &Path) {
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'")
        .bind(path.to_string_lossy().to_string())
        .execute(db)
        .await
        .unwrap();
}

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn set(db: &Db, id: &str, column_sql: &str) {
    sqlx::query(&format!("UPDATE runs SET {column_sql} WHERE id = ?")).bind(id).execute(db).await.unwrap();
}

async fn run_count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(db).await.unwrap()
}

async fn archived(db: &Db, id: &str) -> bool {
    sqlx::query_scalar::<_, Option<String>>("SELECT archived_at FROM runs WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
        .is_some()
}

async fn status(db: &Db, id: &str) -> String {
    sqlx::query_scalar("SELECT status FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

async fn compare_error(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT compare_error FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

fn commit_all(dir: &Path, message: &str) {
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-qm", message]);
}

// ---- Start -------------------------------------------------------------------

#[test]
fn a_group_needs_two_to_four_known_engines_and_a_prompt() {
    let claude = spec("claude", None, None);
    assert!(check_members("p", &[claude.clone()]).is_err());
    assert!(check_members("p", &vec![claude.clone(); 5]).is_err());
    assert!(check_members("  ", &two()).is_err());
    assert!(check_members("p", &[claude.clone(), spec("gemini", None, None)]).unwrap_err().contains("gemini"));
    assert!(check_members("p", &two()).is_ok());
    assert!(check_members("p", &vec![claude; 4]).is_ok());
}

#[tokio::test]
async fn a_group_gets_one_id_and_a_worktree_per_member_from_head() {
    let (f, db) = project().await;
    let head = git_out(&f.project, &["rev-parse", "HEAD"]);
    let (group_id, members) = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap();
    assert_eq!(members.len(), 2);
    assert_ne!(members[0].worktree, members[1].worktree);
    for m in &members {
        assert!(m.worktree.join("app").join("a.txt").is_file());
        assert_eq!(git_out(&m.worktree, &["branch", "--show-current"]), worktree::branch_for(&m.id));
        assert_eq!(git_out(&m.worktree, &["rev-parse", "HEAD"]), head);
        assert_eq!(m.prompt, "fix it");
    }
    let rows: Vec<(String, String, Option<String>, Option<String>, Option<String>, Option<String>, String)> =
        sqlx::query_as(
            "SELECT id, engine, model, effort, worktree_path, role, status FROM runs
             WHERE compare_group_id = ? ORDER BY created_at, rowid",
        )
        .bind(&group_id)
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].1.as_str(), rows[0].2.as_deref(), rows[0].3.as_deref()), ("claude", Some("claude-opus-4-1"), Some("high")));
    assert_eq!((rows[1].1.as_str(), rows[1].2.as_deref(), rows[1].3.as_deref()), ("codex", Some("gpt-5"), None));
    for (row, m) in rows.iter().zip(&members) {
        assert_eq!(row.0, m.id);
        assert_eq!(row.4.clone(), Some(m.worktree.to_string_lossy().to_string()));
        assert_eq!((row.5.as_deref(), row.6.as_str()), (None, "fetched"), "a plain session, not a worker");
    }
    let cols = group(&db, &group_id).await.unwrap();
    assert_eq!(cols.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), [members[0].id.as_str(), members[1].id.as_str()]);
    assert!(cols.iter().all(|c| c.cost_usd.is_none() && c.total_tokens.is_none() && !c.starting));
}

#[tokio::test]
async fn a_project_that_cannot_branch_is_refused_without_a_fallback() {
    let (f, db) = project().await;
    let plain = f.dir.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let unborn = f.dir.join("unborn");
    std::fs::create_dir_all(&unborn).unwrap();
    sh(&unborn, &["init", "-q"]);
    for path in [&plain, &unborn] {
        set_project_path(&db, path).await;
        assert_eq!(unavailable(&db, &path.to_string_lossy()).await, Some("not_git"));
        let e = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap_err();
        assert!(e.contains("git project"), "{e}");
        assert_eq!(run_count(&db).await, 0);
        assert!(!f.root.exists() || std::fs::read_dir(&f.root).unwrap().next().is_none());
    }
}

#[tokio::test]
async fn the_worktree_switch_off_refuses_the_group() {
    let (f, db) = project().await;
    assert_eq!(unavailable(&db, &f.project.to_string_lossy()).await, None);
    exec(&db, "INSERT INTO settings (key, value) VALUES ('feature.orchestration.conductor_worktree', 'false')").await;
    assert_eq!(unavailable(&db, &f.project.to_string_lossy()).await, Some("feature_off"));
    assert_eq!(prepare(&db, "p1").await.unwrap().unavailable, Some("feature_off"));
    let e = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap_err();
    assert!(e.starts_with("feature_disabled"), "{e}");
    assert_eq!(run_count(&db).await, 0);
}

#[tokio::test]
async fn one_member_failing_to_start_leaves_the_others_running() {
    let (f, db) = project().await;
    let three = [two(), vec![spec("claude", None, None)]].concat();
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &three).await.unwrap();
    let ids: Vec<String> = members.iter().map(|m| m.id.clone()).collect();
    let failing = ids[1].clone();
    let started = Arc::new(StdMutex::new(Vec::new()));
    let start = {
        let (started, failing) = (started.clone(), failing.clone());
        move |m: Member| {
            let (started, failing) = (started.clone(), failing.clone());
            async move {
                if m.id == failing {
                    return Err("budget_exceeded: over the limit".to_string());
                }
                started.lock().unwrap().push(m.id);
                Ok(())
            }
        }
    };
    let settled = Arc::new(StdMutex::new(0));
    let count = settled.clone();
    mark_starting(&members);
    start_all(&db, members, start, move || *count.lock().unwrap() += 1).await;

    let mut ran = started.lock().unwrap().clone();
    ran.sort();
    let mut want = vec![ids[0].clone(), ids[2].clone()];
    want.sort();
    assert_eq!(ran, want);
    assert_eq!(*settled.lock().unwrap(), 3);
    assert_eq!(compare_error(&db, &failing).await.as_deref(), Some("budget_exceeded: over the limit"));
    assert_eq!(compare_error(&db, &ids[0]).await, None);
    assert_eq!(compare_error(&db, &ids[2]).await, None);
    assert!(ids.iter().all(|id| !starting().contains(id)), "nothing left marked as starting");
}

#[tokio::test]
async fn a_failed_setup_fails_only_its_member_and_skips_the_start() {
    let (f, db) = project().await;
    // Under the app's root: the script hooks work on worktrees there only.
    let root = worktree::root();
    let (_, members) = create_group(&db, &root, "p1", "fix it", &two()).await.unwrap();
    let failing =
        ScriptInput { program: "git".into(), args: vec!["no-such-subcommand".into()], ..Default::default() };
    wt_scripts::save(&db, "p1", Phase::Setup, &[failing]).await.unwrap();
    let called = Arc::new(StdMutex::new(0));
    let m = members[0].clone();
    let count = called.clone();
    let e = start_member(&db, m.clone(), move |_m: Member| {
        let count = count.clone();
        async move {
            *count.lock().unwrap() += 1;
            Ok(())
        }
    })
    .await
    .unwrap_err();
    assert!(e.contains("setup failed"), "{e}");
    assert!(e.contains("This run was not started") && !e.contains("worker card"), "{e}");
    assert_eq!(*called.lock().unwrap(), 0, "the member did not start");

    // Through `start_all`, the error lands on the member's row.
    let noop = |_m: Member| async { Ok::<(), String>(()) };
    mark_starting(std::slice::from_ref(&m));
    start_all(&db, vec![m.clone()], noop, || {}).await;
    assert!(compare_error(&db, &m.id).await.is_some_and(|e| e.contains("setup failed")));
    for m in &members {
        worktree::remove(&root, &m.worktree);
    }
    drop(f);
}

// ---- Diff, sweep ---------------------------------------------------------------

#[tokio::test]
async fn the_worker_diff_reaches_a_member_but_not_a_plain_session() {
    let (f, db) = project().await;
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap();
    std::fs::write(members[0].worktree.join("new.txt"), "new").unwrap();
    let d = worktree::worker_diff(&db, &members[0].id).await.unwrap();
    assert_eq!(d.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["new.txt"]);
    assert!(worktree::worker_diff(&db, &members[1].id).await.unwrap().files.is_empty());

    let plain = f.dir.join("plain-wt");
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at, worktree_path) VALUES ('plain', 'p1', 'session', 'done', 'c', ?)")
        .bind(plain.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(worktree::worker_diff(&db, "plain").await.unwrap_err(), "worker not found");
}

#[tokio::test]
async fn the_sweep_removes_archived_members_only() {
    let (f, db) = project().await;
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap();
    let (live, gone) = (&members[0], &members[1]);
    let worker = worktree::create(&f.project, &f.root, "w1").unwrap().unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at, role, worktree_path) VALUES ('w1', 'p1', 'session', 'done', 'c', 'worker', ?)")
        .bind(worker.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    // An archived worker keeps its worktree, as before.
    set(&db, "w1", "archived_at = 'a'").await;
    set(&db, &live.id, "status = 'done'").await;
    set(&db, &gone.id, "status = 'done', archived_at = 'a'").await;

    assert_eq!(worktree::sweep(&db, &f.root).await, 1);
    assert!(live.worktree.is_dir() && worker.is_dir());
    assert!(!gone.worktree.exists());
}

#[tokio::test]
async fn a_member_unarchived_before_the_sweep_keeps_its_worktree() {
    let (f, db) = project().await;
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap();
    let m = &members[0];
    set(&db, &m.id, "status = 'done', archived_at = 'a'").await;
    set(&db, &m.id, "archived_at = NULL").await;
    assert_eq!(worktree::sweep(&db, &f.root).await, 0);
    assert!(m.worktree.is_dir() && members[1].worktree.is_dir());
}

#[tokio::test]
async fn the_orphan_recheck_after_cleanup_lets_an_archived_member_go() {
    let (_f, db) = project().await;
    let root = worktree::root();
    let (_, members) = create_group(&db, &root, "p1", "fix it", &two()).await.unwrap();
    let (gone, live) = (&members[0], &members[1]);
    set(&db, &gone.id, "status = 'done', archived_at = 'a'").await;
    set(&db, &live.id, "status = 'done'").await;
    assert!(wt_scripts::remove_with_cleanup(&db, &root, &gone.worktree, Recheck::Orphan).await);
    assert!(!gone.worktree.exists());
    assert!(!wt_scripts::remove_with_cleanup(&db, &root, &live.worktree, Recheck::Orphan).await);
    assert!(live.worktree.is_dir());
    worktree::remove(&root, &live.worktree);
}

// ---- Pick ----------------------------------------------------------------------

#[tokio::test]
async fn picking_merges_the_member_and_archives_the_others() {
    let (f, db) = project().await;
    let three = [two(), vec![spec("claude", None, None)]].concat();
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &three).await.unwrap();
    let (picked, running, done) = (&members[0], &members[1], &members[2]);
    std::fs::write(picked.worktree.join("picked.txt"), "mine").unwrap();
    set(&db, &picked.id, "status = 'done'").await;
    set(&db, &running.id, "status = 'running'").await;
    set(&db, &done.id, "status = 'done', finished_at = 'f1'").await;

    let registry = RunRegistry::default();
    assert!(matches!(pick(&db, &registry, &picked.id).await.unwrap(), MergeOutcome::Merged { .. }));
    assert_eq!(std::fs::read_to_string(f.project.join("picked.txt")).unwrap(), "mine");
    assert!(!archived(&db, &picked.id).await);
    assert!(archived(&db, &running.id).await && archived(&db, &done.id).await);
    assert_eq!(status(&db, &running.id).await, "cancelled", "stopped before it was archived");
    assert_eq!(status(&db, &done.id).await, "done");
    let finished: Option<String> =
        sqlx::query_scalar("SELECT finished_at FROM runs WHERE id = ?").bind(&done.id).fetch_one(&db).await.unwrap();
    assert_eq!(finished.as_deref(), Some("f1"), "a finished member keeps its finish time");
}

/// A stale Compare screen (another window) cannot merge a member over the pick.
#[tokio::test]
async fn an_archived_member_cannot_be_picked() {
    let (f, db) = project().await;
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap();
    let (a, b) = (&members[0], &members[1]);
    std::fs::write(a.worktree.join("a-pick.txt"), "a").unwrap();
    std::fs::write(b.worktree.join("b-pick.txt"), "b").unwrap();
    set(&db, &a.id, "status = 'done'").await;
    set(&db, &b.id, "status = 'done'").await;
    let registry = RunRegistry::default();
    assert!(matches!(pick(&db, &registry, &a.id).await.unwrap(), MergeOutcome::Merged { .. }));
    let head = git_out(&f.project, &["rev-parse", "HEAD"]);

    let e = pick(&db, &registry, &b.id).await.unwrap_err();
    assert!(e.contains("archived"), "{e}");
    assert_eq!(git_out(&f.project, &["rev-parse", "HEAD"]), head, "nothing merged");
    assert!(!f.project.join("b-pick.txt").exists());
    assert!(!archived(&db, &a.id).await, "the first pick stays");
}

#[tokio::test]
async fn a_conflict_or_a_running_member_archives_nothing() {
    let (f, db) = project().await;
    let (_, members) = create_group(&db, &f.root, "p1", "fix it", &two()).await.unwrap();
    let (a, b) = (&members[0], &members[1]);
    std::fs::write(a.worktree.join("app").join("a.txt"), "member").unwrap();
    commit_all(&a.worktree, "member work");
    std::fs::write(f.project.join("app").join("a.txt"), "user").unwrap();
    commit_all(&f.project, "user work");
    set(&db, &a.id, "status = 'done'").await;
    set(&db, &b.id, "status = 'running'").await;
    let registry = RunRegistry::default();

    let outcome = pick(&db, &registry, &a.id).await.unwrap();
    assert!(matches!(outcome, MergeOutcome::Conflict { .. }), "{outcome:?}");
    assert!(pick(&db, &registry, &b.id).await.unwrap_err().contains("still running"));
    assert!(!archived(&db, &a.id).await && !archived(&db, &b.id).await);
    assert_eq!(status(&db, &b.id).await, "running");

    exec(&db, "INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('solo', 'p1', 'session', 'done', 'c')").await;
    assert!(pick(&db, &registry, "solo").await.unwrap_err().contains("not part of a comparison"));
}

#[test]
fn compare_commands_are_not_offered_to_the_remote_controller() {
    for src in [include_str!("../remote/command.rs"), include_str!("../remote/handler.rs")] {
        assert!(!src.contains("compare_group") && !src.contains("compare_member"), "compare must stay desktop-only");
    }
}
