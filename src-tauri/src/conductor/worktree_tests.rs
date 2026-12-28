use super::*;

struct Fixture {
    dir: PathBuf,
    project: PathBuf,
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A git repo with one commit and an empty worktree root.
fn fixture() -> Fixture {
    let dir = std::env::temp_dir().join(format!("puppeteer-wt-{}", uuid::Uuid::new_v4()));
    let project = dir.join("repo");
    std::fs::create_dir_all(project.join("app")).unwrap();
    std::fs::write(project.join("app").join("a.txt"), "a").unwrap();
    sh(&project, &["init", "-q"]);
    // For the commits `merge` makes itself (CI has no global identity).
    sh(&project, &["config", "user.name", "t"]);
    sh(&project, &["config", "user.email", "t@t"]);
    sh(&project, &["add", "."]);
    sh(&project, &["commit", "-qm", "init"]);
    Fixture { root: dir.join("worktrees"), project, dir }
}

fn branches(project: &Path) -> String {
    git(project, ["branch", "--list", "puppeteer/*"]).unwrap()
}

async fn db_with_workers(rows: &[(&str, &str, &Path)]) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')")
        .execute(&db)
        .await
        .unwrap();
    for (id, status, path) in rows {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, created_at, role, worktree_path)
             VALUES (?, 'p1', 'session', ?, 'c', 'worker', ?)",
        )
        .bind(id)
        .bind(status)
        .bind(path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    }
    db
}

#[test]
fn each_worker_gets_its_own_worktree_and_branch() {
    let f = fixture();
    let w1 = create(&f.project, &f.root, "w1").unwrap().unwrap();
    let w2 = create(&f.project, &f.root, "w2").unwrap().unwrap();
    assert_eq!(w1, f.root.join("w1"));
    assert!(w1.join("app/a.txt").is_file() && w2.join("app/a.txt").is_file());
    assert_eq!(git(&w1, ["branch", "--show-current"]).unwrap(), "puppeteer/worker-w1");
    assert_eq!(git(&w2, ["branch", "--show-current"]).unwrap(), "puppeteer/worker-w2");
    // A change in one worktree is not seen by the other or the project.
    std::fs::write(w1.join("app/a.txt"), "changed").unwrap();
    assert_eq!(std::fs::read_to_string(w2.join("app/a.txt")).unwrap(), "a");
    assert_eq!(std::fs::read_to_string(f.project.join("app/a.txt")).unwrap(), "a");
}

