//! A spawned worker whose start fails after its worktree was made.
//!
//! `session_spawn` reserves the worker row, gives it a worktree, then starts
//! it. A start that fails there used to leave the worktree and its branch on
//! disk, and the row `fetched`, with nothing to clean either up: the sweep
//! keeps every worktree whose run is not `cancelled`.

use std::path::{Path, PathBuf};

use crate::db::Db;

/// Remove the failed worker's worktree (and its branch, which has no commit of
/// its own yet) and end its row `failed`. The row keeps `worktree_path`, so a
/// later resume still runs isolated: [`super::worktree::launch_dir`] adds the
/// worktree back. A row already `running` is left to the start's own guard
/// (`runs::start_failed`), which also tells the UI the turn ended.
pub(crate) async fn release_failed_worker(db: &Db, root: &Path, run_id: &str, worktree: Option<&Path>) {
    if let Some(worktree) = worktree {
        let (root, worktree): (PathBuf, PathBuf) = (root.to_path_buf(), worktree.to_path_buf());
        if let Err(e) = tokio::task::spawn_blocking(move || super::worktree::remove(&root, &worktree)).await {
            tracing::warn!(event = "worker_start_cleanup_failed", run_id = %run_id, error = %e);
        }
    }
    let marked = sqlx::query("UPDATE runs SET status = 'failed', finished_at = ? WHERE id = ? AND status = 'fetched'")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(run_id)
        .execute(db)
        .await;
    if let Err(e) = marked {
        tracing::warn!(event = "worker_start_cleanup_failed", run_id = %run_id, error = %e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A temp git repo with one commit; never a real app-data worktree root.
    fn temp_repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-wc-{}", uuid::Uuid::new_v4()));
        let project = dir.join("repo");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("a.txt"), "a").unwrap();
        sh(&project, &["init", "-q"]);
        sh(&project, &["add", "."]);
        sh(&project, &["commit", "-qm", "init"]);
        dir
    }

    async fn db_with_worker(status: &str, worktree: Option<&Path>) -> Db {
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
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, created_at, role, worktree_path)
             VALUES ('w1', 'p1', 'session', ?, 'c', 'worker', ?)",
        )
        .bind(status)
        .bind(worktree.map(|p| p.to_string_lossy().to_string()))
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn status(db: &Db) -> (String, Option<String>, Option<String>) {
        sqlx::query_as("SELECT status, finished_at, worktree_path FROM runs WHERE id = 'w1'")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_failed_start_removes_the_worktree_and_branch_and_fails_the_run() {
        let dir = temp_repo();
        let (project, root) = (dir.join("repo"), dir.join("worktrees"));
        let wt = super::super::worktree::create(&project, &root, "w1").unwrap().unwrap();
        let db = db_with_worker("fetched", Some(&wt)).await;

        release_failed_worker(&db, &root, "w1", Some(&wt)).await;

        assert!(!wt.exists(), "worktree folder removed");
        assert_eq!(sh(&project, &["branch", "--list", "puppeteer/*"]), "", "worker branch removed");
        assert!(!sh(&project, &["worktree", "list"]).contains("w1"), "worktree unregistered");
        let (status, finished_at, path) = status(&db).await;
        assert_eq!(status, "failed");
        assert!(finished_at.is_some());
        assert_eq!(path.as_deref(), Some(wt.to_string_lossy().as_ref()), "kept for a resume");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_worker_without_a_worktree_only_fails() {
        let db = db_with_worker("fetched", None).await;
        release_failed_worker(&db, Path::new("/nonexistent-root"), "w1", None).await;
        assert_eq!(status(&db).await.0, "failed");
    }

    #[tokio::test]
    async fn a_running_row_is_left_to_the_start_guard() {
        let db = db_with_worker("running", None).await;
        release_failed_worker(&db, Path::new("/nonexistent-root"), "w1", None).await;
        assert_eq!(status(&db).await.0, "running");
    }

    #[test]
    fn session_spawn_releases_the_worker_when_its_start_fails() {
        let src = include_str!("tools.rs");
        let start = src.find("start_run_inner(state.app.clone()").expect("worker start call");
        let tail = &src[start..start + 400];
        assert!(tail.starts_with("start_run_inner(state.app.clone(), db.clone(), registry(state), payload).await {"), "the start's Err is caught");
        assert!(tail.contains("worker_cleanup::release_failed_worker(&db, &super::worktree::root(), &worker_id, worktree.as_deref())"));
        assert!(tail.contains("return Err(e);"));
    }
}
