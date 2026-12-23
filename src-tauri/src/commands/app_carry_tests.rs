//! Quote sets and answer durations survive a run log rebuilt from its transcript (RT-53).

use super::*;
use crate::commands::codex_sessions::parse_codex_rollout;
use crate::commands::run_resync::{resync, Stores};
use crate::commands::sessions::{parse_transcript, upsert_session_run_core, SyncOutcome};
use crate::conductor::worker_results::RECORD_TYPE;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

// ---- the app's own log (drain-written) ----

/// A prompt the app handed the engine (`runs::quoted_prompt_log_line`).
fn app_prompt(text: &str, at: i64, turn: i64, quote_set: Option<&str>) -> String {
    let mut v = json!({"type": "user", "message": {"role": "user", "content": text}, "at": at, "turn": turn});
    if let Some(set) = quote_set {
        v["quote_set"] = json!(set);
    }
    v.to_string()
}

fn reply(text: &str) -> String {
    json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}).to_string()
}

fn result(duration_ms: i64) -> String {
    json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": duration_ms}).to_string()
}

/// The drain's end mark: a time, no duration.
fn drain_mark(at: i64) -> String {
    turn_end(at, None).to_string()
}

// ---- the mirror of a transcript ----

/// A mirrored prompt (`transcript_lines::MirrorLog::push`): no `turn`, no `quote_set`.
fn mirror_prompt(text: &str, at: i64) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}, "at": at}).to_string()
}

/// A mirrored engine end mark (Claude `turn_duration`, Codex `task_complete`).
fn mirror_mark(at: i64, duration_ms: i64) -> String {
    turn_end(at, Some(duration_ms)).to_string()
}

fn lines(ls: &[String]) -> String {
    ls.iter().map(|l| format!("{l}\n")).collect()
}

fn parsed(log: &str) -> Vec<Value> {
    log.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn marks(log: &str) -> Vec<Value> {
    parsed(log).into_iter().filter(|v| v["type"] == TURN_END).collect()
}

fn carried(old: &[String], rebuilt: &[String]) -> TurnCarry {
    carry_turns(&lines(old), &lines(rebuilt))
}

// ---- carry_turns(): the pure merge ----

#[test]
fn a_quoted_prompt_keeps_its_quote_set_and_nothing_else_changes() {
    let quoted = "> B. A shared guard in Rust\n\nApprove";
    let old = [app_prompt("hello", 1_000, 1, None), reply("hi"), app_prompt(quoted, 5_000, 2, Some("set-1")), reply("done")];
    let rebuilt = [mirror_prompt("hello", 1_000), reply("hi"), mirror_prompt(quoted, 5_000), reply("done")];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations, c.unmatched, c.bad_lines), (1, 0, 0, 0));
    let log = c.log.unwrap();
    let out = parsed(&log);
    assert_eq!(out[2]["quote_set"], "set-1");
    // The prompt is the mirror's, plus the quote set: no Rewind `turn` comes across.
    let mut prompt = out[2].clone();
    prompt.as_object_mut().unwrap().remove("quote_set");
    assert_eq!(prompt, serde_json::from_str::<Value>(&rebuilt[2]).unwrap());
    assert!(out.iter().all(|v| v.get("turn").is_none()));
    // Every other line is copied byte for byte.
    let mirror = lines(&rebuilt);
    assert_eq!(mirror.lines().count(), log.lines().count());
    for (i, (a, b)) in mirror.lines().zip(log.lines()).enumerate() {
        if i != 2 {
            assert_eq!(a, b);
        }
    }
}

#[test]
fn a_result_duration_becomes_an_end_mark_at_the_drain_mark_time() {
    let old = [app_prompt("build it", 1_000, 1, None), reply("on it"), result(42_000), drain_mark(43_500), "[stderr] noise".into()];
    let rebuilt = [mirror_prompt("build it", 1_000), reply("on it")];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations), (0, 1));
    assert_eq!(c.log.unwrap(), lines(&[rebuilt[0].clone(), rebuilt[1].clone(), mirror_mark(43_500, 42_000)]));
}

#[test]
fn an_end_mark_duration_is_carried_and_a_missing_time_comes_from_the_prompt() {
    // An earlier rebuild's carried mark, then a result with no drain mark after it.
    let old = [app_prompt("one", 1_000, 1, None), reply("a"), mirror_mark(9_000, 7_000), app_prompt("two", 20_000, 2, None), reply("b"), result(3_000)];
    let rebuilt = [mirror_prompt("one", 1_000), reply("a"), mirror_prompt("two", 20_000), reply("b")];
    let log = carried(&old, &rebuilt).log.unwrap();
    assert_eq!(
        log,
        lines(&[rebuilt[0].clone(), rebuilt[1].clone(), mirror_mark(9_000, 7_000), rebuilt[2].clone(), rebuilt[3].clone(), mirror_mark(23_000, 3_000)])
    );
}

