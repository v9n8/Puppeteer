//! The rollout's last context reading, and how it lands in a run's log.

use super::*;
use crate::commands::codex_sessions::{parse_codex_rollout, upsert_codex_session_file};
use std::path::Path;

const SOL: &str = "gpt-6.2-sol";
const ASTRA: &str = "gpt-6.3-astra";

fn turn(model: &str) -> Value {
    json!({"type": "turn_context", "payload": {"model": model, "cwd": "/proj"}})
}

fn count_line(info: Value) -> Value {
    json!({"type": "event_msg", "payload": {"type": "token_count", "info": info, "rate_limits": null}})
}

/// A `token_count` of current CLIs: the last request plus the (different) cumulative total.
fn measured(tokens: u64, window: u64) -> Value {
    count_line(json!({
        "last_token_usage": {"input_tokens": tokens - 100, "cached_input_tokens": 10, "output_tokens": 100,
            "reasoning_output_tokens": 5, "total_tokens": tokens},
        "total_token_usage": {"input_tokens": 900_000, "output_tokens": 9_000, "total_tokens": 909_000},
        "model_context_window": window,
    }))
}

fn rollout(lines: &[Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn read(lines: &[Value]) -> Option<Reading> {
    last_reading(rollout(lines).as_bytes()).unwrap()
}

fn reading(tokens: Option<u64>, window: Option<u64>, model: Option<&str>) -> Reading {
    Reading { tokens, window, model: model.map(str::to_owned) }
}

#[test]
fn the_last_measured_turn_wins_and_a_later_empty_info_or_the_cumulative_total_never_does() {
    let r = read(&[turn(SOL), measured(50_000, 475_000), measured(103_629, 475_000), count_line(Value::Null)]);
    assert_eq!(r, Some(reading(Some(103_629), Some(475_000), Some(SOL))));
}

#[test]
fn tokens_fall_back_to_input_plus_output_without_a_total() {
    let line = count_line(json!({"last_token_usage": {"input_tokens": 1700, "output_tokens": 80}, "model_context_window": 475_000}));
    assert_eq!(read(&[line]).unwrap().tokens, Some(1780));
}

#[test]
fn the_reading_names_the_model_of_its_own_turn_after_a_switch() {
    let r = read(&[turn(ASTRA), measured(20_000, 258_400), turn(SOL), measured(30_000, 475_000)]).unwrap();
    assert_eq!(r, reading(Some(30_000), Some(475_000), Some(SOL)));
    // A turn started after the last measurement does not rename it.
    let r = read(&[turn(ASTRA), measured(20_000, 258_400), turn(SOL)]).unwrap();
    assert_eq!(r.model.as_deref(), Some(ASTRA));
    // No model anywhere: none is guessed.
    assert_eq!(read(&[measured(20_000, 258_400)]).unwrap().model, None);
}

#[test]
fn a_rollout_without_a_usable_measurement_gives_no_reading() {
    let user = json!({"type": "event_msg", "payload": {"type": "user_message", "message": "token_count?"}});
    assert_eq!(read(&[turn(SOL), user.clone()]), None);
    assert_eq!(read(&[turn(SOL), count_line(Value::Null), count_line(json!({}))]), None);
    assert_eq!(reading_lines(&reading(None, None, Some(SOL)), "th1", None, "rollout:1"), None);
}

#[test]
fn a_partial_measurement_keeps_what_it_has_and_bad_numbers_count_as_absent() {
    let tokens_only = count_line(json!({"last_token_usage": {"total_tokens": 10}}));
    assert_eq!(read(&[tokens_only]), Some(reading(Some(10), None, None)));
    // A flat or older info has no `last_token_usage`: a window only.
    let window_only = count_line(json!({"input_tokens": 500, "model_context_window": 5000}));
    assert_eq!(read(&[window_only]), Some(reading(None, Some(5000), None)));
    for bad in [json!(0), json!(-1), json!(1.5), json!("100"), Value::Null] {
        let total = count_line(json!({"last_token_usage": {"total_tokens": bad}, "model_context_window": bad}));
        assert_eq!(read(&[total]), None, "{bad}");
        let parts = count_line(json!({"last_token_usage": {"input_tokens": bad, "output_tokens": 3}}));
        let expect = (bad == json!(0)).then(|| reading(Some(3), None, None));
        assert_eq!(read(&[parts]), expect, "{bad}");
    }
}

#[test]
fn a_compaction_after_the_reading_keeps_only_its_window() {
    let compacted = json!({"type": "compacted", "payload": {"message": "", "replacement_history": []}});
    let r = read(&[turn(SOL), measured(400_000, 475_000), compacted.clone()]);
    assert_eq!(r, Some(reading(None, Some(475_000), Some(SOL))));
    let r = read(&[turn(SOL), measured(400_000, 475_000), compacted.clone(), measured(26_378, 475_000)]);
    assert_eq!(r, Some(reading(Some(26_378), Some(475_000), Some(SOL))));
    let tokens_only = count_line(json!({"last_token_usage": {"total_tokens": 10}}));
    assert_eq!(read(&[tokens_only, compacted]), None);
}

#[test]
fn older_text_event_and_newer_item_rollouts_both_give_the_reading() {
    let older = [
        json!({"type": "session_meta", "payload": {"cwd": "/proj", "id": "thread-1", "model": "gpt-old"}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Build me a thing"}}),
        json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "Sure"}}),
        measured(1_200, 200_000),
    ];
    assert_eq!(read(&older), Some(reading(Some(1_200), Some(200_000), Some("gpt-old"))));
    let newer = [
        json!({"type": "session_meta", "payload": {"cwd": "/proj", "id": "thread-3", "originator": "codex-tui"}}),
        json!({"type": "event_msg", "payload": {"type": "task_started"}}),
        turn(SOL),
        json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {"type": "UserMessage", "content": [{"type": "text", "text": "Fix the sync"}]}}}),
        json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {"type": "AgentMessage", "content": [{"type": "Text", "text": "Done."}], "phase": "final_answer"}}}),
        measured(103_629, 475_000),
        json!({"type": "event_msg", "payload": {"type": "task_complete"}}),
    ];
    assert_eq!(read(&newer), Some(reading(Some(103_629), Some(475_000), Some(SOL))));
}

