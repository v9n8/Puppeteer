//! Fork and side chat of a fork: a copied turn carries the session of the
//! first fork record after it (the owner), at any depth of the chain; a turn
//! with none after it is the run's own. Synced logs and normal sessions are
//! read as before.

use super::log_path;
use crate::db::Db;
use crate::runs::fork::{analyze, fork, pending, resume_env, ForkStart, MARKER};
use crate::runs::RunRegistry;
use serde_json::{json, Value};
use std::path::PathBuf;
use uuid::Uuid;

fn prompt(n: i64) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": format!("turn {n}") }, "turn": n })
}

fn init(session: &str) -> Value {
    json!({ "type": "system", "subtype": "init", "session_id": session })
}

/// The transcript entry Claude answered turn `n` with in `session`.
fn entry(session: &str, n: i64) -> String {
    format!("{session}:{n}")
}

fn assistant(session: &str, n: i64) -> Value {
    json!({ "type": "assistant", "uuid": entry(session, n), "session_id": session, "parent_tool_use_id": null,
            "message": { "content": [{ "type": "text", "text": "ok" }] } })
}

fn result(session: &str) -> Value {
    json!({ "type": "result", "session_id": session })
}

/// Finished Claude turns `from..=to` in `session`.
fn turns(from: i64, to: i64, session: &str) -> Vec<Value> {
    (from..=to).flat_map(|n| [prompt(n), init(session), assistant(session, n), result(session)]).collect()
}

/// Finished Codex turns `from..=to` in thread `session`.
fn codex_turns(from: i64, to: i64, session: &str) -> Vec<Value> {
    (from..=to).flat_map(|n| [prompt(n), init(session), result(session)]).collect()
}

fn record(start: ForkStart) -> Value {
    let mut v = serde_json::to_value(start).unwrap();
    v["type"] = json!(MARKER);
    v
}

fn claude(session: &str, n: i64, transcript: &str) -> ForkStart {
    ForkStart {
        session_id: Some(session.into()),
        resume_at: Some(entry(session, n)),
        transcript_path: Some(transcript.into()),
        ..Default::default()
    }
}

fn log(parts: &[Vec<Value>]) -> String {
    let mut out = String::from("[stderr] warming up\n");
    for r in parts.concat() {
        out.push_str(&r.to_string());
        out.push('\n');
    }
    out
}

/// Byte offset of turn `n`'s prompt.
fn at(text: &str, n: i64) -> u64 {
    text.find(&prompt(n).to_string()).unwrap() as u64
}

/// G's turns 1–2 copied into P by a fork, then P's own turns 3–4.
fn chain_a() -> String {
    log(&[turns(1, 2, "G"), vec![record(claude("G", 2, "/t/G.jsonl"))], turns(3, 4, "P")])
}

struct Fixture {
    db: Db,
    registry: RunRegistry,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn read(&self, run_id: &str) -> String {
        std::fs::read_to_string(log_path(self.dir.to_str().unwrap(), run_id)).unwrap()
    }

    /// The record the run's first resume applies.
    fn start_of(&self, run_id: &str) -> ForkStart {
        let lines: Vec<String> = self.read(run_id).lines().map(str::to_string).collect();
        pending(&lines).unwrap()
    }

    async fn fork(&self, run_id: &str, n: Option<i64>, text: &str) -> (String, bool) {
        let out = fork(&self.db, &self.registry, run_id, n.map(|n| at(text, n))).await.unwrap();
        (out.run.id, out.conversation)
    }
}

/// A finished session `src` whose log is `text`; `forked`: made by a fork.
async fn fixture(text: &str, engine: &str, session: Option<&str>, forked: bool) -> Fixture {
    let dir = std::env::temp_dir().join(format!("puppeteer-fork-chain-{}", Uuid::new_v4()));
    let path = log_path(dir.to_str().unwrap(), "src");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', ?, 'c')")
        .bind(dir.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title, created_at, finished_at, forked_at)
         VALUES ('src', 'p1', 'session', 'done', ?, ?, ?, 'Refactor', 'c', 'f', ?)",
    )
    .bind(engine)
    .bind(session)
    .bind(session.map(|s| format!("/t/{s}.jsonl")))
    .bind(forked.then_some("c"))
    .execute(&db)
    .await
    .unwrap();
    Fixture { db, registry: RunRegistry::default(), dir }
}

fn fork_records(text: &str) -> usize {
    text.lines().filter(|l| l.contains(MARKER)).count()
}

