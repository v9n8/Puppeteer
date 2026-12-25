use super::*;
use std::time::{Duration, Instant};

// Startup path: the sidecar doesn't read its stdin (stuck at startup) and the
// first prompt is far larger than the pipe buffer (e.g. base64 images). Start
// must still return at once with the run registered — and Stop must work.
#[tokio::test]
async fn large_first_prompt_to_non_reading_sidecar_never_blocks_start() {
    let mut cmd = Command::new("sleep");
    cmd.arg("30").stdin(std::process::Stdio::piped());
    crate::runs::sidecar::detach_process_group(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let pgid = child.id().unwrap();
    let input = child
        .stdin
        .take()
        .map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let first_line = Some(format!(
        "{{\"type\":\"prompt\",\"text\":\"{}\"}}\n",
        "x".repeat(8 * 1024 * 1024)
    ));

    // Same sequence as start_run_inner: register, then queue the first turn.
    let registry = crate::runs::new_registry();
    let started = Instant::now();
    registry.lock().await.insert(
        "r1".to_string(),
        RunHandles {
            proc: None,
            pgid: Some(pgid),
            child,
            stdin: input.clone(),
            session_id: Arc::new(TokioMutex::new(None)),
            log_buf: Arc::new(TokioMutex::new(LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: None,
            codex_account_id: None,
            turn_gate: TurnGate::default(),
            generation: 0,
        },
    );
    queue_first_prompt(input.as_ref(), first_line);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "start must not wait on the pipe"
    );
    assert!(registry.lock().await.contains_key("r1"));

    // Stop works while the first prompt is still stuck in the pipe.
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE runs (id TEXT PRIMARY KEY, status TEXT, finished_at TEXT, last_activity_at TEXT, started_at TEXT)")
        .execute(&db)
        .await
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(5),
        cancel_run_inner(&registry, &db, "r1", true),
    )
    .await
    .expect("cancel must not block on the stuck write")
    .unwrap();
    assert!(!registry.lock().await.contains_key("r1"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !crate::runs::sidecar::kill_process_group(pgid),
        "the sidecar group was killed"
    );
}
