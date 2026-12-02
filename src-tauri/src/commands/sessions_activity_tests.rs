//! History's "last activity" of a mirrored session follows its last message, not
//! the transcript's mtime: Claude Code also appends bookkeeping lines (e.g.
//! `artifact-autoreact-ledger`, about hourly) to a session nobody is working on.

use super::*;

fn line(kind: &str, cwd: &str, at: &str, text: &str) -> String {
    let message = if kind == "user" {
        serde_json::json!({"role": "user", "content": text})
    } else {
        serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": text}]})
    };
    serde_json::json!({"type": kind, "cwd": cwd, "timestamp": at, "message": message}).to_string() + "\n"
}

fn exchange(cwd: &str, at: &str, prompt: &str) -> String {
    line("user", cwd, at, prompt) + &line("assistant", cwd, at, "ok")
}

const LEDGER: &str = "{\"type\":\"artifact-autoreact-ledger\",\"v\":1,\"artifacts\":{}}\n";

#[test]
fn the_last_message_time_skips_sidechains_and_bookkeeping_lines() {
    let sidechain = serde_json::json!({"type": "assistant", "isSidechain": true, "timestamp": "2026-12-01T09:00:00Z", "message": {"role": "assistant", "content": "sub"}});
    let attachment = serde_json::json!({"type": "attachment", "timestamp": "2026-12-01T09:30:00Z"});
    let content = exchange("/proj", "2026-12-01T07:29:59.031Z", "hi") + &format!("{sidechain}\n{attachment}\n") + LEDGER;
    let file = std::env::temp_dir().join(format!("puppeteer-activity-{}.jsonl", Uuid::new_v4()));
    fs::write(&file, content).unwrap();
    let parsed = parse_transcript(&file, "/proj").expect("a session");
    assert_eq!(parsed.last_message_at.as_deref(), Some("2026-12-01T07:29:59.031Z"));
    assert_eq!(activity_at(&parsed, &file), "2026-12-01T07:29:59.031+00:00");
    let _ = fs::remove_file(&file);
}

#[tokio::test]
async fn a_bookkeeping_line_does_not_bump_last_activity_but_a_new_turn_does() {
    let root = std::env::temp_dir().join(format!("puppeteer-activity-{}", Uuid::new_v4()));
    let project = root.join("proj");
    let cwd = project.to_str().unwrap().to_string();
    let store = root.join("store").join(encode_project_dir(&cwd));
    fs::create_dir_all(project.join(".puppeteer").join("runs")).unwrap();
    fs::create_dir_all(&store).unwrap();
    let transcript = store.join("s1.jsonl");
    let first = exchange(&cwd, "2026-12-01T07:29:59Z", "write the runbook");
    fs::write(&transcript, &first).unwrap();

    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(&cwd)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at, finished_at, last_activity_at)
         VALUES ('r1', 'p1', 'session', 'done', 'claude', 's1', ?, ?, 'c', '2026-12-01T07:47:16+00:00', '2026-12-01T07:47:16+00:00')",
    )
    .bind(transcript.to_str().unwrap())
    .bind(first.len() as i64)
    .execute(&db)
    .await
    .unwrap();
    let dirs = [store.clone()];
    let sync = || upsert_claude_session_in(&db, "p1", "p", &cwd, &cwd, "s1", &dirs, Some(&transcript), true);
    let activity = || async {
        sqlx::query_scalar::<_, String>("SELECT last_activity_at FROM runs WHERE id = 'r1'").fetch_one(&db).await.unwrap()
    };

    // Claude Code appends its ledger hours later (the file's mtime is now).
    fs::write(&transcript, first.clone() + LEDGER).unwrap();
    assert!(matches!(sync().await, Ok(SyncOutcome::Updated(_))));
    assert_eq!(activity().await, "2026-12-01T07:47:16+00:00");

    // A turn typed at a terminal is real activity, stamped at its own time.
    fs::write(&transcript, first + LEDGER + &exchange(&cwd, "2026-12-02T03:00:00Z", "one more fix")).unwrap();
    assert!(matches!(sync().await, Ok(SyncOutcome::Updated(_))));
    assert_eq!(activity().await, "2026-12-02T03:00:00+00:00");
    let _ = fs::remove_dir_all(&root);
}