/// Gives its bytes, then fails like a network home or a file being replaced.
struct Broken(io::Cursor<Vec<u8>>);

impl io::Read for Broken {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match io::Read::read(&mut self.0, buf)? {
            0 => Err(io::Error::other("connection reset")),
            n => Ok(n),
        }
    }
}

#[test]
fn a_read_error_gives_an_error_not_the_reading_seen_before_it() {
    let head = rollout(&[turn(SOL), measured(1_000, 475_000)]).into_bytes();
    let err = last_reading(BufReader::new(Broken(io::Cursor::new(head)))).unwrap_err();
    assert!(err.to_string().contains("connection reset"), "{err}");
}

fn target_in(dir: &Path, content: &str) -> Target {
    fs::create_dir_all(dir).unwrap();
    let rollout = dir.join("rollout-2026-12-14T11-16-43-thread-1.jsonl");
    fs::write(&rollout, content).unwrap();
    let log = dir.join("run.log");
    fs::write(&log, "{\"type\":\"user\"}\n").unwrap();
    Target { log, rollout, thread: "thread-1".into(), account: None }
}

#[test]
fn the_lines_are_the_same_under_a_windows_or_linux_codex_home_and_name_no_path() {
    let root = std::env::temp_dir().join(format!("puppeteer-reading-{}", uuid::Uuid::new_v4()));
    let content = rollout(&[turn(SOL), measured(103_629, 475_000)]);
    // Off Windows, one folder whose name holds the backslashes: nothing may split on a separator.
    let windows_home = if cfg!(windows) {
        root.join("C").join("Users").join("u").join(".codex").join("sessions").join("2026").join("12").join("14")
    } else {
        root.join(r"C:\Users\u\.codex\sessions\2026\12\14")
    };
    let windows = target_in(&windows_home, &content);
    let linux = target_in(&root.join("home").join("u").join(".codex").join("sessions").join("2026").join("12").join("14"), &content);
    let mut added = Vec::new();
    for t in [&windows, &linux] {
        assert!(append_blocking(t).unwrap());
        added.push(fs::read_to_string(&t.log).unwrap()["{\"type\":\"user\"}\n".len()..].to_string());
    }
    let _ = fs::remove_dir_all(&root);
    assert_eq!(added[0], added[1]);
    for piece in ["Users", "home", ".codex", "sessions", "rollout-", "puppeteer-reading"] {
        assert!(!added[0].contains(piece), "{piece} in {}", added[0]);
    }
}