#[test]
fn a_project_outside_git_runs_in_place() {
    let dir = std::env::temp_dir().join(format!("puppeteer-wt-nogit-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(create(&dir, &dir.join("worktrees"), "w1").unwrap(), None);
    assert!(!dir.join("worktrees").join("w1").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_repository_without_a_commit_runs_in_place() {
    let dir = std::env::temp_dir().join(format!("puppeteer-wt-unborn-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q"]);
    assert_eq!(create(&dir, &dir.join("worktrees"), "w1").unwrap(), None);
    assert!(!dir.join("worktrees").join("w1").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn launch_dir_follows_the_project_folder_and_restores_a_removed_worktree() {
    let f = fixture();
    // A project that is a sub-folder of its repository.
    let sub = f.project.join("app");
    let wt = create(&sub, &f.root, "w1").unwrap().unwrap();
    assert_eq!(launch_dir(&sub, &wt, "w1").unwrap(), wt.join("app"));

    // Removed with its (merged) branch: comes back on a new branch.
    remove(&f.root, &wt);
    assert!(!wt.exists() && branches(&f.project).is_empty());
    assert_eq!(launch_dir(&sub, &wt, "w1").unwrap(), wt.join("app"));
    assert!(wt.join("app/a.txt").is_file());

    // Removed with a commit on its branch: the branch is kept and reused.
    std::fs::write(wt.join("app/b.txt"), "b").unwrap();
    sh(&wt, &["add", "."]);
    sh(&wt, &["commit", "-qm", "work"]);
    remove(&f.root, &wt);
    assert!(!wt.exists());
    assert!(branches(&f.project).contains("puppeteer/worker-w1"), "unmerged work is kept");
    launch_dir(&sub, &wt, "w1").unwrap();
    assert!(wt.join("app/b.txt").is_file());

    // Deleted by hand: still registered in git, restored anyway.
    std::fs::remove_dir_all(&wt).unwrap();
    launch_dir(&sub, &wt, "w1").unwrap();
    assert!(wt.join("app/b.txt").is_file());
}

#[tokio::test]
async fn assign_follows_the_switch_and_records_the_worktree() {
    let f = fixture();
    let db = db_with_workers(&[]).await;
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'")
        .bind(f.project.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    for id in ["w1", "w2"] {
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at, role) VALUES (?, 'p1', 'session', 'c', 'worker')")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    let stored = |id: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>("SELECT worktree_path FROM runs WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };

    // On by default.
    let wt = assign(&db, &f.root, "w1").await.unwrap().unwrap();
    assert_eq!(stored("w1").await, Some(wt.to_string_lossy().to_string()));
    let project = f.project.to_string_lossy().to_string();
    assert_eq!(run_dir(&project, stored("w1").await, "w1").await.unwrap(), wt.to_string_lossy());
    assert_eq!(run_dir(&project, None, "x").await.unwrap(), project);

    sqlx::query("INSERT INTO settings (key, value) VALUES ('feature.orchestration.conductor_worktree', 'false')")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(assign(&db, &f.root, "w2").await.unwrap(), None);
    assert_eq!(stored("w2").await, None);
    assert!(!f.root.join("w2").exists());
}

#[tokio::test]
async fn sweep_removes_clean_cancelled_and_deleted_worktrees_only() {
    let f = fixture();
    std::fs::write(f.project.join(".gitignore"), ".puppeteer/\n").unwrap();
    sh(&f.project, &["add", "."]);
    sh(&f.project, &["commit", "-qm", "ignore"]);
    let wt = |id: &str| create(&f.project, &f.root, id).unwrap().unwrap();
    let (done, idle, cancelled, stopped, scratch, deleted) =
        (wt("done"), wt("idle"), wt("cancelled"), wt("stopped"), wt("scratch"), wt("deleted"));
    // Ignored build or log output is not the user's work.
    std::fs::create_dir_all(cancelled.join(".puppeteer/runs")).unwrap();
    std::fs::write(cancelled.join(".puppeteer/runs/x.log"), "x").unwrap();
    std::fs::write(stopped.join("dirty.txt"), "x").unwrap();
    std::fs::create_dir_all(scratch.join(".puppeteer/scratch")).unwrap();
    std::fs::write(scratch.join(".puppeteer/scratch/report.md"), "r").unwrap();
    std::fs::write(deleted.join("dirty.txt"), "x").unwrap();
    let outside = f.dir.join("not-ours");
    std::fs::create_dir_all(&outside).unwrap();
    let db = db_with_workers(&[
        ("done", "done", &done),
        ("idle", "error", &idle),
        ("cancelled", "cancelled", &cancelled),
        ("stopped", "cancelled", &stopped),
        ("scratch", "cancelled", &scratch),
        // A row pointing outside the root is never touched.
        ("odd", "cancelled", &outside),
    ])
    .await;

    // Unsaved work keeps a stopped worker's folder; a deleted worker's goes.
    assert_eq!(sweep(&db, &f.root).await, 2);
    assert!(done.is_dir() && idle.is_dir() && outside.is_dir());
    assert_eq!(read(&stopped.join("dirty.txt")), "x");
    assert_eq!(read(&scratch.join(".puppeteer/scratch/report.md")), "r");
    assert!(!cancelled.exists() && !deleted.exists());
    let left = git(&f.project, ["worktree", "list"]).unwrap();
    assert!(!left.contains("cancelled") && !left.contains("deleted"), "{left}");
    let b = branches(&f.project);
    assert!(b.contains("worker-done") && b.contains("worker-idle") && b.contains("worker-stopped"));
    assert!(!b.contains("worker-cancelled") && !b.contains("worker-deleted"), "{b}");

    // Nothing left to do on the next start; a missing root is fine.
    assert_eq!(sweep(&db, &f.root).await, 0);
    assert!(stopped.is_dir() && scratch.is_dir());
    assert_eq!(sweep(&db, &f.dir.join("none")).await, 0);
}

#[tokio::test]
async fn sweep_falls_back_to_deleting_a_folder_git_no_longer_knows() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    // The repository is gone: the worktree's `.git` link points nowhere.
    std::fs::remove_dir_all(&f.project).unwrap();
    let db = db_with_workers(&[]).await;
    assert_eq!(sweep(&db, &f.root).await, 1);
    assert!(!wt.exists());
}

/// A stopped worker's folder git cannot read may hold work: kept.
#[tokio::test]
async fn sweep_keeps_a_stopped_workers_folder_git_no_longer_knows() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::remove_dir_all(&f.project).unwrap();
    let db = db_with_workers(&[("w1", "cancelled", &wt)]).await;
    assert_eq!(sweep(&db, &f.root).await, 0);
    assert!(wt.is_dir());
}

/// Workers cut off by the app keep their worktree and uncommitted edits
/// through the next startup; once dismissed, the edits still keep it.
#[tokio::test]
async fn sweep_keeps_the_worktrees_of_workers_cut_off_by_the_app() {
    let f = fixture();
    let w1 = create(&f.project, &f.root, "w1").unwrap().unwrap();
    let w2 = create(&f.project, &f.root, "w2").unwrap().unwrap();
    let stopped = create(&f.project, &f.root, "stopped").unwrap().unwrap();
    let dismissed = create(&f.project, &f.root, "dismissed").unwrap().unwrap();
    for wt in [&w1, &w2] {
        std::fs::write(wt.join("app").join("a.txt"), "edited").unwrap();
        std::fs::write(wt.join("new.txt"), "new").unwrap();
    }
    let db = db_with_workers(&[
        ("w1", "running", &w1),
        ("w2", "running", &w2),
        // Stopped by the user before the app went down.
        ("stopped", "cancelled", &stopped),
        // Cut off earlier, then dismissed by the user.
        ("dismissed", "cancelled", &dismissed),
    ])
    .await;
    for sql in [
        "INSERT INTO runs (id, project_id, type, status, created_at, role) VALUES ('c', 'p1', 'session', 'running', 'c', 'conductor')",
        "UPDATE runs SET conductor_run_id = 'c' WHERE role = 'worker'",
        "UPDATE runs SET end_reason = 'app_closed' WHERE id = 'dismissed'",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }

    crate::db::reconcile_interrupted_runs(&db).await.unwrap();
    assert_eq!(sweep(&db, &f.root).await, 2);
    assert!(!stopped.exists() && !dismissed.exists());
    for wt in [&w1, &w2] {
        assert_eq!(read(&wt.join("app").join("a.txt")), "edited");
        assert_eq!(read(&wt.join("new.txt")), "new");
    }
    let b = branches(&f.project);
    assert!(b.contains("worker-w1") && b.contains("worker-w2"), "{b}");

    // Dismissed: kept like any cancelled worker while it holds edits.
    sqlx::query("UPDATE runs SET interrupted_pending = 0 WHERE id = 'w1'").execute(&db).await.unwrap();
    assert_eq!(sweep(&db, &f.root).await, 0);
    assert_eq!(read(&w1.join("app").join("a.txt")), "edited");
    assert_eq!(read(&w1.join("new.txt")), "new");
    assert!(w2.is_dir());
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn commit_all(dir: &Path, message: &str) {
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-qm", message]);
}

fn head(dir: &Path) -> String {
    git(dir, ["rev-parse", "HEAD"]).unwrap()
}

fn paths(d: &WorkerDiff) -> Vec<&str> {
    let mut p: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
    p.sort();
    p
}

#[test]
fn diff_shows_committed_and_uncommitted_work_without_touching_the_worktree() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("app/a.txt"), "a\ncommitted\n").unwrap();
    commit_all(&wt, "work");
    std::fs::write(wt.join("app/a.txt"), "a\ncommitted\nlater\n").unwrap();
    std::fs::write(wt.join("new.txt"), "new\n").unwrap();
    std::fs::write(wt.join(".gitignore"), "ignored.txt\n").unwrap();
    std::fs::write(wt.join("ignored.txt"), "x").unwrap();
    // The project moves on meanwhile: not part of the worker's diff.
    std::fs::write(f.project.join("other.txt"), "o").unwrap();
    commit_all(&f.project, "project work");
    let status = git(&wt, ["status", "--porcelain"]).unwrap();

    let d = diff(&f.project, &wt, "w1").unwrap();
    assert_eq!(d.branch, "puppeteer/worker-w1");
    assert_eq!(d.base, git(&f.project, ["rev-parse", "HEAD~1"]).unwrap());
    assert_eq!(paths(&d), [".gitignore", "app/a.txt", "new.txt"]);
    let a = d.files.iter().find(|f| f.path == "app/a.txt").unwrap();
    assert_eq!((a.added, a.deleted), (Some(3), Some(1)));
    assert!(d.patch.contains("+committed") && d.patch.contains("+later") && d.patch.contains("+new"));
    assert!(!d.truncated);
    // Nothing staged in the worker's own index.
    assert_eq!(git(&wt, ["status", "--porcelain"]).unwrap(), status);
    assert!(status.contains("?? new.txt"), "{status}");
}

#[test]
fn diff_reads_the_branch_once_the_worktree_is_gone() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("b.bin"), [0u8, 1, 2]).unwrap();
    commit_all(&wt, "work");
    remove(&f.root, &wt);
    let d = diff(&f.project, &wt, "w1").unwrap();
    assert_eq!(paths(&d), ["b.bin"]);
    assert_eq!((d.files[0].added, d.files[0].deleted), (None, None), "binary");

    // A branch that is gone cannot be compared.
    assert!(diff(&f.project, &wt, "nobody").is_err());
}

#[test]
fn merge_brings_in_committed_and_uncommitted_work() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("app/a.txt"), "worker").unwrap();
    commit_all(&wt, "work");
    std::fs::write(wt.join("new.txt"), "new").unwrap();
    // The project moved on too: a real merge commit.
    std::fs::write(f.project.join("other.txt"), "o").unwrap();
    commit_all(&f.project, "project work");
    // Untracked files of the user's that the merge does not touch are fine.
    std::fs::write(f.project.join("notes.txt"), "mine").unwrap();

    let MergeOutcome::Merged { commit, rescued } = merge(&f.project, &wt, "w1").unwrap() else {
        panic!("expected a merge")
    };
    assert!(rescued);
    assert_eq!(commit, head(&f.project));
    assert_eq!(git(&f.project, ["log", "-1", "--format=%s"]).unwrap(), "Merge worker branch puppeteer/worker-w1");
    assert_eq!(read(&f.project.join("app/a.txt")), "worker");
    assert_eq!(read(&f.project.join("new.txt")), "new");
    assert_eq!(git(&wt, ["status", "--porcelain"]).unwrap(), "");
    // The worker keeps its worktree and branch, and can be merged again.
    assert!(branches(&f.project).contains("puppeteer/worker-w1"));
    assert_eq!(
        merge(&f.project, &wt, "w1").unwrap(),
        MergeOutcome::Merged { commit: head(&f.project), rescued: false }
    );
    assert!(diff(&f.project, &wt, "w1").unwrap().files.is_empty());
}

