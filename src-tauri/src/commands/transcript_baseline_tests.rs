//! A warm Claude process's own transcript writes (its turn, and the bookkeeping tail
//! the CLI appends when the parked process is closed) never rebuild the run's log;
//! growth after it exited still does.

use super::*;
use crate::commands::sessions::{encode_project_dir, parse_transcript, upsert_claude_session_in, upsert_session_run_core, SyncOutcome};
use std::fs;
use uuid::Uuid;

fn exchange(cwd: &str, at: &str, prompt: &str) -> String {
    let user = serde_json::json!({"type": "user", "uuid": Uuid::new_v4().to_string(), "cwd": cwd, "timestamp": at,
        "message": {"role": "user", "content": prompt}});
    let assistant = serde_json::json!({"type": "assistant", "uuid": Uuid::new_v4().to_string(), "cwd": cwd, "timestamp": at,
        "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}});
    format!("{user}\n{assistant}\n")
}

/// What the CLI appends on exit: no entry, nothing to mirror.
fn exit_tail(session_id: &str) -> String {
    [
        serde_json::json!({"type": "last-prompt", "lastPrompt": "fix it", "sessionId": session_id}),
        serde_json::json!({"type": "ai-title", "aiTitle": "Fix it", "sessionId": session_id}),
        serde_json::json!({"type": "cost-state", "sessionId": session_id}),
    ]
    .iter()
    .map(|v| format!("{v}\n"))
    .collect()
}

/// The app's own log of the turn: a prompt with quote cards and a Rewind marker.
const APP_LOG: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"fix it\"},\"turn\":1,\"quote_set\":\"q1\"}\n\
{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n\
{\"type\":\"result\",\"subtype\":\"success\",\"total_cost_usd\":0.01}\n";

/// Generations far from the registry's, as these tests set the app-wide warm state.
const WARM: u64 = 1 << 60;

/// When the fixture's run parked: its `finished_at`.
fn park_time() -> DateTime<Utc> {
    "2026-12-10T08:38:40Z".parse().unwrap()
}

/// Parked at [`park_time`] and left alone since (no adopt, no wake).
fn park(f: &Fixture, generation: u64) {
    hold_at(&f.run_id, generation, park_time());
    crate::runs::warm_idle::quiet_for_test(generation);
}

/// The lines a Stop hook writes at the turn's end, which the CLI may flush after the park.
fn stop_hook_lines(session_id: &str, at: &str) -> String {
    [
        serde_json::json!({"type": "attachment", "uuid": Uuid::new_v4().to_string(), "sessionId": session_id, "timestamp": at,
            "attachment": {"type": "hook_success", "hookEvent": "Stop"}}),
        serde_json::json!({"type": "system", "subtype": "stop_hook_summary", "uuid": Uuid::new_v4().to_string(),
            "sessionId": session_id, "timestamp": at}),
        // No readable time: not counted.
        serde_json::json!({"type": "system", "uuid": Uuid::new_v4().to_string(), "sessionId": session_id}),
    ]
    .iter()
    .map(|v| format!("{v}\n"))
    .collect()
}

fn set_age(path: &Path, secs_ago: u64) {
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(secs_ago);
    fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
}

fn append(path: &Path, text: &str) {
    use std::io::Write;
    fs::File::options().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

struct Fixture {
    root: PathBuf,
    cwd: String,
    store: PathBuf,
    db: sqlx::SqlitePool,
    run_id: String,
    session_id: String,
    transcript: PathBuf,
    log: PathBuf,
}

impl Fixture {
    /// A finished Claude run whose transcript holds its first turn, its log written by
    /// the app 200s ago (a park's `IDLE` later the tail lands well past the 5s margin).
    async fn new(engine: &str, transcript_path: bool, synced_size: bool) -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-baseline-{}", Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        let store = root.join("store").join(encode_project_dir(&cwd));
        fs::create_dir_all(&store).unwrap();
        let (run_id, session_id) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        let transcript = store.join(format!("{session_id}.jsonl"));
        let first = exchange(&cwd, "2026-12-10T08:38:00Z", "fix it");
        fs::write(&transcript, &first).unwrap();
        let runs_dir = crate::data_root::get().runs_dir(&cwd);
        fs::create_dir_all(&runs_dir).unwrap();
        let log = runs_dir.join(format!("{run_id}.log"));
        fs::write(&log, APP_LOG).unwrap();
        set_age(&log, 200);
        set_age(&transcript, 200);

        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at, finished_at)
             VALUES (?, 'p1', 'session', 'done', ?, ?, ?, ?, 'c', '2026-12-10T08:38:40+00:00')",
        )
        .bind(&run_id)
        .bind(engine)
        .bind(&session_id)
        .bind(transcript_path.then(|| transcript.to_str().unwrap().to_string()))
        .bind(synced_size.then_some(first.len() as i64))
        .execute(&db)
        .await
        .unwrap();
        Fixture { root, cwd, store, db, run_id, session_id, transcript, log }
    }

    async fn sync(&self) -> SyncOutcome {
        let dirs = [self.store.clone()];
        upsert_claude_session_in(&self.db, "p1", "p", &self.cwd, &self.cwd, &self.session_id, &dirs, Some(&self.transcript), true)
            .await
            .unwrap()
    }

    async fn record(&self) {
        record_in(&self.db, &self.run_id, std::slice::from_ref(&self.store)).await;
    }

    async fn baseline(&self) -> (Option<String>, Option<i64>) {
        let row = sqlx::query("SELECT transcript_path, transcript_synced_size FROM runs WHERE id = ?")
            .bind(&self.run_id)
            .fetch_one(&self.db)
            .await
            .unwrap();
        (row.get("transcript_path"), row.get("transcript_synced_size"))
    }

    fn log_text(&self) -> String {
        fs::read_to_string(&self.log).unwrap()
    }

    fn transcript_len(&self) -> i64 {
        fs::metadata(&self.transcript).unwrap().len() as i64
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        held().retain(|(id, _), _| *id != self.run_id);
        let _ = fs::remove_file(&self.log);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn the_exit_tail_of_a_closed_warm_process_keeps_the_quote_cards() {
    // A native run never mirrored: no transcript path, no size.
    let f = Fixture::new("claude", false, false).await;
    // Park: held, baseline recorded before the run reads `done`.
    hold(&f.run_id, 7);
    f.record().await;
    assert!(is_held(&f.run_id));
    // IDLE closes the process; the CLI appends its tail > 5s after the log's mtime.
    append(&f.transcript, &exit_tail(&f.session_id));
    // A watcher event between the tail and the drain end.
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    // The drain ends: the tail is recorded as mirrored, the run is unheld.
    release(&f.db, &f.run_id, 7).await;
    assert!(!is_held(&f.run_id));
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    assert_eq!(f.log_text(), APP_LOG);
    assert_eq!(f.baseline().await, (Some(f.transcript.to_str().unwrap().to_string()), Some(f.transcript_len())));
}

#[tokio::test]
async fn a_turn_on_an_already_mirrored_transcript_keeps_quote_and_turn() {
    // An earlier external sync set the size; the app then resumed the same file.
    let f = Fixture::new("claude", true, true).await;
    append(&f.transcript, &exchange(&f.cwd, "2026-12-10T08:40:00Z", "and the tests"));
    hold(&f.run_id, 3);
    f.record().await;
    append(&f.transcript, &exit_tail(&f.session_id));
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    release(&f.db, &f.run_id, 3).await;
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    let log = f.log_text();
    assert!(log.contains("\"quote_set\":\"q1\"") && log.contains("\"turn\":1"));
}

#[tokio::test]
async fn growth_after_the_process_exited_still_rebuilds_the_log() {
    let f = Fixture::new("claude", false, false).await;
    hold(&f.run_id, 1);
    f.record().await;
    append(&f.transcript, &exit_tail(&f.session_id));
    release(&f.db, &f.run_id, 1).await;
    // The session continued at a terminal.
    append(&f.transcript, &exchange(&f.cwd, "2026-12-10T09:00:00Z", "one more fix"));
    assert!(matches!(f.sync().await, SyncOutcome::Updated(_)));
    assert!(f.log_text().contains("one more fix"));
    let at: String = sqlx::query_scalar("SELECT last_activity_at FROM runs WHERE id = ?")
        .bind(&f.run_id)
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(at, "2026-12-10T09:00:00+00:00");
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
}

#[tokio::test]
async fn a_resync_rebuilds_a_held_run() {
    let f = Fixture::new("claude", true, true).await;
    hold(&f.run_id, 2);
    let outcome = upsert_session_run_core(
        &f.db, "p1", "p", &f.cwd, &f.cwd, &f.session_id, "claude", &f.transcript, parse_transcript, true, true,
    )
    .await
    .unwrap();
    assert!(matches!(outcome, SyncOutcome::Updated(_)));
    // Rebuilt from the transcript: the Rewind marker and the result line are gone (a
    // matched prompt keeps its quote set since RT-53, so that no longer tells).
    let log = f.log_text();
    assert!(!log.contains("\"turn\":1") && !log.contains("total_cost_usd"), "{log}");
}

#[tokio::test]
async fn the_baseline_is_the_copy_the_cli_writes_to() {
    let f = Fixture::new("claude", false, false).await;
    // The home store has a copy with a later entry; the run resumed into `f.transcript`.
    let home = f.root.join("home").join(encode_project_dir(&f.cwd));
    fs::create_dir_all(&home).unwrap();
    let home_copy = home.join(format!("{}.jsonl", f.session_id));
    fs::write(&home_copy, exchange(&f.cwd, "2026-12-10T08:59:00Z", "elsewhere") + &exit_tail(&f.session_id)).unwrap();
    sqlx::query("UPDATE runs SET transcript_path = ? WHERE id = ?")
        .bind(f.transcript.to_str().unwrap())
        .bind(&f.run_id)
        .execute(&f.db)
        .await
        .unwrap();
    let dirs = [home.clone(), f.store.clone()];
    record_in(&f.db, &f.run_id, &dirs).await;
    assert_eq!(f.baseline().await, (Some(f.transcript.to_str().unwrap().to_string()), Some(f.transcript_len())));

    // Nothing tracked: the copy with the latest entry is the one just written.
    sqlx::query("UPDATE runs SET transcript_path = NULL, transcript_synced_size = NULL WHERE id = ?")
        .bind(&f.run_id)
        .execute(&f.db)
        .await
        .unwrap();
    record_in(&f.db, &f.run_id, &dirs).await;
    let home_len = fs::metadata(&home_copy).unwrap().len() as i64;
    assert_eq!(f.baseline().await, (Some(home_copy.to_str().unwrap().to_string()), Some(home_len)));
}

#[tokio::test]
async fn a_turn_that_did_not_park_keeps_the_quote_cards() {
    // Keep-warm off: never held; the drain end records the finishing write. A resume
    // pointed the path at this copy and cleared the size.
    let f = Fixture::new("claude", true, false).await;
    append(&f.transcript, &exit_tail(&f.session_id));
    release(&f.db, &f.run_id, 9).await;
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    assert!(f.log_text().contains("\"quote_set\":\"q1\""));
}

#[tokio::test]
async fn a_codex_run_is_left_as_it_was() {
    let f = Fixture::new("codex", false, false).await;
    f.record().await;
    assert_eq!(f.baseline().await, (None, None));
}

#[tokio::test]
async fn a_terminal_turn_written_while_held_is_mirrored_at_the_close() {
    let f = Fixture::new("claude", false, false).await;
    park(&f, WARM + 4);
    f.record().await;
    // Within the park, `claude --resume` at a terminal adds a turn to the same file.
    append(&f.transcript, &exchange(&f.cwd, "2026-12-10T09:00:00Z", "one more fix"));
    append(&f.transcript, &exit_tail(&f.session_id));
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    // The parked process closes. No later file event is needed for the rebuild.
    assert!(release(&f.db, &f.run_id, WARM + 4).await.is_some());
    crate::runs::warm_idle::take_quiet(WARM + 4);
    assert!(!is_held(&f.run_id));
    assert!(f.log_text().contains("one more fix"));
    let at: String = sqlx::query_scalar("SELECT last_activity_at FROM runs WHERE id = ?")
        .bind(&f.run_id)
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(at, "2026-12-10T09:00:00+00:00");
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
}

#[tokio::test]
async fn an_adopted_turn_that_does_not_park_again_is_the_apps_own() {
    let f = Fixture::new("claude", false, false).await;
    hold(&f.run_id, 5);
    f.record().await;
    // The parked process is adopted for the next turn, which then ends without a park.
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = ?").bind(&f.run_id).execute(&f.db).await.unwrap();
    append(&f.transcript, &exchange(&f.cwd, "2026-12-10T08:41:00Z", "and the tests"));
    append(&f.transcript, &exit_tail(&f.session_id));
    assert!(release(&f.db, &f.run_id, 5).await.is_none());
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
    assert_eq!(f.log_text(), APP_LOG);
}

#[tokio::test]
async fn an_adopted_turn_killed_before_the_close_keeps_the_quote_cards() {
    let f = Fixture::new("claude", false, false).await;
    // Parked, then adopted: the hold stays, the process is no longer quiet.
    hold(&f.run_id, 1 << 60);
    f.record().await;
    // The adopted turn writes, then is killed: the row reads cancelled before the close.
    append(&f.transcript, &exchange(&f.cwd, "2099-01-01T00:00:00Z", "and the tests"));
    sqlx::query("UPDATE runs SET status = 'cancelled' WHERE id = ?").bind(&f.run_id).execute(&f.db).await.unwrap();
    append(&f.transcript, &exit_tail(&f.session_id));
    assert!(release(&f.db, &f.run_id, 1 << 60).await.is_none());
    assert_eq!(f.log_text(), APP_LOG);
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
}

#[tokio::test]
async fn stop_hook_lines_flushed_after_the_park_keep_the_quote_cards() {
    let f = Fixture::new("claude", false, false).await;
    park(&f, WARM + 6);
    f.record().await;
    // Stamped within the flush margin of the park, then IDLE closes the process.
    append(&f.transcript, &stop_hook_lines(&f.session_id, "2026-12-10T08:38:43Z"));
    append(&f.transcript, &exit_tail(&f.session_id));
    assert!(release(&f.db, &f.run_id, WARM + 6).await.is_none());
    crate::runs::warm_idle::take_quiet(WARM + 6);
    assert_eq!(f.log_text(), APP_LOG);
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
}

#[tokio::test]
async fn a_wake_turn_while_parked_keeps_the_quote_cards() {
    let f = Fixture::new("claude", false, false).await;
    park(&f, WARM + 8);
    f.record().await;
    // The parked CLI runs a turn by itself: its output reaches the still-running drain.
    crate::runs::warm_idle::engine_traffic(WARM + 8, &serde_json::json!({ "type": "assistant" }));
    append(&f.transcript, &exchange(&f.cwd, "2026-12-10T09:00:00Z", "wake"));
    append(&f.transcript, &exit_tail(&f.session_id));
    assert!(release(&f.db, &f.run_id, WARM + 8).await.is_none());
    crate::runs::warm_idle::take_quiet(WARM + 8);
    assert_eq!(f.log_text(), APP_LOG);
    assert_eq!(f.baseline().await.1, Some(f.transcript_len()));
}
