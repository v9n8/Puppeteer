//! The window through the app's hooks: the sync (import, growth, the RT-58 move to a
//! continued file) and Re-sync. The app's reader is used, its cache seeded under each
//! test's own account dir, so no probe runs.

use super::tests::{lines, with, Fixture, OPUS, SONNET};
use super::*;
use crate::commands::sessions::{parse_transcript, upsert_claude_session_in};
use serde_json::json;
use std::fs;

pub(super) fn exchange(cwd: &str, at: &str, prompt: &str, model: &str) -> String {
    let user = json!({"type": "user", "cwd": cwd, "timestamp": at, "message": {"role": "user", "content": prompt}});
    let reply = json!({"type": "assistant", "cwd": cwd, "timestamp": at, "message": {"role": "assistant", "model": model,
        "content": [{"type": "text", "text": "ok"}], "usage": {"input_tokens": 10, "output_tokens": 5}}});
    format!("{user}\n{reply}\n")
}

fn context_lines(log: &str) -> usize {
    log.lines().filter(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "context_usage")).count()
}

/// The hooks in the sync and in Re-sync, through the app's reader: its cache is seeded
/// under this test's own account dir, so no probe runs.
#[tokio::test]
async fn the_real_hooks_append_after_import_growth_and_resync() {
    let fx = Fixture::new().await;
    READER.seed(fx.key(OPUS), Ok(1_000_000));
    let store = fx.store(&fx.acct);
    let file = store.join("s-cli.jsonl");
    fs::write(&file, exchange(&fx.cwd, "2026-12-01T08:00:00Z", "from the CLI", OPUS)).unwrap();
    let dirs = [store.clone()];
    let sync = || upsert_claude_session_in(&fx.db, "p1", "p", &fx.cwd, &fx.cwd, "s-cli", &dirs, Some(&file), true);
    let line = format!("{}\n", window_line(OPUS, 1_000_000));
    let expected = || parse_transcript(&file, &fx.cwd).unwrap().log + &line;
    let Ok(SyncOutcome::Imported(id)) = sync().await else { panic!("not imported") };
    assert_eq!(fx.read(&id), expected());

    // A new turn rebuilds the log: the line comes back once, at the end.
    let mut grown = fs::read_to_string(&file).unwrap();
    grown.push_str(&exchange(&fx.cwd, "2026-12-02T08:00:00Z", "one more", OPUS));
    fs::write(&file, &grown).unwrap();
    assert!(matches!(sync().await, Ok(SyncOutcome::Updated(_))));
    assert_eq!(fx.read(&id), expected());
    assert_eq!(context_lines(&fx.read(&id)), 1);

    // Re-sync of a session synced before this task: unchanged, then rebuilt.
    let stores = crate::commands::run_resync::Stores { claude_dirs: dirs.to_vec(), codex_roots: Vec::new() };
    let registry = crate::runs::new_registry();
    let parsed = parse_transcript(&file, &fx.cwd).unwrap().log;
    fs::write(fx.log(&id), &parsed).unwrap();
    let out = crate::commands::run_resync::resync(&fx.db, &registry, &id, &stores).await.unwrap();
    assert!(out.unchanged);
    assert_eq!(fx.read(&id), expected());
    sqlx::query("UPDATE runs SET transcript_synced_size = 1 WHERE id = ?").bind(&id).execute(&fx.db).await.unwrap();
    fs::write(fx.log(&id), &parsed).unwrap();
    let out = crate::commands::run_resync::resync(&fx.db, &registry, &id, &stores).await.unwrap();
    assert!(!out.unchanged);
    assert_eq!(fx.read(&id), expected());
    fx.clean(&[id.as_str()]);
}

/// The CLI continued the session in a new file (RT-58): the sync that moves the run to it
/// gives the rebuilt log its window too.
#[tokio::test]
async fn a_run_moved_to_the_continued_file_gets_the_window() {
    let fx = Fixture::new().await;
    READER.seed(fx.key(SONNET), Ok(1_000_000));
    let store = fx.store(&fx.acct);
    let (a, b) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    let record = |sid: &str, minute: u32, model: Option<&str>| {
        let message = match model {
            None => json!({"role": "user", "content": format!("prompt {minute}")}),
            Some(model) => json!({"role": "assistant", "model": model, "content": [{"type": "text", "text": "ok"}],
                "usage": {"input_tokens": 10, "output_tokens": 1}}),
        };
        let kind = if model.is_some() { "assistant" } else { "user" };
        json!({"type": kind, "uuid": format!("x{minute}"), "sessionId": sid, "cwd": fx.cwd, "isSidechain": false,
            "timestamp": format!("2026-12-23T10:{minute:02}:00.000Z"), "message": message})
    };
    let first = [record(&a, 1, None), record(&a, 2, Some(OPUS))];
    let moved = json!({"type": "continued-in", "timestamp": "2026-12-23T10:50:00.000Z", "sessionId": a, "continuedInSessionId": b});
    fs::write(store.join(format!("{a}.jsonl")), lines(&with(&first, &[moved]))).unwrap();
    let mut next: Vec<Value> = first.iter().map(|r| {
        let mut r = r.clone();
        r["sessionId"] = json!(b);
        r["requestSessionId"] = json!(a);
        r
    }).collect();
    next.extend([record(&b, 3, None), record(&b, 4, Some(SONNET))]);
    fs::write(store.join(format!("{b}.jsonl")), lines(&next)).unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title_auto, created_at, mirrored)
         VALUES ('r-cont', 'p1', 'session', 'done', 'claude', ?, ?, 1, 'c', 1)",
    )
    .bind(&a)
    .bind(store.join(format!("{a}.jsonl")).to_str().unwrap())
    .execute(&fx.db)
    .await
    .unwrap();
    let dirs = [store.clone()];
    let out = upsert_claude_session_in(&fx.db, "p1", "p", &fx.cwd, &fx.cwd, &a, &dirs, None, true).await;
    assert!(matches!(out, Ok(SyncOutcome::Updated(ref id)) if id == "r-cont"));
    let log = fx.read("r-cont");
    assert!(log.ends_with(&format!("{}\n", window_line(SONNET, 1_000_000))), "{log}");
    assert_eq!(context_lines(&log), 1);
    fx.clean(&["r-cont"]);
}
