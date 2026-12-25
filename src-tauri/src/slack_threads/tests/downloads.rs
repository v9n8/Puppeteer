//! Files: html / too large, delete, slow downloads, unavailable files.

use super::*;

#[tokio::test]
async fn files_html_and_too_large() {
    let env = Env::new("files").await;
    env.seed_thread();
    env.mock.with(|d| {
        d.files.insert(
            "F1".into(),
            (
                200,
                "text/html; charset=utf-8".into(),
                b"<html>login</html>".to_vec(),
            ),
        );
        d.files.insert(
            "F2".into(),
            (403, "application/json".into(), b"{}".to_vec()),
        );
        let parent = &mut d.replies.get_mut(ROOT).unwrap()[0][0];
        let mut big = parent["files"][1].clone();
        big["id"] = json!("F3");
        big["size"] = json!(200 * 1024 * 1024);
        parent["files"].as_array_mut().unwrap().push(big);
    });
    let id = env.add(LINK).await;
    env.run(&id).await;
    let (s, _, w) = env.status(&id).await;
    assert_eq!(s, "ready");
    assert_eq!(w, vec!["files_partial", "files_scope"]);
    let v = env.view(&id).await;
    let by = |sid: &str| {
        v.files
            .iter()
            .find(|f| f.slack_file_id.as_deref() == Some(sid))
            .unwrap()
            .clone()
    };
    assert_eq!(by("F1").download_status, "error");
    assert_eq!(
        by("F1").download_error.as_deref(),
        Some("no access to file (files:read?)")
    );
    assert_eq!(by("F2").download_status, "error");
    assert_eq!(by("F3").download_status, "too_large");
    assert!(env.mock.requests("/files/F3").is_empty());
    assert_eq!(v.messages.len(), 3);
    // Leftover .part files are cleaned up.
    let dir = env.app_data.join(format!("slack-threads/{id}/files/F1"));
    assert!(!dir.exists() || std::fs::read_dir(&dir).unwrap().count() == 0);
}

#[tokio::test]
async fn purge_removes_rows_and_dir_but_keeps_avatars() {
    let env = Env::new("delete").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let dir = env.app_data.join(format!("slack-threads/{id}"));
    assert!(dir.exists());
    env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    // In the Trash: a job for it stops and its files stay.
    assert_eq!(
        job::run_job(env.state.ctx(), &id).await,
        job::JobEnd::Deleted
    );
    assert!(dir.exists());
    let out = crate::trash_kinds::thread::purge(&env.db, &env.app_data, &id).await.unwrap();
    assert!(out.leftovers.is_empty());
    assert!(!dir.exists());
    for table in ["slack_threads", "slack_messages", "slack_files"] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&env.db)
            .await
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    assert!(
        env.app_data
            .join("slack-cache/avatars/T1")
            .read_dir()
            .unwrap()
            .count()
            > 0
    );
    assert!(env
        .events
        .changed
        .lock()
        .unwrap()
        .contains(&(id.clone(), "deleted".into())));
    // A job for a deleted row stops without re-creating the dir.
    assert_eq!(
        job::run_job(env.state.ctx(), &id).await,
        job::JobEnd::Deleted
    );
    assert!(!dir.exists());
}

/// A download slower than the 30 s API timeout still completes while it
/// keeps making progress; a stalled one fails on the idle timeout.
#[tokio::test]
async fn slow_downloads_use_an_idle_timeout() {
    let env = Env::with_config("slow", FakeEngine::new(), |h| {
        h.timeout = Duration::from_millis(300);
        h.download_idle_timeout = Duration::from_millis(400);
    })
    .await;
    env.seed_thread();
    env.mock.with(|d| {
        // F1: 8 × 100 ms ≈ 0.8 s total, never idle > 400 ms.
        d.slow.insert("F1".into(), (8, Duration::from_millis(100)));
        // F2: a single chunk after 1 s of silence → stalled.
        d.slow.insert("F2".into(), (1, Duration::from_millis(1000)));
        let parent = &mut d.replies.get_mut(ROOT).unwrap()[0][0];
        parent["files"][0]["size"] = json!(32);
    });
    let id = env.add(LINK).await;
    env.run(&id).await;
    let v = env.view(&id).await;
    let by = |sid: &str| {
        v.files
            .iter()
            .find(|f| f.slack_file_id.as_deref() == Some(sid))
            .unwrap()
            .clone()
    };
    assert_eq!(by("F1").download_status, "done");
    let p = by("F1").file_path.unwrap();
    assert_eq!(std::fs::read(p).unwrap().len(), 32);
    assert_eq!(by("F2").download_status, "error");
    assert_eq!(by("F2").download_error.as_deref(), Some("download stalled"));
    assert_eq!(env.status(&id).await.2, vec!["files_partial"]);
}

/// A file that becomes unavailable loses its on-disk copy.
#[tokio::test]
async fn unavailable_file_removes_old_copy() {
    let env = Env::new("unavail").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let dir = env.app_data.join(format!("slack-threads/{id}/files/F1"));
    assert!(dir.exists());
    env.mock.with(|d| {
        let parent = &mut d.replies.get_mut(ROOT).unwrap()[0][0];
        parent["files"][0]["mode"] = json!("hidden_by_limit");
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    let v = env.view(&id).await;
    let f1 = v
        .files
        .iter()
        .find(|f| f.slack_file_id.as_deref() == Some("F1"))
        .unwrap();
    assert_eq!(f1.download_status, "unavailable");
    assert!(f1.file_path.is_none());
    assert!(!dir.exists());
}

/// Deleting a thread while its files download leaves nothing.
#[tokio::test]
async fn delete_during_download_leaves_no_files() {
    let env = Env::with_config("deldl", FakeEngine::new(), |h| {
        h.download_idle_timeout = Duration::from_secs(5);
    })
    .await;
    env.seed_thread();
    env.mock.with(|d| {
        d.slow.insert("F1".into(), (10, Duration::from_millis(100)));
        d.slow.insert("F2".into(), (10, Duration::from_millis(100)));
    });
    let id = env.add(LINK).await;
    let (pid, api) = env.state.pop().unwrap();
    let st = env.state.clone();
    let job = tokio::spawn(async move { job::run_job(st.ctx(), &pid).await });
    // Wait until both downloads are streaming, then delete the thread.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while env.mock.requests("/files/").len() < 2 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    env.state.delete(std::slice::from_ref(&id)).await.unwrap();
    assert_eq!(job.await.unwrap(), job::JobEnd::Deleted);
    let _ = api;
    // The downloads stopped with the job; the purge then removes everything.
    crate::trash_kinds::thread::purge(&env.db, &env.app_data, &id).await.unwrap();
    // Give any straggler a chance to (wrongly) write.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!env.app_data.join(format!("slack-threads/{id}")).exists());
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slack_files")
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}
