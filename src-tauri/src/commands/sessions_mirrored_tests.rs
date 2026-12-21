//! `runs.mirrored` marks a session's origin (UX-174): only the mirror import of a Claude or Codex
//! session sets it, a later sync keeps it, and an app-created session synced later stays unmarked.

use super::*;

fn exchange(cwd: &str, at: &str, prompt: &str) -> String {
    let user = serde_json::json!({"type": "user", "cwd": cwd, "timestamp": at, "message": {"role": "user", "content": prompt}});
    let reply = serde_json::json!({"type": "assistant", "cwd": cwd, "timestamp": at,
        "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}});
    format!("{user}\n{reply}\n")
}

async fn project_db(cwd: &str) -> sqlx::SqlitePool {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(cwd)
        .execute(&db)
        .await
        .unwrap();
    db
}

async fn mirrored(db: &sqlx::SqlitePool, id: &str) -> i64 {
    sqlx::query_scalar("SELECT mirrored FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_claude_import_is_marked_and_keeps_the_mark_while_an_app_session_does_not_get_it() {
    let root = std::env::temp_dir().join(format!("puppeteer-mirrored-{}", Uuid::new_v4()));
    let cwd = root.join("proj").to_str().unwrap().to_string();
    let store = root.join("store").join(encode_project_dir(&cwd));
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&store).unwrap();
    let db = project_db(&cwd).await;
    let dirs = [store.clone()];

    // An app-created session whose transcript later grows at a terminal.
    let app_transcript = store.join("s-app.jsonl");
    let app_first = exchange(&cwd, "2026-12-01T07:00:00Z", "from the app");
    fs::write(&app_transcript, &app_first).unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, started_at, created_at, finished_at)
         VALUES ('app', 'p1', 'session', 'done', 'claude', 's-app', ?, ?, '2026-12-01T07:00:01+00:00', 'c', '2026-12-01T07:00:05+00:00')",
    )
    .bind(app_transcript.to_str().unwrap())
    .bind(app_first.len() as i64)
    .execute(&db)
    .await
    .unwrap();
    fs::write(&app_transcript, app_first + &exchange(&cwd, "2026-12-02T03:00:00Z", "in the CLI")).unwrap();
    let outcome = upsert_claude_session_in(&db, "p1", "p", &cwd, &cwd, "s-app", &dirs, Some(&app_transcript), true).await;
    assert!(matches!(outcome, Ok(SyncOutcome::Updated(_))));
    assert_eq!(mirrored(&db, "app").await, 0);

    // A session started in the Claude Code CLI.
    let cli_transcript = store.join("s-cli.jsonl");
    let cli_first = exchange(&cwd, "2026-12-01T08:00:00Z", "from the CLI");
    fs::write(&cli_transcript, &cli_first).unwrap();
    let sync = || upsert_claude_session_in(&db, "p1", "p", &cwd, &cwd, "s-cli", &dirs, Some(&cli_transcript), true);
    let Ok(SyncOutcome::Imported(cli_id)) = sync().await else { panic!("not imported") };
    assert_eq!(mirrored(&db, &cli_id).await, 1);

    // A new turn synced later keeps the origin.
    fs::write(&cli_transcript, cli_first + &exchange(&cwd, "2026-12-02T04:00:00Z", "one more")).unwrap();
    assert!(matches!(sync().await, Ok(SyncOutcome::Updated(_))));
    assert_eq!(mirrored(&db, &cli_id).await, 1);

    // History reports it.
    let runs = crate::commands::github::list_runs_inner(&db, "p1").await.unwrap();
    let flag = |id: &str| runs.iter().find(|r| r.id == id).map(|r| r.mirrored);
    assert_eq!(flag(&cli_id), Some(true));
    assert_eq!(flag("app"), Some(false));

    let _ = fs::remove_dir_all(crate::data_root::get().runs_dir(&cwd));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_codex_import_is_marked() {
    let root = std::env::temp_dir().join(format!("puppeteer-mirrored-{}", Uuid::new_v4()));
    let cwd = root.join("proj").to_str().unwrap().to_string();
    fs::create_dir_all(&cwd).unwrap();
    let db = project_db(&cwd).await;
    let rollout = root.join("rollout-thread-1.jsonl");
    let meta = serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd, "id": "thread-1", "model": "gpt-x"}});
    let user = serde_json::json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Build me a thing"}});
    let reply = serde_json::json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "Sure"}});
    fs::write(&rollout, format!("{meta}\n{user}\n{reply}\n")).unwrap();

    let outcome = crate::commands::codex_sessions::upsert_codex_session_file(&db, "p1", "p", &cwd, Some(&cwd), "thread-1", &rollout, true).await;
    let Ok(SyncOutcome::Imported(id)) = outcome else { panic!("not imported") };
    assert_eq!(mirrored(&db, &id).await, 1);

    let _ = fs::remove_dir_all(crate::data_root::get().runs_dir(&cwd));
    let _ = fs::remove_dir_all(&root);
}