#[test]
fn the_pair_is_a_scope_then_a_sample_bound_to_the_thread_and_account() {
    let r = reading(Some(103_629), Some(475_000), Some(SOL));
    let expect = |account: Value| {
        let base = json!({"type": "context_usage", "engine": "codex", "accountId": account, "threadId": "th1",
            "model": SOL, "streamId": "rollout:42", "turnId": null});
        let with = |seq: u64, phase: &str, tokens: Value, window: Value| {
            let mut v = base.clone();
            v["seq"] = seq.into();
            v["phase"] = phase.into();
            v["totalTokens"] = tokens;
            v["maxTokens"] = window;
            v
        };
        vec![with(1, "scope", Value::Null, Value::Null), with(2, "sample", json!(103_629), json!(475_000))]
    };
    let parsed = |account: Option<&str>| {
        let text = reading_lines(&r, "th1", account, "rollout:42").unwrap();
        assert!(text.ends_with('\n') && text.lines().count() == 2, "{text}");
        text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(parsed(None), expect(Value::Null));
    assert_eq!(parsed(Some("acc")), expect(json!("acc")));
    assert_eq!(parsed(Some("")), expect(Value::Null));
    assert_eq!(parsed(Some("  ")), expect(Value::Null));
    assert_eq!(reading_lines(&r, " ", None, "rollout:42"), None);
    // No model is written as null, not left out.
    let none = reading_lines(&reading(Some(1), None, None), "th1", None, "s").unwrap();
    assert!(none.contains(r#""model":null"#) && none.contains(r#""maxTokens":null"#), "{none}");
}

// ── The run log ───────────────────────────────────────────────────────────

struct Fixture {
    root: PathBuf,
    cwd: String,
    db: Db,
}

impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-reading-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        fs::create_dir_all(crate::data_root::get().runs_dir(&cwd)).unwrap();
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('acc', 'a', ?, 'c')")
            .bind(root.join("acc-home").to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        Self { root, cwd, db }
    }

    fn rollout(&self, name: &str, lines: &[Value]) -> PathBuf {
        let mut all = vec![json!({"type": "session_meta", "payload": {"cwd": &self.cwd, "id": name}})];
        all.extend_from_slice(lines);
        let path = self.root.join(format!("rollout-{name}.jsonl"));
        fs::write(&path, rollout(&all)).unwrap();
        path
    }

    /// A finished Codex run of thread `id`, synced at the rollout's current size.
    async fn run(&self, id: &str, rollout: &Path, mirrored: i64, account: Option<&str>) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at, mirrored, codex_account_id)
             VALUES (?, 'p1', 'session', 'done', 'codex', ?, ?, ?, 'c', ?, ?)",
        )
        .bind(id)
        .bind(id)
        .bind(rollout.to_str().unwrap())
        .bind(fs::metadata(rollout).unwrap().len() as i64)
        .bind(mirrored)
        .bind(account)
        .execute(&self.db)
        .await
        .unwrap();
    }

    fn log(&self, id: &str) -> PathBuf {
        crate::data_root::get().run_log(&self.cwd, id)
    }

    fn pair(&self, rollout: &Path, thread: &str, account: Option<&str>) -> String {
        let r = last_reading(BufReader::new(fs::File::open(rollout).unwrap())).unwrap().unwrap();
        let stream = format!("rollout:{}", fs::metadata(rollout).unwrap().len());
        reading_lines(&r, thread, account, &stream).unwrap()
    }

    fn clean(&self, ids: &[&str]) {
        for id in ids {
            let _ = fs::remove_file(self.log(id));
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

const OLD_LOG: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n{\"type\":\"assistant\"}";

#[tokio::test]
async fn ensure_appends_two_lines_after_the_untouched_log_once() {
    let fx = Fixture::new().await;
    let rollout = fx.rollout("t-append", &[turn(SOL), measured(103_629, 475_000)]);
    fx.run("t-append", &rollout, 1, None).await;
    // The log does not end with a newline: one is added before the pair.
    fs::write(fx.log("t-append"), OLD_LOG).unwrap();
    assert!(ensure(&fx.db, "t-append").await);
    let after = fs::read_to_string(fx.log("t-append")).unwrap();
    assert_eq!(after, format!("{OLD_LOG}\n{}", fx.pair(&rollout, "t-append", None)));
    assert_eq!(after.lines().count(), 4);
    // Twice changes nothing.
    assert!(!ensure(&fx.db, "t-append").await);
    assert_eq!(fs::read_to_string(fx.log("t-append")).unwrap(), after);
    fx.clean(&["t-append"]);
}

#[tokio::test]
async fn ensure_leaves_a_measured_running_unmeasured_or_logless_run_alone() {
    let fx = Fixture::new().await;
    let rollout = fx.rollout("t-live", &[turn(SOL), measured(103_629, 475_000)]);
    let quiet = fx.rollout("t-quiet", &[turn(SOL), count_line(Value::Null)]);
    for (id, path) in [("t-live", &rollout), ("t-run", &rollout), ("t-quiet", &quiet), ("t-nolog", &rollout)] {
        fx.run(id, path, 1, None).await;
    }
    let live = format!(
        "{OLD_LOG}\n{}\n",
        json!({"type": "context_usage", "engine": "codex", "accountId": null, "threadId": "t-live", "model": SOL,
            "streamId": "uuid-1", "seq": 2, "turnId": "t1", "phase": "sample", "totalTokens": 5, "maxTokens": 9})
    );
    fs::write(fx.log("t-live"), &live).unwrap();
    fs::write(fx.log("t-run"), OLD_LOG).unwrap();
    fs::write(fx.log("t-quiet"), OLD_LOG).unwrap();
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 't-run'").execute(&fx.db).await.unwrap();
    for id in ["t-live", "t-run", "t-quiet", "t-nolog"] {
        assert!(!ensure(&fx.db, id).await, "{id}");
    }
    assert_eq!(fs::read_to_string(fx.log("t-live")).unwrap(), live);
    assert_eq!(fs::read_to_string(fx.log("t-run")).unwrap(), OLD_LOG);
    assert_eq!(fs::read_to_string(fx.log("t-quiet")).unwrap(), OLD_LOG);
    assert!(!fx.log("t-nolog").exists());
    fx.clean(&["t-live", "t-run", "t-quiet", "t-nolog"]);
}

#[tokio::test]
async fn backfill_gives_runs_not_grown_since_their_sync_the_reading_once() {
    let fx = Fixture::new().await;
    let same = fx.rollout("t-same", &[turn(SOL), measured(103_629, 475_000)]);
    let grown = fx.rollout("t-grown", &[turn(SOL), measured(1_000, 475_000)]);
    fx.run("t-same", &same, 1, None).await;
    fx.run("t-grown", &grown, 1, None).await;
    fs::write(&grown, rollout(&[turn(SOL), measured(1_000, 475_000), measured(2_000, 475_000)])).unwrap();
    for id in ["t-same", "t-grown"] {
        fs::write(fx.log(id), OLD_LOG).unwrap();
    }
    let registry = crate::runs::new_registry();
    assert_eq!(backfill(&fx.db, &registry).await, [("p1".to_string(), "t-same".to_string())]);
    let after = fs::read_to_string(fx.log("t-same")).unwrap();
    assert_eq!(after, format!("{OLD_LOG}\n{}", fx.pair(&same, "t-same", None)));
    assert_eq!(fs::read_to_string(fx.log("t-grown")).unwrap(), OLD_LOG);
    assert!(backfill(&fx.db, &registry).await.is_empty());
    assert_eq!(fs::read_to_string(fx.log("t-same")).unwrap(), after);
    fx.clean(&["t-same", "t-grown"]);
}

#[tokio::test]
async fn a_sync_writes_the_parsed_log_then_the_reading_of_the_rollouts_last_turn() {
    let fx = Fixture::new().await;
    let user = json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Build me a thing"}});
    let reply = json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "Sure"}});
    let file = fx.rollout("t-cli", &[turn(SOL), user.clone(), reply.clone(), measured(103_629, 475_000)]);
    let sync = |thread: &'static str, file: PathBuf| {
        let fx = &fx;
        async move { upsert_codex_session_file(&fx.db, "p1", "p", &fx.cwd, Some(&fx.cwd), thread, &file, true).await }
    };
    let Ok(SyncOutcome::Imported(id)) = sync("t-cli", file.clone()).await else { panic!("not imported") };
    let parsed = parse_codex_rollout(&file, &fx.cwd).unwrap();
    assert_eq!(fs::read_to_string(fx.log(&id)).unwrap(), parsed.log.clone() + &fx.pair(&file, "t-cli", None));

    // A run of an account, continued in the CLI: its rebuilt log ends with the new reading.
    let acc = fx.rollout("t-acc", &[turn(SOL), user.clone(), reply.clone(), measured(50_000, 475_000)]);
    fx.run("t-acc", &acc, 0, Some("acc")).await;
    fs::write(fx.log("t-acc"), OLD_LOG).unwrap();
    let mut grown = fs::read_to_string(&acc).unwrap();
    grown.push_str(&rollout(&[user, reply, measured(60_000, 475_000)]));
    fs::write(&acc, &grown).unwrap();
    assert!(matches!(sync("t-acc", acc.clone()).await, Ok(SyncOutcome::Updated(_))));
    let log = fs::read_to_string(fx.log("t-acc")).unwrap();
    let pair = fx.pair(&acc, "t-acc", Some("acc"));
    assert!(log.ends_with(&pair) && pair.contains("60000") && pair.contains(r#""accountId":"acc""#), "{log}");
    assert_eq!(log, parse_codex_rollout(&acc, &fx.cwd).unwrap().log + &pair);
    fx.clean(&[id.as_str(), "t-acc"]);
}

#[tokio::test]
async fn a_resync_of_a_codex_run_puts_the_reading_back() {
    let fx = Fixture::new().await;
    let user = json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Build me a thing"}});
    let file = fx.rollout("t-resync", &[turn(SOL), user, measured(103_629, 475_000)]);
    fx.run("t-resync", &file, 1, None).await;
    // Mirrored up to less than the rollout holds: a re-sync of a rollout that did not grow keeps the log.
    sqlx::query("UPDATE runs SET transcript_synced_size = 1 WHERE id = 't-resync'").execute(&fx.db).await.unwrap();
    fs::write(fx.log("t-resync"), OLD_LOG).unwrap();
    let stores = crate::commands::run_resync::Stores { claude_dirs: Vec::new(), codex_roots: Vec::new() };
    let registry = crate::runs::new_registry();
    crate::commands::run_resync::resync(&fx.db, &registry, "t-resync", &stores).await.unwrap();
    let expect = parse_codex_rollout(&file, &fx.cwd).unwrap().log + &fx.pair(&file, "t-resync", None);
    assert_eq!(fs::read_to_string(fx.log("t-resync")).unwrap(), expect);
    fx.clean(&["t-resync"]);
}

/// The `context_usage` lines of a log.
fn usage_lines(log: &str) -> Vec<Value> {
    let lines = log.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    lines.filter(|v| v["type"] == "context_usage").collect()
}

#[tokio::test]
async fn a_lone_scope_or_a_chat_line_naming_context_usage_is_not_a_measurement() {
    let fx = Fixture::new().await;
    let file = fx.rollout("t-torn", &[turn(SOL), measured(103_629, 475_000)]);
    let chat = fx.rollout("t-chat", &[turn(SOL), measured(103_629, 475_000)]);
    fx.run("t-torn", &file, 1, None).await;
    fx.run("t-chat", &chat, 1, None).await;
    // A pair cut after its scope line (app killed, disk full).
    let pair = fx.pair(&file, "t-torn", None);
    let torn = format!("{OLD_LOG}\n{}", pair.lines().next().unwrap());
    fs::write(fx.log("t-torn"), &torn).unwrap();
    let text = r#"{"type":"context_usage","engine":"codex","phase":"sample"}"#;
    let said = json!({"type": "user", "message": {"role": "user", "content": format!("why is {text} in my log?")}});
    let chat_log = format!("{said}\n");
    fs::write(fx.log("t-chat"), &chat_log).unwrap();
    assert!(ensure(&fx.db, "t-torn").await);
    assert_eq!(fs::read_to_string(fx.log("t-torn")).unwrap(), format!("{torn}\n{pair}"));
    assert!(ensure(&fx.db, "t-chat").await);
    assert_eq!(fs::read_to_string(fx.log("t-chat")).unwrap(), chat_log + &fx.pair(&chat, "t-chat", None));
    fx.clean(&["t-torn", "t-chat"]);
}

#[tokio::test]
async fn backfill_and_ensure_skip_what_is_not_a_finished_synced_codex_run() {
    let fx = Fixture::new().await;
    let proj2 = fx.root.join("proj2").to_str().unwrap().to_string();
    fs::create_dir_all(crate::data_root::get().runs_dir(&proj2)).unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES ('p2', 'q', ?, 'c', 'd')")
        .bind(&proj2)
        .execute(&fx.db)
        .await
        .unwrap();
    let cases = [
        ("t-own", "UPDATE runs SET mirrored = 0 WHERE id = ?"),
        ("t-deleted", "UPDATE runs SET deleted_at = 'd' WHERE id = ?"),
        ("t-gone-project", "UPDATE runs SET project_id = 'p2' WHERE id = ?"),
        ("t-running", "UPDATE runs SET status = 'running' WHERE id = ?"),
        ("t-claude", "UPDATE runs SET engine = 'claude' WHERE id = ?"),
    ];
    let mut logs = Vec::new();
    for (id, change) in cases {
        let file = fx.rollout(id, &[turn(SOL), measured(103_629, 475_000)]);
        fx.run(id, &file, 1, None).await;
        sqlx::query(change).bind(id).execute(&fx.db).await.unwrap();
        let log = if id == "t-gone-project" { crate::data_root::get().run_log(&proj2, id) } else { fx.log(id) };
        fs::write(&log, OLD_LOG).unwrap();
        logs.push(log);
    }
    assert!(backfill(&fx.db, &crate::runs::new_registry()).await.is_empty());
    assert!(!ensure(&fx.db, "t-claude").await);
    for log in &logs {
        assert_eq!(fs::read_to_string(log).unwrap(), OLD_LOG, "{}", log.display());
    }
    let _ = fs::remove_file(&logs[2]);
    fx.clean(&cases.map(|(id, _)| id));
}

#[tokio::test]
async fn a_growth_sync_or_a_resync_replaces_the_old_pair_with_one_new_pair() {
    let fx = Fixture::new().await;
    let user = json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Build me a thing"}});
    let reply = json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "Sure"}});
    let stores = crate::commands::run_resync::Stores { claude_dirs: Vec::new(), codex_roots: Vec::new() };
    let registry = crate::runs::new_registry();
    for (id, by_resync) in [("t-grow", false), ("t-resync-old", true)] {
        let file = fx.rollout(id, &[turn(SOL), user.clone(), reply.clone(), measured(50_000, 475_000)]);
        fx.run(id, &file, 1, None).await;
        // The state the backfill leaves: the parsed log, then the pair of the old rollout.
        fs::write(fx.log(id), parse_codex_rollout(&file, &fx.cwd).unwrap().log).unwrap();
        assert!(ensure(&fx.db, id).await);
        let old = fx.pair(&file, id, None);
        let mut grown = fs::read_to_string(&file).unwrap();
        grown.push_str(&rollout(&[user.clone(), reply.clone(), measured(60_000, 475_000)]));
        fs::write(&file, &grown).unwrap();
        if by_resync {
            crate::commands::run_resync::resync(&fx.db, &registry, id, &stores).await.unwrap();
        } else {
            let synced = upsert_codex_session_file(&fx.db, "p1", "p", &fx.cwd, Some(&fx.cwd), id, &file, true).await;
            assert!(matches!(synced, Ok(SyncOutcome::Updated(_))), "{id}");
        }
        let log = fs::read_to_string(fx.log(id)).unwrap();
        let new = fx.pair(&file, id, None);
        assert_ne!(new, old);
        assert_eq!(log, parse_codex_rollout(&file, &fx.cwd).unwrap().log + &new, "{id}");
        assert_eq!(usage_lines(&log).len(), 2, "{id}");
    }
    fx.clean(&["t-grow", "t-resync-old"]);
}

