use super::*;
use std::io::Write;

fn temp_file(name: &str, content: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("puppeteer_codex_test_{}_{}.jsonl", name, std::process::id()));
    let mut f = fs::File::create(&p).unwrap();
    f.write_all(content.as_bytes()).unwrap();
    p
}

const ROLLOUT: &str = concat!(
    r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-1","model":"gpt-x"}}"#,
    "\n",
    r#"{"type":"event_msg","payload":{"type":"user_message","message":"Build me a thing"}}"#,
    "\n",
    r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Sure"}}"#,
    "\n",
    r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"c1","arguments":"{\"command\":\"ls\"}"}}"#,
    "\n",
    r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"file.txt"}}"#,
    "\n",
    r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":20,"output_tokens":30,"reasoning_output_tokens":5}}}}"#,
    "\n",
);

#[test]
fn parse_codex_rollout_translates_turns_tools_usage() {
    let f = temp_file("basic", ROLLOUT);
    let p = parse_codex_rollout(&f, "/proj").expect("should parse");
    assert_eq!(p.turn_count, 1); // one agent_message
    assert_eq!(p.model.as_deref(), Some("gpt-x"));
    assert_eq!(p.usage.input, 80); // 100 input - 20 cached
    assert_eq!(p.usage.cache_read, 20);
    assert_eq!(p.usage.output, 35); // 30 output + 5 reasoning
    assert!(p.title.contains("Build"));
    // user + agent text + tool_use + tool_result = 4 log lines.
    assert_eq!(p.log.lines().count(), 4);
    let _ = fs::remove_file(&f);
}

#[test]
fn parse_codex_rollout_hides_session_framing_seed() {
    let rollout = concat!(
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-2"}}"#,
        "\n",
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"<session-framing>\nYou are a normal coding assistant session...\n</session-framing>\n\nFix the login bug"}}"#,
        "\n",
        r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Done"}}"#,
        "\n",
    );
    let f = temp_file("framing", rollout);
    let p = parse_codex_rollout(&f, "/proj").expect("should parse");
    assert!(!p.log.contains("session-framing"), "seed leaked: {}", p.log);
    assert!(p.log.contains("Fix the login bug"));
    assert_eq!(p.title, "Fix the login bug");
    let _ = fs::remove_file(&f);
}

#[test]
fn parse_codex_rollout_rejects_wrong_cwd() {
    let f = temp_file("cwd", ROLLOUT);
    assert!(parse_codex_rollout(&f, "/somewhere-else").is_none());
    let _ = fs::remove_file(&f);
}

#[test]
fn codex_rate_limits_routes_windows_by_duration() {
    // app-server camelCase shape: primary is the weekly window (10080 min),
    // secondary is the 5h window (300 min) — routed by duration, not name.
    let rl = serde_json::json!({
        "primary": { "usedPercent": 38.0, "windowDurationMins": 10080, "resetsAt": 1785213453i64 },
        "secondary": { "usedPercent": 12.0, "windowDurationMins": 300, "resetsAt": 1782373251i64 },
        "planType": "team",
    });
    let snap = codex_rate_limits_to_snapshot(&rl).expect("snapshot");
    assert_eq!(snap["subscription_type"], "team");
    assert_eq!(snap["rate_limits_available"], true);
    assert_eq!(snap["windows"]["five_hour"]["utilization"], 12.0);
    assert_eq!(snap["windows"]["seven_day"]["utilization"], 38.0);
    assert_eq!(snap["windows"]["seven_day_opus"]["utilization"], Value::Null);
    // resets_at converted from unix seconds to RFC3339.
    assert!(snap["windows"]["seven_day"]["resets_at"].as_str().unwrap().starts_with("20"));
}

#[test]
fn codex_rate_limits_snake_case_and_null_secondary() {
    // Rollout snake_case shape with only a weekly window populated.
    let rl = serde_json::json!({
        "primary": { "used_percent": 77.0, "window_minutes": 10080, "resets_at": 1776707194i64 },
        "secondary": null,
        "plan_type": "free",
    });
    let snap = codex_rate_limits_to_snapshot(&rl).expect("snapshot");
    assert_eq!(snap["subscription_type"], "free");
    assert_eq!(snap["windows"]["seven_day"]["utilization"], 77.0);
    assert_eq!(snap["windows"]["five_hour"]["utilization"], Value::Null);
}

#[test]
fn codex_rate_limits_empty_returns_none() {
    let rl = serde_json::json!({ "primary": null, "secondary": null, "planType": "pro" });
    assert!(codex_rate_limits_to_snapshot(&rl).is_none());
}

