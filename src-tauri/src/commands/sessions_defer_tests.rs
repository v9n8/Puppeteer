//! A new external session is held back only while a run of its own engine is
//! still starting here (no session_id yet): that run may be the same session.

use super::*;

fn exchange(cwd: &str) -> String {
    let user = serde_json::json!({"type": "user", "cwd": cwd, "timestamp": "2026-12-11T10:14:35Z",
        "message": {"role": "user", "content": "fix it"}});
    let reply = serde_json::json!({"type": "assistant", "cwd": cwd, "timestamp": "2026-12-11T10:14:40Z",
        "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}});
    format!("{user}\n{reply}\n")
}

/// Sync a new Claude session while one other run (`engine`, `session_id`) is running.
async fn sync_beside_running(engine: &str, session_id: Option<&str>) -> SyncOutcome {
    let root = std::env::temp_dir().join(format!("puppeteer-defer-{}", Uuid::new_v4()));
    let cwd = root.join("proj").to_str().unwrap().to_string();
    fs::create_dir_all(&cwd).unwrap();
    let new_session = Uuid::new_v4().to_string();
    let transcript = root.join(format!("{new_session}.jsonl"));
    fs::write(&transcript, exchange(&cwd)).unwrap();

    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(&cwd)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, status, engine, session_id, created_at) VALUES ('r1', 'p1', 'session', 'running', ?, ?, 'c')")
        .bind(engine)
        .bind(session_id)
        .execute(&db)
        .await
        .unwrap();

    let outcome = upsert_session_run_core(&db, "p1", "p", &cwd, &cwd, &new_session, "claude", &transcript, parse_transcript, true, false)
        .await
        .unwrap();
    let _ = fs::remove_dir_all(crate::data_root::get().runs_dir(&cwd));
    let _ = fs::remove_dir_all(&root);
    outcome
}

#[tokio::test]
async fn a_starting_run_of_the_same_engine_defers_the_import() {
    assert!(matches!(sync_beside_running("claude", None).await, SyncOutcome::Skipped));
}

#[tokio::test]
async fn a_running_run_of_the_other_engine_does_not_defer_it() {
    assert!(matches!(sync_beside_running("codex", None).await, SyncOutcome::Imported(_)));
}

#[tokio::test]
async fn a_running_run_that_knows_its_session_does_not_defer_it() {
    assert!(matches!(sync_beside_running("claude", Some("s-other")).await, SyncOutcome::Imported(_)));
}