#[test]
fn a_conflict_is_aborted_and_reported() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("app/a.txt"), "worker").unwrap();
    std::fs::write(wt.join("app/w.txt"), "w").unwrap();
    commit_all(&wt, "work");
    std::fs::write(f.project.join("app/a.txt"), "user").unwrap();
    commit_all(&f.project, "user work");
    let before = head(&f.project);
    let worker_head = head(&wt);

    assert_eq!(
        merge(&f.project, &wt, "w1").unwrap(),
        MergeOutcome::Conflict { files: vec!["app/a.txt".to_string()] }
    );
    // The project is exactly as it was: no merge in progress, nothing changed.
    assert_eq!(head(&f.project), before);
    assert!(git(&f.project, ["rev-parse", "--quiet", "--verify", "MERGE_HEAD"]).is_err());
    assert_eq!(git(&f.project, ["status", "--porcelain"]).unwrap(), "");
    assert_eq!(read(&f.project.join("app/a.txt")), "user");
    assert!(!f.project.join("app/w.txt").exists());
    // The worker's work is untouched.
    assert_eq!(head(&wt), worker_head);
    assert_eq!(read(&wt.join("app/a.txt")), "worker");
}

#[cfg(unix)]
#[test]
fn a_merge_stopped_by_a_hook_is_aborted_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("new.txt"), "new").unwrap();
    commit_all(&wt, "work");
    // The project moved on: a merge commit, so the hook runs.
    std::fs::write(f.project.join("other.txt"), "o").unwrap();
    commit_all(&f.project, "project work");
    let before = head(&f.project);
    let hook = f.project.join(".git/hooks/pre-merge-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'merges need a ticket' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let err = merge(&f.project, &wt, "w1").unwrap_err();
    assert!(err.contains("merges need a ticket"), "{err}");
    assert_eq!(head(&f.project), before);
    assert!(git(&f.project, ["rev-parse", "--quiet", "--verify", "MERGE_HEAD"]).is_err());
    assert_eq!(git(&f.project, ["status", "--porcelain"]).unwrap(), "");
}