/// A prompt as the app logged it before UX-175: no `at`, no `turn`, and no drain mark after
/// the `result`.
fn pre_ux175_prompt(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

#[test]
fn a_log_from_before_prompt_times_takes_the_time_from_the_mirror_prompt() {
    let old = [pre_ux175_prompt("old turn"), reply("a"), result(4_200)];
    let rebuilt = [mirror_prompt("old turn", 10_000), reply("a")];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations, c.unmatched), (0, 1, 0));
    assert_eq!(c.log.unwrap(), lines(&[rebuilt[0].clone(), rebuilt[1].clone(), mirror_mark(14_200, 4_200)]));
}

#[test]
fn with_no_prompt_time_on_either_side_no_mark_is_made() {
    // A Codex mirror prompt has no `at`: the mark would need a time, and none is guessed.
    let old = [pre_ux175_prompt("old turn"), reply("a"), result(4_200)];
    let rebuilt = [pre_ux175_prompt("old turn"), reply("a")];
    let c = carried(&old, &rebuilt);
    assert!(c.log.is_none());
    assert_eq!(c.durations, 0);
}

#[test]
fn the_engines_own_end_mark_wins() {
    let old = [app_prompt("go", 1_000, 1, None), reply("ok"), result(5_000), drain_mark(6_000)];
    let rebuilt = [mirror_prompt("go", 1_000), reply("ok"), mirror_mark(6_100, 5_100)];
    let c = carried(&old, &rebuilt);
    assert!(c.log.is_none(), "nothing to carry");
    assert_eq!(c.durations, 0);
}

#[test]
fn prompts_that_cannot_be_paired_for_sure_get_nothing() {
    let old = [
        app_prompt("continue", 1_000, 1, Some("q-a")),
        reply("a"),
        result(1_000),
        app_prompt("continue", 2_000, 2, Some("q-b")),
        reply("b"),
        result(2_000),
        app_prompt("fix the bug", 3_000, 3, Some("q-c")),
        reply("c"),
        result(3_000),
        app_prompt("ship it", 4_000, 4, Some("q-d")),
        reply("d"),
        result(4_000),
    ];
    // "continue" was also typed in the CLI (2 old, 3 new); "fix the bug" was edited.
    let rebuilt = [
        mirror_prompt("continue", 1_000),
        reply("a"),
        mirror_prompt("continue", 2_000),
        reply("b"),
        mirror_prompt("fix the bug, please", 3_000),
        reply("c"),
        mirror_prompt("ship it", 4_000),
        reply("d"),
        mirror_prompt("continue", 9_000),
        reply("e"),
    ];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations, c.unmatched), (1, 1, 3));
    let out = parsed(&c.log.unwrap());
    let quoted: Vec<_> = out.iter().filter_map(|v| v.get("quote_set")).collect();
    assert_eq!(quoted, [&json!("q-d")]);
    assert_eq!(out[7]["type"], "assistant");
    assert_eq!(out[8], serde_json::from_str::<Value>(&mirror_mark(8_000, 4_000)).unwrap());
    assert_eq!(marks(&lines(&rebuilt)).len() + 1, out.iter().filter(|v| v["type"] == TURN_END).count());
}

#[test]
fn turns_made_in_the_cli_get_no_duration() {
    let old = [app_prompt("in the app", 1_000, 1, None), reply("a"), result(2_000), drain_mark(3_000)];
    let rebuilt = [
        mirror_prompt("from the cli", 500),
        reply("x"),
        mirror_prompt("in the app", 1_000),
        reply("a"),
        mirror_prompt("cli again", 10_000),
        reply("y"),
        mirror_prompt("cli, no answer yet", 20_000),
    ];
    let log = carried(&old, &rebuilt).log.unwrap();
    let out = parsed(&log);
    // Only the app turn gets a mark; no other line has a duration.
    assert_eq!(marks(&log), [serde_json::from_str::<Value>(&mirror_mark(3_000, 2_000)).unwrap()]);
    assert_eq!(out[4]["type"], TURN_END);
    assert_eq!(out.iter().filter(|v| v.get("duration_ms").is_some()).count(), 1);
}