#[tokio::test]
async fn a_fork_at_a_copied_turn_carries_the_session_that_copied_it() {
    let text = chain_a();
    let f = fixture(&text, "claude", Some("P"), true).await;
    // A bookmark in G's part and one past the cut: the owner rule must not change which are copied.
    sqlx::query(
        "INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES
            ('b1', 'src', ?, 'answer', 'two', 'c'), ('b2', 'src', ?, 'question', 'three', 'c')",
    )
    .bind(at(&text, 2) as i64)
    .bind(at(&text, 3) as i64)
    .execute(&f.db)
    .await
    .unwrap();
    let (id, conversation) = f.fork("src", Some(2), &text).await;
    assert!(conversation);
    assert_eq!(f.start_of(&id), claude("G", 2, "/t/G.jsonl"));
    let copied = f.read(&id);
    let kept = &text[..at(&text, 3) as usize];
    assert_eq!(&copied[..copied.trim_end().rfind('\n').unwrap() + 1], kept);
    assert_eq!(fork_records(&copied), fork_records(kept) + 1);
    let marks: Vec<(i64, String)> = sqlx::query_as("SELECT log_offset, side FROM run_bookmarks WHERE run_id = ?")
        .bind(&id)
        .fetch_all(&f.db)
        .await
        .unwrap();
    assert_eq!(marks, vec![(at(&text, 2) as i64, "answer".into())]);
}

#[test]
fn the_cut_does_not_depend_on_the_session() {
    let mut quoted = prompt(1);
    quoted["quote_set"] = json!("set-1");
    let text = chain_a().replacen(&prompt(1).to_string(), &quoted.to_string(), 1);
    let one = text.find(&quoted.to_string()).unwrap() as u64;
    for t in [None, Some(one), Some(at(&text, 2)), Some(at(&text, 3)), Some(at(&text, 4))] {
        let p = analyze(text.as_bytes(), "claude", Some("P"), t).unwrap().unwrap();
        let g = analyze(text.as_bytes(), "claude", Some("G"), t).unwrap().unwrap();
        assert_eq!((p.len, p.last_turn, &p.quote_sets), (g.len, g.last_turn, &g.quote_sets), "through {t:?}");
        assert_eq!(p.quote_sets, vec!["set-1".to_string()]);
    }
}

#[tokio::test]
async fn a_fork_at_the_first_copied_turn_carries_it_too() {
    let text = chain_a();
    let f = fixture(&text, "claude", Some("P"), true).await;
    let (id, conversation) = f.fork("src", Some(1), &text).await;
    assert!(conversation);
    assert_eq!(f.start_of(&id), claude("G", 1, "/t/G.jsonl"));
}

#[tokio::test]
async fn a_fork_at_the_runs_own_turns_or_whole_keeps_its_session() {
    let text = chain_a();
    let f = fixture(&text, "claude", Some("P"), true).await;
    for (n, last) in [(Some(3), 3), (Some(4), 4), (None, 4)] {
        let (id, conversation) = f.fork("src", n, &text).await;
        assert!(conversation, "turn {n:?}");
        assert_eq!(f.start_of(&id), claude("P", last, "/t/P.jsonl"), "turn {n:?}");
    }
}

#[tokio::test]
async fn each_part_of_a_longer_chain_carries_its_own_owner() {
    let text = log(&[
        turns(1, 2, "G"),
        vec![record(claude("G", 2, "/t/G.jsonl"))],
        turns(3, 4, "P1"),
        vec![record(claude("P1", 4, "/t/P1.jsonl"))],
        turns(5, 6, "P2"),
    ]);
    let f = fixture(&text, "claude", Some("P2"), true).await;
    for (n, session) in [(1, "G"), (2, "G"), (3, "P1"), (4, "P1"), (5, "P2"), (6, "P2")] {
        let (id, conversation) = f.fork("src", Some(n), &text).await;
        assert!(conversation, "turn {n}");
        assert_eq!(f.start_of(&id), claude(session, n, &format!("/t/{session}.jsonl")), "turn {n}");
    }
}

#[tokio::test]
async fn a_fork_of_a_fork_not_started_yet_follows_the_owner() {
    let text = chain_a();
    let f = fixture(&text, "claude", Some("P"), true).await;
    let (first, _) = f.fork("src", Some(2), &text).await;
    let (second, conversation) = f.fork(&first, Some(1), &text).await;
    assert!(conversation);
    assert_eq!(f.start_of(&second), claude("G", 1, "/t/G.jsonl"));
}

#[tokio::test]
async fn a_not_started_fork_takes_the_owner_before_its_pending_record() {
    let text = log(&[
        turns(1, 2, "G"),
        vec![record(claude("G", 2, "/t/G.jsonl"))],
        turns(3, 4, "P"),
        vec![record(claude("P", 4, "/t/P.jsonl"))],
    ]);
    let f = fixture(&text, "claude", None, true).await;
    let (id, conversation) = f.fork("src", Some(2), &text).await;
    assert!(conversation);
    assert_eq!(f.start_of(&id), claude("G", 2, "/t/G.jsonl"));
    for n in [Some(4), None] {
        let (id, conversation) = f.fork("src", n, &text).await;
        assert!(conversation, "turn {n:?}");
        assert_eq!(f.start_of(&id), claude("P", 4, "/t/P.jsonl"), "turn {n:?}");
    }
}

