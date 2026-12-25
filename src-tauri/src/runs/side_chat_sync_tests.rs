//! The mirror sync never rebuilds a side chat's log from its transcript (SE-45): its
//! `side_from` is a byte offset into the app's own log, so a rebuild in another layout
//! loses the side chat's prompt and its tab. Once kept as a session it syncs as before.

use super::*;
use crate::commands::codex_sessions::upsert_codex_session_file;
use crate::commands::sessions::{parse_transcript, upsert_session_run_core, SyncOutcome};
use std::fs;
use uuid::Uuid;

/// The history copied from the main session; the side chat's own turn starts after it.
const HISTORY: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"history\"}}\n";
const OWN_TURN: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"weather in Ha Giang\"}}\n";

fn app_log() -> String {
    format!("{HISTORY}{OWN_TURN}")
}

fn exchange(cwd: &str, at: &str, prompt: &str) -> String {
    let user = serde_json::json!({"type": "user", "cwd": cwd, "timestamp": at, "message": {"role": "user", "content": prompt}});
    let reply = serde_json::json!({"type": "assistant", "cwd": cwd, "timestamp": at,
        "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}});
    format!("{user}\n{reply}\n")
}

/// A main session and its finished side chat of one engine, with the app's own log.
struct Side {
    db: Db,
    root: PathBuf,
    cwd: String,
    id: String,
    log: PathBuf,
}

impl Side {
    async fn new(engine: &str, session: &str) -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-side-sync-{}", Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        fs::create_dir_all(&cwd).unwrap();
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        let (main, id) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, started_at, created_at, finished_at)
             VALUES (?, 'p1', 'session', 'done', ?, ?, '2026-12-25T01:00:00+00:00', 'c', '2026-12-25T01:00:05+00:00')",
        )
        .bind(&main)
        .bind(engine)
        .bind(format!("{session}-main"))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, side_of_run_id, side_from,
                               started_at, created_at, finished_at)
             VALUES (?, 'p1', 'session', 'done', ?, ?, ?, ?, '2026-12-25T01:46:00+00:00', 'c', '2026-12-25T01:47:17+00:00')",
        )
        .bind(&id)
        .bind(engine)
        .bind(session)
        .bind(&main)
        .bind(HISTORY.len() as i64)
        .execute(&db)
        .await
        .unwrap();
        let runs_dir = crate::data_root::get().runs_dir(&cwd);
        fs::create_dir_all(&runs_dir).unwrap();
        let log = runs_dir.join(format!("{id}.log"));
        fs::write(&log, app_log()).unwrap();
        Side { db, root, cwd, id, log }
    }

    /// `file` holds `synced` as of the turn's end, then the tail the CLI wrote when the
    /// app quit before its warm process closed.
    async fn transcript(&self, file: &Path, synced: &str, tail: &str) {
        fs::write(file, format!("{synced}{tail}")).unwrap();
        sqlx::query("UPDATE runs SET transcript_path = ?, transcript_synced_size = ? WHERE id = ?")
            .bind(file.to_str().unwrap())
            .bind(synced.len() as i64)
            .bind(&self.id)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn synced_size(&self) -> Option<i64> {
        sqlx::query_scalar("SELECT transcript_synced_size FROM runs WHERE id = ?").bind(&self.id).fetch_one(&self.db).await.unwrap()
    }

    fn log_text(&self) -> String {
        fs::read_to_string(&self.log).unwrap()
    }

    fn cleanup(&self) {
        let _ = fs::remove_dir_all(crate::data_root::get().runs_dir(&self.cwd));
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn a_claude_side_chat_keeps_its_log_when_its_transcript_grows_and_syncs_again_once_kept() {
    let side = Side::new("claude", "s-side").await;
    let file = side.root.join("s-side.jsonl");
    let synced = exchange(&side.cwd, "2026-12-25T01:47:00Z", "weather in Ha Giang");
    side.transcript(&file, &synced, &exchange(&side.cwd, "2026-12-25T01:48:30Z", "a later line")).await;
    let sync = |force: bool| {
        upsert_session_run_core(&side.db, "p1", "p", &side.cwd, &side.cwd, "s-side", "claude", &file, parse_transcript, false, force)
    };

    // The watcher / reconcile / log-open path, then a Re-sync.
    for force in [false, true] {
        assert!(matches!(sync(force).await, Ok(SyncOutcome::Skipped)), "force = {force}");
        assert_eq!(side.log_text(), app_log(), "force = {force}");
        assert_eq!(side.synced_size().await, Some(synced.len() as i64), "force = {force}");
    }

    // "Open as a new session": a session like any other from now on.
    keep(&side.db, &side.id).await.unwrap();
    assert!(matches!(sync(false).await, Ok(SyncOutcome::Updated(id)) if id == side.id));
    assert_ne!(side.log_text(), app_log());
    assert_eq!(side.synced_size().await, Some(fs::metadata(&file).unwrap().len() as i64));
    side.cleanup();
}

#[tokio::test]
async fn a_codex_side_chat_keeps_its_log_when_its_rollout_grows() {
    let side = Side::new("codex", "thread-side").await;
    let rollout = side.root.join("rollout-thread-side.jsonl");
    let meta = serde_json::json!({"type": "session_meta", "payload": {"cwd": side.cwd, "id": "thread-side", "model": "gpt-x"}});
    let user = serde_json::json!({"type": "event_msg", "payload": {"type": "user_message", "message": "weather in Ha Giang"}});
    let reply = serde_json::json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "Sunny"}});
    let tail = serde_json::json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "a later line"}});
    let synced = format!("{meta}\n{user}\n{reply}\n");
    side.transcript(&rollout, &synced, &format!("{tail}\n")).await;

    let outcome = upsert_codex_session_file(&side.db, "p1", "p", &side.cwd, Some(&side.cwd), "thread-side", &rollout, true).await;
    assert!(matches!(outcome, Ok(SyncOutcome::Skipped)));
    assert_eq!(side.log_text(), app_log());
    assert_eq!(side.synced_size().await, Some(synced.len() as i64));
    side.cleanup();
}