#[test]
fn a_prompt_with_no_answer_in_the_mirror_gets_no_mark() {
    let old = [app_prompt("last", 1_000, 1, Some("q")), reply("a"), result(2_000), drain_mark(3_000)];
    let rebuilt = [mirror_prompt("last", 1_000)];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations), (1, 0));
    assert!(marks(&c.log.unwrap()).is_empty());
}

#[test]
fn steers_notes_echoes_and_tool_results_are_not_prompts() {
    let steer = json!({"type": "user", "message": {"role": "user", "content": "also this"}, "steer": true, "at": 1_500}).to_string();
    let echo = json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "go"}}).to_string();
    let tool = json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content": "ok"}]}}).to_string();
    let old = [app_prompt("go", 1_000, 1, Some("q")), echo, steer, tool.clone(), reply("a"), result(4_000), drain_mark(5_000)];
    let rebuilt = [mirror_prompt("go", 1_000), tool, reply("a")];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations, c.unmatched), (1, 1, 0));
}

#[test]
fn unparsable_old_lines_are_skipped_and_counted() {
    let old = [app_prompt("go", 1_000, 1, Some("q")), "{not json".into(), "[stderr] text is fine".into(), reply("a"), result(2_000)];
    let rebuilt = [mirror_prompt("go", 1_000), reply("a")];
    let c = carried(&old, &rebuilt);
    assert_eq!((c.quotes, c.durations, c.bad_lines), (1, 1, 1));
}

#[test]
fn a_second_rebuild_writes_the_same_bytes() {
    let old = [app_prompt("q?", 1_000, 1, Some("q")), reply("a"), result(2_000), drain_mark(3_000)];
    let rebuilt = [mirror_prompt("q?", 1_000), reply("a"), mirror_prompt("cli", 9_000), reply("b")];
    let once = carried(&old, &rebuilt).log.unwrap();
    let twice = carry_turns(&once, &lines(&rebuilt)).log.unwrap();
    assert_eq!(once, twice);
}

#[test]
fn a_codex_mirror_gets_the_same_carry() {
    // Codex: string prompts without `at`, the engine's `task_complete` mark on its own turns.
    let codex_prompt = |text: &str| json!({"type": "user", "message": {"role": "user", "content": text}}).to_string();
    let old = [app_prompt("refactor", 1_000, 1, Some("q-x")), reply("done"), result(8_000), drain_mark(9_000)];
    let rebuilt = [codex_prompt("refactor"), reply("done"), codex_prompt("cli turn"), reply("ok"), mirror_mark(20_000, 1_000)];
    let log = carried(&old, &rebuilt).log.unwrap();
    let out = parsed(&log);
    assert_eq!(out[0]["quote_set"], "q-x");
    assert_eq!(out[2], serde_json::from_str::<Value>(&mirror_mark(9_000, 8_000)).unwrap());
    assert_eq!(marks(&log).len(), 2);
}

#[test]
fn image_prompts_match_on_their_text() {
    let blocks = |text: &str| {
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}, {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA"}}]}})
            .to_string()
    };
    let old = [blocks("see this"), reply("a"), result(1_000), drain_mark(2_000)];
    let rebuilt = [blocks("see this"), reply("a")];
    assert_eq!(carried(&old, &rebuilt).durations, 1);
}