#[tokio::test]
async fn an_owner_that_started_afresh_gives_a_fresh_fork() {
    let text = log(&[turns(1, 2, "G"), vec![record(ForkStart::default())], turns(3, 4, "P")]);
    let f = fixture(&text, "claude", Some("P"), true).await;
    let (id, conversation) = f.fork("src", Some(2), &text).await;
    assert!(!conversation);
    assert_eq!(f.start_of(&id), ForkStart::default());
    let (id, conversation) = f.fork("src", Some(4), &text).await;
    assert!(conversation);
    assert_eq!(f.start_of(&id), claude("P", 4, "/t/P.jsonl"));
}

#[tokio::test]
async fn copied_turns_without_the_owners_start_give_a_fresh_fork() {
    let text = chain_a().lines().filter(|l| *l != init("G").to_string()).map(|l| format!("{l}\n")).collect::<String>();
    let f = fixture(&text, "claude", Some("P"), true).await;
    let (id, conversation) = f.fork("src", Some(2), &text).await;
    assert!(!conversation);
    assert_eq!(f.start_of(&id), ForkStart::default());
}

#[tokio::test]
async fn a_side_chat_while_the_first_own_turn_runs_carries_the_owner() {
    let text = log(&[
        turns(1, 2, "G"),
        vec![record(claude("G", 2, "/t/G.jsonl")), prompt(3), init("P"), assistant("P", 3)],
    ]);
    let f = fixture(&text, "claude", Some("P"), true).await;
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'src'").execute(&f.db).await.unwrap();
    let side = crate::runs::side_chat::create(&f.db, &f.registry, "src").await.unwrap();
    assert!(side.conversation);
    assert_eq!(f.start_of(&side.id), claude("G", 2, "/t/G.jsonl"));
    let copied = f.read(&side.id);
    let kept = &text[..at(&text, 3) as usize];
    assert!(copied.starts_with(kept));
    assert_eq!(copied[kept.len()..].lines().count(), 1, "the copy ends with its record");
}

#[tokio::test]
async fn a_side_chat_of_an_idle_fork_keeps_its_session() {
    let text = chain_a();
    let f = fixture(&text, "claude", Some("P"), true).await;
    let side = crate::runs::side_chat::create(&f.db, &f.registry, "src").await.unwrap();
    assert!(side.conversation);
    assert_eq!(f.start_of(&side.id), claude("P", 4, "/t/P.jsonl"));
}

#[tokio::test]
async fn a_codex_fork_at_a_copied_turn_keeps_the_owners_turns() {
    let keep = |turns: u32| ForkStart {
        session_id: Some("G".into()),
        keep_turns: Some(turns),
        transcript_path: Some("/t/G.jsonl".into()),
        ..Default::default()
    };
    let text = log(&[codex_turns(1, 2, "G"), vec![record(keep(2))], codex_turns(3, 4, "P")]);
    let f = fixture(&text, "codex", Some("P"), true).await;
    for (n, want) in [(1, keep(1)), (2, keep(2)), (3, ForkStart::default())] {
        let (id, _) = f.fork("src", Some(n), &text).await;
        assert_eq!(f.start_of(&id), want, "turn {n}");
    }
}

#[test]
fn the_owners_record_resumes_from_its_transcript() {
    let start = claude("G", 2, "/t/G.jsonl");
    let kept = log(&[vec![assistant("G", 2)]]);
    assert_eq!(
        resume_env("claude", &start, Some(kept.as_bytes())),
        Some(vec![("PUPPETEER_FORK_SESSION", "1".to_string()), ("PUPPETEER_RESUME_AT", entry("G", 2))])
    );
    assert_eq!(resume_env("claude", &start, None), None);
    let compacted = log(&[vec![
        assistant("G", 2),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "cb" }),
        assistant("G", 3),
    ]]);
    assert_eq!(resume_env("claude", &start, Some(compacted.as_bytes())), None);
}

#[tokio::test]
async fn a_normal_session_forks_as_before() {
    let text = log(&[turns(1, 3, "s1")]);
    let f = fixture(&text, "claude", Some("s1"), false).await;
    for n in [Some(2), None] {
        let through = n.map(|n| at(&text, n));
        let mut want = analyze(text.as_bytes(), "claude", Some("s1"), through).unwrap().unwrap().start;
        want.transcript_path = Some("/t/s1.jsonl".into());
        let (id, _) = f.fork("src", n, &text).await;
        assert_eq!(f.start_of(&id), want, "turn {n:?}");
    }
}

#[tokio::test]
async fn a_run_no_fork_made_is_not_read_for_an_owner() {
    let text = chain_a();
    let f = fixture(&text, "claude", Some("P"), false).await;
    let (id, conversation) = f.fork("src", Some(2), &text).await;
    assert!(!conversation);
    assert_eq!(f.start_of(&id), ForkStart::default());
}