#[test]
fn rollout_meta_reads_first_line_only() {
    let f = temp_file("meta", ROLLOUT);
    let (cwd, id) = rollout_meta(&f).expect("meta");
    assert_eq!(cwd, "/proj");
    assert_eq!(id, "thread-1");
    let _ = fs::remove_file(&f);
}

#[test]
fn rollout_meta_skips_subagent_and_fork_threads() {
    // A subagent spawn (multi-agent v2) shares the parent's cwd but must not
    // be imported as its own session.
    let subagent = concat!(
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-2","thread_source":"subagent","parent_thread_id":"thread-1","forked_from_id":"thread-1"}}"#,
        "\n",
    );
    let f = temp_file("subagent", subagent);
    assert!(rollout_meta(&f).is_none());
    let _ = fs::remove_file(&f);

    // A plain fork (parent_thread_id present, no explicit subagent source).
    let fork = concat!(
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-3","parent_thread_id":"thread-1"}}"#,
        "\n",
    );
    let f = temp_file("fork", fork);
    assert!(rollout_meta(&f).is_none());
    let _ = fs::remove_file(&f);
}

#[test]
fn codex_thread_files_collects_subagents_transitively() {
    let root = std::env::temp_dir().join(format!("puppeteer_codex_thread_{}", std::process::id()));
    let day = root.join("2026").join("10").join("17");
    fs::create_dir_all(&day).unwrap();
    let write = |name: &str, meta: &str| {
        let p = day.join(name);
        fs::write(&p, format!("{meta}\n")).unwrap();
        p
    };
    let main = write(
        "rollout-1-thread-1.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-1"}}"#,
    );
    let sub = write(
        "rollout-2-thread-2.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-2","thread_source":"subagent","parent_thread_id":"thread-1"}}"#,
    );
    // A subagent of the subagent, and a fork of the main thread.
    let nested = write(
        "rollout-3-thread-3.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-3","parent_thread_id":"thread-2"}}"#,
    );
    let fork = write(
        "rollout-4-thread-4.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-4","forked_from_id":"thread-1"}}"#,
    );
    let other = write(
        "rollout-5-thread-9.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-9"}}"#,
    );

    let mut got = codex_thread_files(&root, "thread-1", &Default::default());
    got.sort();
    let mut want = vec![main.clone(), sub.clone(), nested.clone(), fork];
    want.sort();
    assert_eq!(got, want);
    assert!(!got.contains(&other));
    // A fork that is a session of its own (UX-28) stays, with its children.
    let fork_sub = write(
        "rollout-6-thread-6.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-6","parent_thread_id":"thread-4"}}"#,
    );
    let mut got = codex_thread_files(&root, "thread-1", &["thread-4".to_string()].into_iter().collect());
    got.sort();
    let mut want = vec![main, sub, nested];
    want.sort();
    assert_eq!(got, want);
    assert!(!got.contains(&fork_sub));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn reconcile_returns_zero_while_mirror_codex_is_off() {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    // On, it looks the project up (and there is none).
    assert!(reconcile_codex(&db, "nope").await.is_err());
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, 'false')")
        .bind(format!("feature.{CODEX_MIRROR}"))
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(reconcile_codex(&db, "nope").await, Ok(0));
}

fn store(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer_codex_store_{tag}_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_rollout(root: &Path, thread: &str, body: &str, age_secs: u64) -> PathBuf {
    let file = root.join("2026/11/10").join(format!("rollout-2026-11-10T10-00-00-{thread}.jsonl"));
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, body).unwrap();
    let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs);
    fs::File::options().write(true).open(&file).unwrap().set_modified(at).unwrap();
    file
}

#[test]
fn the_full_copy_of_a_thread_wins() {
    let (a, b) = (store("a"), store("b"));
    write_rollout(&a, "t1", "old\n", 0);
    let newer = write_rollout(&b, "t1", "old\nnew\n", 60);
    assert_eq!(codex_session_file_in(&[a.clone(), b.clone()], "t1"), Some(newer.clone()));
    assert_eq!(codex_session_file_in(&[b.clone(), a.clone()], "t1"), Some(newer));
    assert_eq!(codex_session_file_in(&[a.clone(), b.clone()], "t2"), None);
    let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
}