// ---- keep(): reading the old log ----

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-app-carry-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn keep_returns_none_with_no_old_log_or_an_unreadable_one() {
    let dir = temp_dir();
    let rebuilt = lines(&[mirror_prompt("go", 1_000), reply("a")]);
    assert_eq!(keep(&dir.join("missing.log"), "r", &rebuilt).await, None);
    // A directory where the log should be.
    assert_eq!(keep(&dir, "r", &rebuilt).await, None);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bytes_that_are_not_utf8_only_lose_their_line() {
    let dir = temp_dir();
    let old = dir.join("torn.log");
    let mut bytes = lines(&[app_prompt("go", 1_000, 1, Some("q")), reply("a")]).into_bytes();
    bytes.extend_from_slice(b"{\"type\":\"assistant\",\"x\":\"\xe2\x82\"\n");
    bytes.extend_from_slice(lines(&[result(2_000)]).as_bytes());
    fs::write(&old, bytes).unwrap();
    let log = keep(&old, "r", &lines(&[mirror_prompt("go", 1_000), reply("a")])).await.unwrap();
    assert_eq!(parsed(&log)[0]["quote_set"], "q");
    assert_eq!(marks(&log), [serde_json::from_str::<Value>(&mirror_mark(3_000, 2_000)).unwrap()]);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn keep_carries_conductor_cards_and_quotes_together() {
    let dir = temp_dir();
    let card = format!("{{\"type\":\"{RECORD_TYPE}\",\"workers\":[{{\"id\":\"w\",\"status\":\"done\"}}]}}");
    let nudge = "[session] A worker you spawned has finished its turn. #1";
    let old = dir.join("r.log");
    fs::write(&old, lines(&[app_prompt("start", 1_000, 1, Some("q")), reply("spawning"), app_prompt(nudge, 2_000, 2, None), card.clone()]))
        .unwrap();
    let rebuilt = lines(&[mirror_prompt("start", 1_000), reply("spawning"), mirror_prompt(nudge, 2_000)]);
    let log = keep(&old, "r", &rebuilt).await.unwrap();
    let out = parsed(&log);
    assert_eq!(out[0]["quote_set"], "q");
    assert_eq!(out[3]["type"], RECORD_TYPE);
    let _ = fs::remove_dir_all(&dir);
}

// ---- through the mirror core and Re-sync ----

struct Fixture {
    root: PathBuf,
    cwd: String,
    transcript: PathBuf,
    log: PathBuf,
    db: sqlx::SqlitePool,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A transcript entry of session `s1`.
fn entry(cwd: &str, kind: &str, text: &str, at: &str) -> String {
    let content = if kind == "user" { json!(text) } else { json!([{"type": "text", "text": text}]) };
    json!({"type": kind, "cwd": cwd, "timestamp": at, "message": {"role": kind, "content": content}}).to_string() + "\n"
}

const QUOTED: &str = "> B. A shared guard in Rust (recommended)\n\nApprove";

/// An in-app Claude session `s1`: run `r1` (row only when `with_run`), its two app turns in
/// the transcript, mirrored up to there.
async fn fixture(with_run: bool) -> Fixture {
    let root = std::env::temp_dir().join(format!("puppeteer-app-carry-{}", uuid::Uuid::new_v4()));
    let cwd = root.join("proj").to_str().unwrap().to_string();
    let runs_dir = crate::data_root::get().runs_dir(&cwd);
    fs::create_dir_all(&runs_dir).unwrap();
    let transcript = root.join("s1.jsonl");
    let app_turns = entry(&cwd, "user", "plan it", "2026-12-22T10:00:00Z")
        + &entry(&cwd, "assistant", "two options", "2026-12-22T10:00:30Z")
        + &entry(&cwd, "user", QUOTED, "2026-12-22T10:05:00Z")
        + &entry(&cwd, "assistant", "going with B", "2026-12-22T10:06:00Z");
    fs::write(&transcript, &app_turns).unwrap();

    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(&cwd)
        .execute(&db)
        .await
        .unwrap();
    if with_run {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at)
             VALUES ('r1', 'p1', 'session', 'done', 'claude', 's1', ?, ?, 'c')",
        )
        .bind(transcript.to_str().unwrap())
        .bind(app_turns.len() as i64)
        .execute(&db)
        .await
        .unwrap();
    }
    let log = runs_dir.join("r1.log");
    fs::write(
        &log,
        lines(&[
            app_prompt("plan it", 1_798_020_000_000, 1, None),
            reply("two options"),
            result(30_000),
            drain_mark(1_798_020_030_500),
            app_prompt(QUOTED, 1_798_020_300_000, 2, Some("set-b")),
            reply("going with B"),
            result(60_000),
            drain_mark(1_798_020_360_200),
            "[stderr] warning".into(),
        ]),
    )
    .unwrap();
    Fixture { root, cwd, transcript, log, db }
}

impl Fixture {
    /// A turn made in the CLI after the app's.
    fn grow(&self) {
        let more = entry(&self.cwd, "user", "from the cli", "2026-12-22T11:00:00Z")
            + &entry(&self.cwd, "assistant", "cli answer", "2026-12-22T11:00:10Z");
        let mut f = fs::OpenOptions::new().append(true).open(&self.transcript).unwrap();
        std::io::Write::write_all(&mut f, more.as_bytes()).unwrap();
    }

    /// The rebuilt log: the quote set on the quoted prompt, one end mark per app turn.
    fn assert_carried(&self) {
        let out = parsed(&fs::read_to_string(&self.log).unwrap());
        let quoted = out.iter().find(|v| v["message"]["content"] == QUOTED).unwrap();
        assert_eq!(quoted["quote_set"], "set-b");
        let durations: Vec<_> = out.iter().filter(|v| v["type"] == TURN_END).map(|v| (v["at"].clone(), v["duration_ms"].clone())).collect();
        assert_eq!(durations, [(json!(1_798_020_030_500i64), json!(30_000)), (json!(1_798_020_360_200i64), json!(60_000))]);
        assert!(out.iter().any(|v| v["message"]["content"] == "from the cli"));
        assert!(out.iter().all(|v| v.get("turn").is_none()));
    }
}

#[tokio::test]
async fn the_watcher_rebuild_of_a_grown_transcript_keeps_quotes_and_durations() {
    let f = fixture(true).await;
    f.grow();
    let out = upsert_session_run_core(&f.db, "p1", "p", &f.cwd, &f.cwd, "s1", "claude", &f.transcript, parse_transcript, false, false)
        .await
        .unwrap();
    assert!(matches!(out, SyncOutcome::Updated(_)));
    f.assert_carried();
}

#[tokio::test]
async fn a_log_from_before_prompt_times_keeps_its_durations_through_the_claude_mirror() {
    let f = fixture(true).await;
    let old = [pre_ux175_prompt("plan it"), reply("two options"), result(30_000), pre_ux175_prompt(QUOTED), reply("going with B"), result(60_000)];
    fs::write(&f.log, lines(&old)).unwrap();
    f.grow();
    upsert_session_run_core(&f.db, "p1", "p", &f.cwd, &f.cwd, "s1", "claude", &f.transcript, parse_transcript, false, false)
        .await
        .unwrap();
    let out = parsed(&fs::read_to_string(&f.log).unwrap());
    let durations: Vec<_> = out.iter().filter(|v| v["type"] == TURN_END).map(|v| (v["at"].clone(), v["duration_ms"].clone())).collect();
    // The mirror's prompt times (10:00:00 and 10:05:00) plus the carried durations.
    assert_eq!(durations, [(json!(1_797_933_630_000i64), json!(30_000)), (json!(1_797_933_960_000i64), json!(60_000))]);
}

#[tokio::test]
async fn a_resync_that_brings_cli_turns_keeps_quotes_and_durations() {
    let f = fixture(true).await;
    f.grow();
    let stores = Stores { claude_dirs: vec![f.root.clone()], codex_roots: Vec::new() };
    let out = resync(&f.db, &crate::runs::new_registry(), "r1", &stores).await.unwrap();
    assert!(!out.unchanged);
    f.assert_carried();
}

#[tokio::test]
async fn a_codex_rebuild_keeps_quotes_and_durations() {
    let f = fixture(true).await;
    let rollout = f.root.join("rollout-s1.jsonl");
    let event = |kind: &str, text: &str| json!({"type": "event_msg", "payload": {"type": kind, "message": text}}).to_string() + "\n";
    let meta = json!({"type": "session_meta", "payload": {"cwd": f.cwd, "id": "s1"}}).to_string() + "\n";
    let text = meta
        + &event("user_message", "plan it")
        + &event("agent_message", "two options")
        + &event("user_message", QUOTED)
        + &event("agent_message", "going with B")
        + &event("user_message", "from the cli")
        + &event("agent_message", "cli answer");
    fs::write(&rollout, &text).unwrap();
    sqlx::query("UPDATE runs SET engine = 'codex', transcript_path = ?, transcript_synced_size = 1")
        .bind(rollout.to_str().unwrap())
        .execute(&f.db)
        .await
        .unwrap();
    let out = upsert_session_run_core(&f.db, "p1", "p", &f.cwd, &f.cwd, "s1", "codex", &rollout, parse_codex_rollout, false, false)
        .await
        .unwrap();
    assert!(matches!(out, SyncOutcome::Updated(_)));
    f.assert_carried();
}

#[tokio::test]
async fn a_first_import_writes_the_plain_mirror() {
    let f = fixture(false).await;
    fs::remove_file(&f.log).unwrap();
    let out = upsert_session_run_core(&f.db, "p1", "p", &f.cwd, &f.cwd, "s1", "claude", &f.transcript, parse_transcript, false, false)
        .await
        .unwrap();
    let SyncOutcome::Imported(id) = out else { panic!("imported") };
    let log = crate::data_root::get().runs_dir(&f.cwd).join(format!("{id}.log"));
    assert_eq!(fs::read_to_string(&log).unwrap(), parse_transcript(&f.transcript, &f.cwd).unwrap().log);
}
