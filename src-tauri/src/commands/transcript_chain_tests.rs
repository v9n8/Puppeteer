use super::*;
use crate::commands::run_resync::{resync, ResyncOutcome, Stores};
use crate::commands::sessions::{encode_project_dir, parse_transcript, upsert_session_run_core, SyncOutcome};
use crate::runs::turn_marks::TURN_END;
use serde_json::{json, Value};
use std::fs;

async fn db() -> SqlitePool {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

async fn add(db: &SqlitePool, run_id: &str, session_id: &str, path: Option<&str>) -> Result<(), String> {
    let mut conn = db.acquire().await.unwrap();
    append(&mut *conn, run_id, session_id, path).await
}

fn link(session_id: &str, path: Option<&str>) -> ChainLink {
    ChainLink { session_id: session_id.into(), transcript_path: path.map(Into::into) }
}

#[tokio::test]
async fn append_numbers_links_in_order_per_run() {
    let db = db().await;
    assert_eq!(links(&db, "r1").await.unwrap(), vec![]);
    add(&db, "r1", "a", Some("/s/a.jsonl")).await.unwrap();
    add(&db, "r2", "x", None).await.unwrap();
    add(&db, "r1", "b", None).await.unwrap();
    add(&db, "r1", "c", Some("/s/c.jsonl")).await.unwrap();

    assert_eq!(
        links(&db, "r1").await.unwrap(),
        vec![link("a", Some("/s/a.jsonl")), link("b", None), link("c", Some("/s/c.jsonl"))]
    );
    assert_eq!(links(&db, "r2").await.unwrap(), vec![link("x", None)]);
    let seqs: Vec<i64> = sqlx::query_scalar("SELECT seq FROM run_transcript_chain WHERE run_id = 'r1' ORDER BY seq")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(seqs, vec![0, 1, 2]);
}

#[tokio::test]
async fn a_session_already_in_the_chain_is_refused() {
    let db = db().await;
    add(&db, "r1", "a", None).await.unwrap();
    assert!(add(&db, "r1", "a", Some("/other/a.jsonl")).await.is_err());
    assert_eq!(links(&db, "r1").await.unwrap(), vec![link("a", None)]);
    // Another run may still name the same session.
    add(&db, "r2", "a", None).await.unwrap();
}

// --- Synthetic transcripts with the real shapes: the CLI ends the old file with
// `continued-in` followed by uuid-less metadata; the new file starts with copies (same
// `uuid`, `requestSessionId` = the old session) of the old file's last records.

fn at(minute: u32) -> String {
    format!("2026-12-23T10:{minute:02}:00.000Z")
}

fn user(cwd: &str, sid: &str, uuid: &str, minute: u32, text: &str) -> Value {
    json!({"type": "user", "uuid": uuid, "sessionId": sid, "cwd": cwd, "isSidechain": false, "timestamp": at(minute),
           "message": {"role": "user", "content": text}})
}

fn assistant(cwd: &str, sid: &str, uuid: &str, minute: u32, text: &str, tokens: (i64, i64)) -> Value {
    json!({"type": "assistant", "uuid": uuid, "sessionId": sid, "cwd": cwd, "isSidechain": false, "timestamp": at(minute),
           "message": {"role": "assistant", "model": "claude-opus-4", "content": [{"type": "text", "text": text}],
                       "usage": {"input_tokens": tokens.0, "output_tokens": tokens.1}}})
}

fn turn_end(cwd: &str, sid: &str, uuid: &str, minute: u32) -> Value {
    json!({"type": "system", "subtype": "turn_duration", "durationMs": 1000, "uuid": uuid, "sessionId": sid, "cwd": cwd,
           "isSidechain": false, "timestamp": at(minute)})
}

/// A copy of `record` as the new session `sid` writes it.
fn copied(mut record: Value, sid: &str, from: &str) -> Value {
    record["sessionId"] = json!(sid);
    record["requestSessionId"] = json!(from);
    record
}

/// The CLI's bookkeeping of a move: the record, then the metadata it writes after it.
fn moved(sid: &str, next: &str, minute: u32) -> Vec<Value> {
    vec![
        json!({"type": "continued-in", "timestamp": at(minute), "sessionId": sid, "continuedInSessionId": next}),
        json!({"type": "last-prompt", "sessionId": sid, "lastPrompt": "second prompt"}),
        json!({"type": "cost-state", "sessionId": sid, "costUsd": 0.1}),
    ]
}

fn text(records: &[Value]) -> String {
    records.iter().map(|r| format!("{r}\n")).collect()
}

/// (session id, file text) of A → B (→ C). A: turns 1–2; B: copies A's turn 2, then turn 3
/// and an `ai-title`; C (when asked, B then moves on): copies B's turn 3, then turn 4.
struct Chain {
    a: (String, String),
    b: (String, String),
    c: (String, String),
}

fn chain(cwd: &str, to_c: bool) -> Chain {
    let [sa, sb, sc] = [0; 3].map(|_| uuid::Uuid::new_v4().to_string());
    let a4 = user(cwd, &sa, "a4", 3, "second prompt");
    let a5 = assistant(cwd, &sa, "a5", 4, "answer two", (20, 7));
    let a6 = turn_end(cwd, &sa, "a6", 5);
    let mut a = vec![
        user(cwd, &sa, "a1", 0, "first prompt"),
        assistant(cwd, &sa, "a2", 1, "answer one", (10, 5)),
        turn_end(cwd, &sa, "a3", 2),
        a4.clone(),
        a5.clone(),
        a6.clone(),
    ];
    a.extend(moved(&sa, &sb, 6));
    let b1 = user(cwd, &sb, "b1", 7, "third prompt");
    let b2 = assistant(cwd, &sb, "b2", 8, "answer three", (30, 9));
    let mut b = vec![
        copied(a4, &sb, &sa),
        copied(a5, &sb, &sa),
        copied(a6, &sb, &sa),
        json!({"type": "mode", "sessionId": sb, "mode": "default"}),
        b1.clone(),
        b2.clone(),
        turn_end(cwd, &sb, "b3", 9),
        json!({"type": "ai-title", "sessionId": sb, "aiTitle": "Title from B"}),
    ];
    let mut c = Vec::new();
    if to_c {
        b.extend(moved(&sb, &sc, 10));
        c = vec![
            copied(b1, &sc, &sb),
            copied(b2, &sc, &sb),
            user(cwd, &sc, "c1", 11, "fourth prompt"),
            assistant(cwd, &sc, "c2", 12, "answer four", (40, 11)),
            turn_end(cwd, &sc, "c3", 13),
        ];
    }
    Chain { a: (sa, text(&a)), b: (sb, text(&b)), c: (sc, text(&c)) }
}

/// What `read_earlier` keeps of an earlier file: its [`kept_part`], else all of it.
fn kept(text: &str, next: &str) -> String {
    kept_part(text, next).unwrap_or(text).to_string()
}

/// Each text appears once in `log`, in this order.
fn once_in_order(log: &str, texts: &[&str]) {
    let mut last = 0;
    for t in texts {
        assert_eq!(log.matches(t).count(), 1, "{t} in {log}");
        let pos = log.find(t).unwrap();
        assert!(pos >= last, "{t} out of order in {log}");
        last = pos;
    }
}

const A_TO_B: [&str; 6] = ["first prompt", "answer one", "second prompt", "answer two", "third prompt", "answer three"];

#[test]
fn a_continued_session_reads_as_one_transcript() {
    let cwd = "/w/shop";
    let ch = chain(cwd, false);
    let merged = merge_texts(&[kept(&ch.a.1, &ch.b.0)], &ch.b.1);
    let parsed = parse_transcript_text(&merged, cwd).unwrap();

    once_in_order(&parsed.log, &A_TO_B);
    // The move's bookkeeping is not part of the conversation.
    for kind in ["continued-in", "last-prompt", "cost-state"] {
        assert!(!merged.contains(&format!("\"type\":\"{kind}\"")), "{kind}");
    }
    // A copied answer is counted once, so are its usage and its turn's end mark.
    assert_eq!((parsed.usage.input, parsed.usage.output, parsed.turn_count), (60, 21, 3));
    assert_eq!(parsed.log.matches(TURN_END).count(), 3);
    assert_eq!(parsed.title, "Title from B");
    assert_eq!(parsed.last_message_at.as_deref(), Some(at(8).as_str()));
}

#[test]
fn each_turn_of_a_three_file_chain_shows_once() {
    let cwd = "/w/shop";
    let ch = chain(cwd, true);
    let earlier = [kept(&ch.a.1, &ch.b.0), kept(&ch.b.1, &ch.c.0)];
    let parsed = parse_transcript_text(&merge_texts(&earlier, &ch.c.1), cwd).unwrap();
    let mut all = A_TO_B.to_vec();
    all.extend(["fourth prompt", "answer four"]);
    once_in_order(&parsed.log, &all);
    assert_eq!((parsed.usage.input, parsed.usage.output, parsed.turn_count), (100, 32, 4));
}

#[test]
fn an_old_file_without_its_record_is_kept_whole_and_copies_still_count_once() {
    let cwd = "/w/shop";
    let ch = chain(cwd, false);
    // The record names another session: not this move, nothing is cut.
    assert_eq!(kept_part(&ch.a.1, "other"), None);
    assert!(kept_part(&ch.a.1, &ch.b.0).is_some_and(|k| k.ends_with('\n') && !k.contains("continued-in")));
    let parsed = parse_transcript_text(&merge_texts(&[kept(&ch.a.1, "other")], &ch.b.1), cwd).unwrap();
    once_in_order(&parsed.log, &A_TO_B);
    assert_eq!((parsed.usage.input, parsed.usage.output, parsed.turn_count), (60, 21, 3));
}

// --- Through the shared sync core and Re-sync.

/// A project folder, a transcript store holding A and B (A → B), and run `r1` following B.
struct Fixture {
    root: PathBuf,
    cwd: String,
    store: PathBuf,
    ch: Chain,
    a: PathBuf,
    b: PathBuf,
    log: PathBuf,
    db: SqlitePool,
}

impl Fixture {
    async fn new(chained: bool) -> Fixture {
        let root = std::env::temp_dir().join(format!("puppeteer-chain-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        let store = root.join("store");
        fs::create_dir_all(&store).unwrap();
        let ch = chain(&cwd, false);
        let (a, b) = (store.join(format!("{}.jsonl", ch.a.0)), store.join(format!("{}.jsonl", ch.b.0)));
        fs::write(&a, &ch.a.1).unwrap();
        fs::write(&b, &ch.b.1).unwrap();
        let db = db().await;
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title_auto, created_at) \
             VALUES ('r1', 'p1', 'session', 'done', 'claude', ?, ?, 1, 'c')",
        )
        .bind(&ch.b.0)
        .bind(b.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
        if chained {
            add(&db, "r1", &ch.a.0, a.to_str()).await.unwrap();
        }
        let runs_dir = crate::data_root::get().runs_dir(&cwd);
        fs::create_dir_all(&runs_dir).unwrap();
        let log = runs_dir.join("r1.log");
        Fixture { root, cwd, store, ch, a, b, log, db }
    }

    async fn sync(&self) -> SyncOutcome {
        let (cwd, sid) = (self.cwd.as_str(), self.ch.b.0.as_str());
        upsert_session_run_core(&self.db, "p1", "p", cwd, cwd, sid, "claude", &self.b, parse_transcript, false, false)
            .await
            .unwrap()
    }

    async fn resync(&self) -> Result<ResyncOutcome, String> {
        let stores = Stores { claude_dirs: vec![self.store.clone()], codex_roots: Vec::new() };
        resync(&self.db, &crate::runs::new_registry(), "r1", &stores).await
    }

    /// (transcript_path, transcript_synced_size, title) of `r1`.
    async fn run(&self) -> (Option<String>, Option<i64>, Option<String>) {
        sqlx::query_as("SELECT transcript_path, transcript_synced_size, title FROM runs WHERE id = 'r1'")
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    async fn usage(&self) -> (i64, i64) {
        sqlx::query_as("SELECT SUM(input_tokens), SUM(output_tokens) FROM run_usage WHERE run_id = 'r1'")
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.log).unwrap()
    }

    /// The CLI writes another turn to B.
    fn grow_head(&self) {
        let (cwd, sb) = (self.cwd.as_str(), self.ch.b.0.as_str());
        let more = text(&[user(cwd, sb, "b4", 20, "fifth prompt"), assistant(cwd, sb, "b5", 21, "answer five", (1, 1))]);
        fs::write(&self.b, format!("{}{more}", self.ch.b.1)).unwrap();
    }

    fn head_size(&self) -> Option<i64> {
        Some(fs::metadata(&self.b).unwrap().len() as i64)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // The runs folder is inside the project folder (no data root is set in tests).
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn a_run_without_a_chain_is_synced_from_its_one_file_as_before() {
    let f = Fixture::new(false).await;
    assert!(matches!(f.sync().await, SyncOutcome::Updated(id) if id == "r1"));
    assert_eq!(f.log(), parse_transcript(&f.b, &f.cwd).unwrap().log);
    assert!(!f.log().contains("first prompt"));
}

#[tokio::test]
async fn a_chained_run_is_built_from_every_file_and_follows_the_newest() {
    let f = Fixture::new(true).await;
    assert!(matches!(f.sync().await, SyncOutcome::Updated(id) if id == "r1"));
    let log = f.log();
    once_in_order(&log, &A_TO_B);
    assert!(!log.contains("continued-in") && !log.contains("cost-state"));
    assert_eq!(f.usage().await, (60, 21));
    let b = f.b.to_str().map(str::to_string);
    assert_eq!(f.run().await, (b.clone(), f.head_size(), Some("Title from B".into())));

    // The newest file did not grow: nothing is rewritten.
    let modified = fs::metadata(&f.log).unwrap().modified().unwrap();
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    assert_eq!(f.log(), log);
    assert_eq!(fs::metadata(&f.log).unwrap().modified().unwrap(), modified);
    assert_eq!(f.run().await.1, f.head_size());

    // It grew: the new turn comes in once, after the rest.
    f.grow_head();
    assert!(matches!(f.sync().await, SyncOutcome::Updated(_)));
    let mut all = A_TO_B.to_vec();
    all.extend(["fifth prompt", "answer five"]);
    once_in_order(&f.log(), &all);
    assert_eq!(f.run().await.0, b);
    assert_eq!(f.run().await.1, f.head_size());
    assert_eq!(f.usage().await, (61, 22));
}

#[tokio::test]
async fn resync_builds_the_same_log_and_leaves_a_head_that_did_not_grow() {
    let f = Fixture::new(true).await;
    f.grow_head();
    assert!(matches!(f.sync().await, SyncOutcome::Updated(_)));
    let synced = f.log();

    // The same files, re-synced from scratch.
    fs::remove_file(&f.log).unwrap();
    sqlx::query("UPDATE runs SET transcript_synced_size = NULL").execute(&f.db).await.unwrap();
    let out = f.resync().await.unwrap();
    assert!(!out.unchanged);
    assert_eq!(f.log(), synced);

    let out = f.resync().await.unwrap();
    assert!(out.unchanged);
    assert_eq!(f.log(), synced);
}

#[tokio::test]
async fn what_only_the_app_log_held_survives_a_chain_rebuild() {
    let f = Fixture::new(true).await;
    assert!(matches!(f.sync().await, SyncOutcome::Updated(_)));
    // The app's log: the first prompt (from A) was quoted, and a conductor result card.
    let quoted: String = f
        .log()
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if v["type"] == "user" && v["message"]["content"] == "first prompt" {
                v["quote_set"] = json!("q1");
            }
            format!("{v}\n")
        })
        .collect();
    assert!(quoted.contains("\"quote_set\":\"q1\""), "{quoted}");
    let card = format!(
        "{{\"type\":\"{}\",\"workers\":[{{\"id\":\"w1\",\"status\":\"done\"}}]}}",
        crate::conductor::worker_results::RECORD_TYPE
    );
    fs::write(&f.log, format!("{quoted}{card}\n")).unwrap();

    f.grow_head();
    assert!(matches!(f.sync().await, SyncOutcome::Updated(_)));
    let log = f.log();
    assert!(log.contains("\"quote_set\":\"q1\""), "{log}");
    assert!(log.contains(&card), "{log}");
    assert!(log.contains("fifth prompt"));
}

#[tokio::test]
async fn an_earlier_file_only_in_an_account_store_is_found() {
    let f = Fixture::new(false).await;
    // The stored path is stale; an account's store has the file.
    let config = f.root.join("account");
    let dir = config.join("projects").join(encode_project_dir(&f.cwd));
    fs::create_dir_all(&dir).unwrap();
    fs::rename(&f.a, dir.join(f.a.file_name().unwrap())).unwrap();
    sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('acc', 'work', ?, 'c')")
        .bind(config.to_str().unwrap())
        .execute(&f.db)
        .await
        .unwrap();
    add(&f.db, "r1", &f.ch.a.0, f.a.to_str()).await.unwrap();

    assert!(matches!(f.sync().await, SyncOutcome::Updated(_)));
    once_in_order(&f.log(), &A_TO_B);
}

/// A link whose file is in no store, or whose id is not a plain one, keeps the log as it is
/// (`transcript_chain_missing` warning); Re-sync reports it cannot read the transcript.
#[tokio::test]
async fn a_missing_earlier_file_keeps_the_log_and_resync_fails() {
    for session in [None, Some("../escape")] {
        let f = Fixture::new(false).await;
        match session {
            None => {
                fs::remove_file(&f.a).unwrap();
                add(&f.db, "r1", &f.ch.a.0, f.a.to_str()).await.unwrap();
            }
            Some(sid) => add(&f.db, "r1", sid, None).await.unwrap(),
        }
        fs::write(&f.log, "OLD\n").unwrap();
        sqlx::query("UPDATE runs SET transcript_synced_size = 0").execute(&f.db).await.unwrap();

        assert!(matches!(f.sync().await, SyncOutcome::Skipped), "{session:?}");
        assert_eq!(f.log(), "OLD\n");
        assert_eq!(f.run().await.1, Some(0));
        assert_eq!(f.resync().await, Err("The transcript could not be read for this session".into()));
        assert_eq!(f.log(), "OLD\n");
    }
}

/// A DB error while reading the chain fails the sync like the core's own queries, instead
/// of passing for "nothing to do".
#[tokio::test]
async fn a_db_error_reading_the_chain_is_passed_up() {
    let f = Fixture::new(false).await;
    sqlx::query("DROP TABLE run_transcript_chain").execute(&f.db).await.unwrap();
    let (cwd, sid) = (f.cwd.as_str(), f.ch.b.0.as_str());
    let out = upsert_session_run_core(&f.db, "p1", "p", cwd, cwd, sid, "claude", &f.b, parse_transcript, false, false).await;
    assert!(out.is_err_and(|e| e.contains("run_transcript_chain")));
}

/// Only the Claude CLI continues a session in a new file: a chain on another engine's run
/// is not read with the Claude parser, the log stays as it is.
#[tokio::test]
async fn a_chained_run_of_another_engine_keeps_its_log() {
    let f = Fixture::new(true).await;
    sqlx::query("UPDATE runs SET engine = 'codex', transcript_synced_size = 0").execute(&f.db).await.unwrap();
    fs::write(&f.log, "OLD\n").unwrap();
    assert!(matches!(f.sync().await, SyncOutcome::Skipped));
    assert_eq!(f.log(), "OLD\n");
    assert_eq!(f.run().await.1, Some(0));
}