#[test]
fn merge_refuses_a_project_it_could_leave_in_a_mess() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("app/a.txt"), "worker").unwrap();
    std::fs::write(wt.join("new.txt"), "worker").unwrap();

    // Uncommitted changes of the user's: refused before anything is committed.
    std::fs::write(f.project.join("app/a.txt"), "user, not committed").unwrap();
    assert!(merge(&f.project, &wt, "w1").unwrap_err().contains("uncommitted changes"));
    assert_ne!(git(&wt, ["status", "--porcelain"]).unwrap(), "", "worker's changes not committed");
    sh(&f.project, &["checkout", "-q", "--", "app/a.txt"]);

    // Detached HEAD.
    sh(&f.project, &["checkout", "-q", "--detach"]);
    assert!(merge(&f.project, &wt, "w1").unwrap_err().contains("detached HEAD"));
    sh(&f.project, &["checkout", "-q", "-"]);

    // The user's own merge in progress is left alone.
    sh(&f.project, &["checkout", "-q", "-b", "side"]);
    std::fs::write(f.project.join("app/a.txt"), "side").unwrap();
    commit_all(&f.project, "side");
    sh(&f.project, &["checkout", "-q", "-"]);
    std::fs::write(f.project.join("app/a.txt"), "main").unwrap();
    commit_all(&f.project, "main");
    let ok = Command::new("git").arg("-C").arg(&f.project).args(["merge", "-q", "side"]).output().unwrap();
    assert!(!ok.status.success(), "the user's merge conflicts");
    assert!(merge(&f.project, &wt, "w1").unwrap_err().contains("middle of a merge"));
    assert!(git(&f.project, ["rev-parse", "--quiet", "--verify", "MERGE_HEAD"]).is_ok());
    sh(&f.project, &["merge", "--abort"]);

    // An untracked file of the user's in the way: git refuses before starting.
    std::fs::write(f.project.join("new.txt"), "user").unwrap();
    assert!(merge(&f.project, &wt, "w1").unwrap_err().contains("Could not merge"));
    assert!(git(&f.project, ["rev-parse", "--quiet", "--verify", "MERGE_HEAD"]).is_err());
    assert_eq!(read(&f.project.join("new.txt")), "user");
}