/// The backfill leaves a run alone while it is in the registry (a live process writes its own
/// measurements), and gives it the pair once it is out. `sleep` stands in for the sidecar.
#[cfg(unix)]
#[tokio::test]
async fn backfill_skips_a_run_in_the_registry_until_it_leaves() {
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::{LogBuf, RunHandles, TurnGate};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let fx = Fixture::new().await;
    let file = fx.rollout("t-live-reg", &[turn(SOL), measured(103_629, 475_000)]);
    fx.run("t-live-reg", &file, 1, None).await;
    fs::write(fx.log("t-live-reg"), OLD_LOG).unwrap();
    let mut child = tokio::process::Command::new("sleep")
        .arg("30")
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let registry = crate::runs::new_registry();
    registry.lock().await.insert(
        "t-live-reg".to_string(),
        RunHandles {
            proc: None,
            pgid: None,
            child,
            stdin: input,
            session_id: Arc::new(Mutex::new(None)),
            log_buf: Arc::new(Mutex::new(LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: None,
            codex_account_id: None,
            turn_gate: TurnGate::default(),
            generation: 0,
        },
    );
    assert!(backfill(&fx.db, &registry).await.is_empty());
    assert_eq!(fs::read(fx.log("t-live-reg")).unwrap(), OLD_LOG.as_bytes());

    let mut handles = registry.lock().await.remove("t-live-reg").unwrap();
    handles.child.kill().await.unwrap();
    assert_eq!(backfill(&fx.db, &registry).await, [("p1".to_string(), "t-live-reg".to_string())]);
    let after = fs::read_to_string(fx.log("t-live-reg")).unwrap();
    assert_eq!(after, format!("{OLD_LOG}\n{}", fx.pair(&file, "t-live-reg", None)));
    assert!(backfill(&fx.db, &registry).await.is_empty());
    assert_eq!(fs::read_to_string(fx.log("t-live-reg")).unwrap(), after);
    fx.clean(&["t-live-reg"]);
}