#[test]
fn a_rollout_is_copied_into_the_new_home_and_a_stale_copy_refreshed() {
    let (old, new) = (store("old"), store("new"));
    let src = write_rollout(&old, "t1", "a\n", 60);
    let roots = [old.clone(), new.clone()];

    // A thread with no rollout anywhere: nothing to resume.
    assert_eq!(mirror_rollout("t2", None, &roots, &new).unwrap(), None);

    // Copied at the same dated path, which is where Codex looks.
    let dest = mirror_rollout("t1", None, &roots, &new).unwrap().unwrap();
    assert_eq!(dest, new.join("2026/11/10").join(src.file_name().unwrap()));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "a\n");

    // The copy is the live one now: resuming there again copies nothing.
    fs::write(&dest, "a\nb\n").unwrap();
    assert_eq!(mirror_rollout("t1", Some(&dest), &roots, &new).unwrap(), Some(dest.clone()));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "a\nb\n");

    // Back on the old login, which went on meanwhile: its stale copy is refreshed.
    let back = mirror_rollout("t1", Some(&dest), &roots, &old).unwrap().unwrap();
    assert_eq!(back, src);
    assert_eq!(fs::read_to_string(&src).unwrap(), "a\nb\n");

    // A live rollout outside every store is filed by its date.
    let loose = store("loose").join("rollout-2026-11-09T08-00-00-t3.jsonl");
    fs::write(&loose, "x").unwrap();
    let dest = mirror_rollout("t3", Some(&loose), &roots, &new).unwrap().unwrap();
    assert_eq!(dest, new.join("2026/11/09/rollout-2026-11-09T08-00-00-t3.jsonl"));
    let _ = (fs::remove_dir_all(old), fs::remove_dir_all(new), fs::remove_dir_all(loose.parent().unwrap()));
}

/// One rollout line reporting `pct`% of the 5h window.
fn usage_line(pct: u32) -> String {
    format!(
        r#"{{"type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"primary":{{"used_percent":{pct},"window_minutes":300}}}}}}}}"#
    ) + "\n"
}

#[test]
fn a_copied_rollout_does_not_hand_its_figures_to_the_new_login() {
    let (a, b) = (store("ua"), store("ub"));
    let roots = [a.clone(), b.clone()];
    let src = write_rollout(&a, "t1", &usage_line(97), 60);
    // A on its own: its figures.
    assert!(own_codex_rate_limits(&src, &roots).is_some());

    // Switched to B: the copy still ends with A's 97%, in both stores.
    let dest = mirror_rollout("t1", None, &roots, &b).unwrap().unwrap();
    assert_eq!(own_codex_rate_limits(&dest, &roots), None);
    assert_eq!(own_codex_rate_limits(&src, &roots), None);
    assert_eq!(latest_codex_rate_limits_any(&b, &roots), None);
    // An older thread of B's own still seeds B.
    let own = write_rollout(&b, "t0", &usage_line(12), 600);
    assert_eq!(latest_codex_rate_limits_any(&b, &roots), latest_codex_rate_limits(&own));

    // B's first turn there appends B's figures: B's own now, A's again A's.
    fs::write(&dest, usage_line(97) + &usage_line(5)).unwrap();
    let b_own = own_codex_rate_limits(&dest, &roots).unwrap();
    assert_eq!(b_own["primary"]["used_percent"], 5);
    assert_eq!(own_codex_rate_limits(&src, &roots).unwrap()["primary"]["used_percent"], 97);
    let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
}

#[test]
fn a_rollout_is_keyed_by_the_login_of_its_store() {
    let accounts = [("x1".to_string(), "/data/codex-accounts/x1".to_string())];
    let key = |p: &str| rollout_usage_key(&accounts, Path::new(p));
    assert_eq!(key("/data/codex-accounts/x1/sessions/2026/11/10/rollout-a.jsonl"), "plan_usage_codex:x1");
    assert_eq!(key("/home/u/.codex/sessions/2026/11/10/rollout-a.jsonl"), "plan_usage_codex");
    // Not its store: a file elsewhere in the home.
    assert_eq!(key("/data/codex-accounts/x1/archived/rollout-a.jsonl"), "plan_usage_codex");
}

#[tokio::test]
async fn a_snapshot_is_stored_under_its_login() {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let rl = serde_json::json!({ "primary": { "used_percent": 40, "window_minutes": 300 } });
    let shared = crate::commands::stats::codex_plan_usage_key(None);
    let x1 = crate::commands::stats::codex_plan_usage_key(Some("x1"));
    assert!(persist_codex_plan_usage(&db, &x1, &rl).await);
    let stored = |key: String| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
                .bind(key)
                .fetch_optional(&db)
                .await
                .unwrap()
        }
    };
    assert!(stored(x1).await.is_some_and(|v| v.contains("\"utilization\":40")));
    assert_eq!(stored(shared).await, None);
}

#[test]
fn dated_path_follows_the_rollout_name() {
    assert_eq!(
        dated_path(Path::new("/x/rollout-2026-01-02T03-04-05-id.jsonl")),
        PathBuf::from("2026/01/02/rollout-2026-01-02T03-04-05-id.jsonl")
    );
    assert_eq!(dated_path(Path::new("/x/rollout-latest-id.jsonl")), PathBuf::from("rollout-latest-id.jsonl"));
}