#[test]
fn a_worktree_moved_off_its_branch_is_refused() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    sh(&wt, &["checkout", "-q", "-b", "elsewhere"]);
    assert!(diff(&f.project, &wt, "w1").unwrap_err().contains("no longer on its branch"));
    assert!(merge(&f.project, &wt, "w1").unwrap_err().contains("no longer on its branch"));
}

#[test]
fn a_long_patch_is_cut_on_a_line() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    let line = "é".repeat(100) + "\n";
    std::fs::write(wt.join("big.txt"), line.repeat(MAX_PATCH_BYTES / line.len() + 10)).unwrap();
    let d = diff(&f.project, &wt, "w1").unwrap();
    assert!(d.truncated && d.patch.len() <= MAX_PATCH_BYTES && d.patch.ends_with('\n'));
    assert_eq!(paths(&d), ["big.txt"]);
}

#[tokio::test]
async fn review_and_merge_go_through_the_switch_and_the_worker_row() {
    let f = fixture();
    let wt = create(&f.project, &f.root, "w1").unwrap().unwrap();
    std::fs::write(wt.join("new.txt"), "new").unwrap();
    let db = db_with_workers(&[("w1", "running", &wt)]).await;
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'")
        .bind(f.project.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, role) VALUES ('w2', 'p1', 'session', 'c', 'worker')")
        .execute(&db)
        .await
        .unwrap();

    assert_eq!(paths(&worker_diff(&db, "w1").await.unwrap()), ["new.txt"]);
    assert!(worker_merge(&db, "w1").await.unwrap_err().contains("still running"));
    assert!(worker_diff(&db, "w2").await.unwrap_err().contains("no worktree"));
    assert_eq!(worker_diff(&db, "nope").await.unwrap_err(), "worker not found");

    sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'w1'").execute(&db).await.unwrap();
    assert!(matches!(worker_merge(&db, "w1").await.unwrap(), MergeOutcome::Merged { rescued: true, .. }));
    assert_eq!(read(&f.project.join("new.txt")), "new");

    sqlx::query("INSERT INTO settings (key, value) VALUES ('feature.orchestration.conductor_worktree', 'false')")
        .execute(&db)
        .await
        .unwrap();
    let off = format!("feature_disabled: {FEATURE}");
    assert_eq!(worker_diff(&db, "w1").await.unwrap_err(), off);
    assert_eq!(worker_merge(&db, "w1").await.unwrap_err(), off);
}
