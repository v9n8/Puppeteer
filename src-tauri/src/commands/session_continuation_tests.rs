use super::*;
use crate::commands::session_scope::{reconcile, Project};
use crate::commands::sessions::{encode_project_dir, upsert_claude_session_in};
use serde_json::{json, Value};
use std::fs;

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

fn copied(mut record: Value, sid: &str, from: &str) -> Value {
    record["sessionId"] = json!(sid);
    record["requestSessionId"] = json!(from);
    record
}

/// The CLI's bookkeeping of a move: the record, then the metadata it writes after it.
fn moved(sid: &str, next: &str, minute: u32) -> Vec<Value> {
    vec![
        json!({"type": "continued-in", "timestamp": at(minute), "sessionId": sid, "continuedInSessionId": next}),
        json!({"type": "last-prompt", "sessionId": sid, "lastPrompt": "x"}),
        json!({"type": "cost-state", "sessionId": sid, "costUsd": 0.1}),
    ]
}

fn text(records: &[Value]) -> String {
    records.iter().map(|r| format!("{r}\n")).collect()
}

/// One session's turns; the first one, when `from` is set, are copies of `from`'s last turn.
struct Session {
    id: String,
    /// Before the CLI moved on (no `continued-in`).
    open: String,
    /// The last turn, as the next session copies it.
    last: Vec<Value>,
}

fn session(cwd: &str, n: u32, from: Option<&Session>) -> Session {
    let id = uuid::Uuid::new_v4().to_string();
    let mut records: Vec<Value> = from.map(|f| f.last.iter().map(|r| copied(r.clone(), &id, &f.id)).collect()).unwrap_or_default();
    let last = vec![
        user(cwd, &id, &format!("u{n}"), n * 2, &format!("prompt {n}")),
        assistant(cwd, &id, &format!("a{n}"), n * 2 + 1, &format!("answer {n}"), (10 * i64::from(n), i64::from(n))),
    ];
    records.extend(last.clone());
    Session { id, open: text(&records), last }
}

/// The session's file once the CLI continued it in `next`.
fn closed(s: &Session, next: &Session) -> String {
    format!("{}{}", s.open, text(&moved(&s.id, &next.id, 50)))
}

/// A project folder, its transcript store, and runs inserted as the app's mirrored cards.
struct Env {
    root: PathBuf,
    cwd: String,
    stores: PathBuf,
    dir: PathBuf,
    db: SqlitePool,
}

impl Env {
    async fn new() -> Env {
        Env::open(false).await
    }

    /// `app_db`: on the app's own database file (`db::init_db`: WAL, busy timeout, a pool of
    /// connections), as concurrent writers see it; else one in-memory connection.
    async fn open(app_db: bool) -> Env {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!("puppeteer-cont-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        fs::create_dir_all(&cwd).unwrap();
        let stores = root.join("store");
        let dir = stores.join(encode_project_dir(&cwd));
        fs::create_dir_all(&dir).unwrap();
        let db = if app_db {
            crate::db::init_db(&root.join("data.db")).await.unwrap()
        } else {
            let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
            sqlx::migrate!("./migrations").run(&db).await.unwrap();
            db
        };
        for (id, path) in [("p1", cwd.clone()), ("p2", root.join("other").to_str().unwrap().to_string())] {
            sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
                .bind(id)
                .bind(id)
                .bind(path)
                .execute(&db)
                .await
                .unwrap();
        }
        Env { root, cwd, stores, dir, db }
    }

    fn file(&self, sid: &str) -> PathBuf {
        self.dir.join(format!("{sid}.jsonl"))
    }

    fn write(&self, sid: &str, text: &str) {
        fs::write(self.file(sid), text).unwrap();
    }

    async fn insert_run(&self, run_id: &str, project_id: &str, sid: &str) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title_auto, created_at, mirrored) \
             VALUES (?, ?, 'session', 'done', 'claude', ?, ?, 1, 'c', 1)",
        )
        .bind(run_id)
        .bind(project_id)
        .bind(sid)
        .bind(self.file(sid).to_str().unwrap())
        .execute(&self.db)
        .await
        .unwrap();
    }

    async fn sync(&self, sid: &str) -> SyncOutcome {
        let dirs = [self.dir.clone()];
        upsert_claude_session_in(&self.db, "p1", "p", &self.cwd, &self.cwd, sid, &dirs, None, true).await.unwrap()
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.db).await.unwrap();
    }

    /// (run id, session id) of every run, by id.
    async fn runs(&self) -> Vec<(String, Option<String>)> {
        sqlx::query_as("SELECT id, session_id FROM runs ORDER BY id").fetch_all(&self.db).await.unwrap()
    }

    async fn chain(&self, run_id: &str) -> Vec<String> {
        transcript_chain::links(&self.db, run_id).await.unwrap().into_iter().map(|l| l.session_id).collect()
    }

    fn log_path(&self, run_id: &str) -> PathBuf {
        crate::data_root::get().run_log(&self.cwd, run_id)
    }

    fn log(&self, run_id: &str) -> String {
        fs::read_to_string(self.log_path(run_id)).unwrap()
    }

    async fn usage(&self) -> (i64, i64) {
        sqlx::query_as("SELECT SUM(input_tokens), SUM(output_tokens) FROM run_usage").fetch_one(&self.db).await.unwrap()
    }

    /// Everything a pass could change: run rows, chains, usage rows and the logs.
    async fn snapshot(&self) -> String {
        let runs: Vec<(String, Option<String>, Option<String>, Option<i64>, Option<String>)> =
            sqlx::query_as("SELECT id, session_id, transcript_path, transcript_synced_size, title FROM runs ORDER BY id")
                .fetch_all(&self.db)
                .await
                .unwrap();
        let chain: Vec<(String, i64, String)> =
            sqlx::query_as("SELECT run_id, seq, session_id FROM run_transcript_chain ORDER BY run_id, seq")
                .fetch_all(&self.db)
                .await
                .unwrap();
        let usage: Vec<(String, Option<String>, i64)> =
            sqlx::query_as("SELECT id, run_id, total_tokens FROM run_usage ORDER BY id").fetch_all(&self.db).await.unwrap();
        let logs: Vec<String> = runs.iter().map(|r| fs::read_to_string(self.log_path(&r.0)).unwrap_or_default()).collect();
        format!("{runs:?}\n{chain:?}\n{usage:?}\n{logs:?}")
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // The runs folder is inside the project folder (no data root is set in tests).
        let _ = fs::remove_dir_all(&self.root);
    }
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

fn updated(outcome: SyncOutcome, run_id: &str) -> bool {
    matches!(outcome, SyncOutcome::Updated(id) if id == run_id)
}

/// A's record (followed by `last-prompt` and `cost-state`) moves A's run to B: one card,
/// both files in its log once, no tombstone.
#[tokio::test]
async fn the_run_follows_the_file_its_session_was_continued_in() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    env.write(&a.id, &closed(&a, &b));
    env.write(&b.id, &b.open);
    env.insert_run("r1", "p1", &a.id).await;

    assert!(updated(env.sync(&a.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    let path: String = sqlx::query_scalar("SELECT transcript_path FROM runs").fetch_one(&env.db).await.unwrap();
    assert_eq!(path, env.file(&b.id).to_str().unwrap());
    assert_eq!(env.chain("r1").await, vec![a.id.clone()]);
    once_in_order(&env.log("r1"), &["prompt 1", "answer 1", "prompt 2", "answer 2"]);
    let tombstones: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deleted_sessions").fetch_one(&env.db).await.unwrap();
    assert_eq!(tombstones, 0);

    // The old file gets another bookkeeping line: it never comes back as a card.
    fs::write(env.file(&a.id), format!("{}{}", closed(&a, &b), text(&[json!({"type": "cost-state", "costUsd": 0.2})]))).unwrap();
    assert!(matches!(env.sync(&a.id).await, SyncOutcome::Skipped));
    assert_eq!(env.runs().await.len(), 1);
}

/// B's file is not on disk yet: nothing moves; once it is, the next pass moves the run.
#[tokio::test]
async fn the_run_waits_for_the_new_file() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    env.write(&a.id, &closed(&a, &b));
    env.insert_run("r1", "p1", &a.id).await;

    env.sync(&a.id).await;
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(a.id.clone()))]);
    assert!(env.chain("r1").await.is_empty());

    env.write(&b.id, &b.open);
    assert!(updated(env.sync(&a.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    assert_eq!(env.chain("r1").await, vec![a.id.clone()]);
}

/// B seen first: its hint names A, A's record confirms it, so A's run takes B (no new card).
#[tokio::test]
async fn a_new_session_confirmed_as_a_continuation_joins_its_predecessor() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    env.write(&a.id, &closed(&a, &b));
    env.write(&b.id, &b.open);
    env.insert_run("r1", "p1", &a.id).await;

    assert!(updated(env.sync(&b.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    assert_eq!(env.chain("r1").await, vec![a.id.clone()]);
}

/// A hint without A's record, or no hint at all: imported as before (never a guess).
#[tokio::test]
async fn without_a_record_a_new_session_is_its_own_card() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    let lone = session(&env.cwd, 3, None);
    env.write(&a.id, &a.open);
    env.write(&b.id, &b.open);
    env.write(&lone.id, &lone.open);
    env.insert_run("r1", "p1", &a.id).await;

    assert!(matches!(env.sync(&b.id).await, SyncOutcome::Imported(_)));
    assert!(matches!(env.sync(&lone.id).await, SyncOutcome::Imported(_)));
    let held: Vec<Option<String>> = env.runs().await.into_iter().map(|r| r.1).collect();
    assert_eq!(held.len(), 3);
    assert!(held.contains(&Some(a.id.clone())));
    assert!(env.chain("r1").await.is_empty());
}

/// B already a card: it merges into A's card, its bookmark lands on the same prompt in
/// the merged log, its flag moves, its usage rows go (the chain is counted once).
#[tokio::test]
async fn an_existing_card_of_the_new_session_merges_into_the_old_one() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    env.write(&a.id, &a.open);
    env.write(&b.id, &b.open);
    env.insert_run("r1", "p1", &a.id).await;
    let SyncOutcome::Imported(rb) = env.sync(&b.id).await else { panic!("B is a card of its own") };

    // On card B: a bookmark on B's own prompt and a flag.
    let b_log = env.log(&rb);
    let at = b_log.find("prompt 2").unwrap();
    let line = b_log[..at].rfind('\n').map_or(0, |i| i + 1);
    sqlx::query("INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES ('bm', ?, ?, 'question', 'prompt 2', 'c')")
        .bind(&rb)
        .bind(line as i64)
        .execute(&env.db)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET flag_id = 'f1' WHERE id = ?").bind(&rb).execute(&env.db).await.unwrap();

    // The CLI writes A's record: the cards become one.
    env.write(&a.id, &closed(&a, &b));
    assert!(updated(env.sync(&a.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    assert_eq!(env.chain("r1").await, vec![a.id.clone()]);
    let log = env.log("r1");
    once_in_order(&log, &["prompt 1", "answer 1", "prompt 2", "answer 2"]);
    let tombstones: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deleted_sessions").fetch_one(&env.db).await.unwrap();
    assert_eq!(tombstones, 0);
    assert!(!env.log_path(&rb).exists());

    let (run_id, offset): (String, i64) =
        sqlx::query_as("SELECT run_id, log_offset FROM run_bookmarks WHERE id = 'bm'").fetch_one(&env.db).await.unwrap();
    assert_eq!(run_id, "r1");
    let marked = log[offset as usize..].lines().next().unwrap();
    assert!(marked.contains("prompt 2") && marked.contains("\"user\""), "{marked}");
    let flag: Option<String> = sqlx::query_scalar("SELECT flag_id FROM runs WHERE id = 'r1'").fetch_one(&env.db).await.unwrap();
    assert_eq!(flag.as_deref(), Some("f1"));
    // A: 10 in / 1 out; B's new turn: 20 / 2. The copied turn of A is not counted again.
    assert_eq!(env.usage().await, (30, 3));
}

/// The four orders of a three-file chain end the same: one run holding C, chain [A, B],
/// every turn once; a second pass changes nothing and counts nothing.
#[tokio::test]
async fn a_chain_of_three_ends_as_one_card_in_every_order() {
    for order in ["a_first", "b_first", "c_first", "three_cards"] {
        let env = Env::new().await;
        let a = session(&env.cwd, 1, None);
        let b = session(&env.cwd, 2, Some(&a));
        let c = session(&env.cwd, 3, Some(&b));
        env.write(&a.id, &closed(&a, &b));
        env.write(&b.id, &closed(&b, &c));
        env.write(&c.id, &c.open);
        env.insert_run("r1", "p1", &a.id).await;
        let syncs: Vec<&str> = match order {
            "a_first" => vec![a.id.as_str(), b.id.as_str(), c.id.as_str()],
            "b_first" => vec![b.id.as_str(), c.id.as_str(), a.id.as_str()],
            "c_first" => vec![c.id.as_str(), a.id.as_str(), b.id.as_str()],
            _ => {
                env.insert_run("r2", "p1", &b.id).await;
                env.insert_run("r3", "p1", &c.id).await;
                vec![c.id.as_str(), b.id.as_str(), a.id.as_str()]
            }
        };
        for sid in &syncs {
            env.sync(sid).await;
        }
        assert_eq!(env.runs().await, vec![("r1".to_string(), Some(c.id.clone()))], "{order}");
        assert_eq!(env.chain("r1").await, vec![a.id.clone(), b.id.clone()], "{order}");
        once_in_order(&env.log("r1"), &["prompt 1", "prompt 2", "prompt 3", "answer 3"]);
        assert_eq!(env.usage().await, (60, 6), "{order}");

        let before = env.snapshot().await;
        for sid in &syncs {
            assert!(matches!(env.sync(sid).await, SyncOutcome::Skipped), "{order} {sid}");
        }
        assert_eq!(env.snapshot().await, before, "{order}");
    }
}

/// A running run is left alone; once it is done, a later pass moves it.
#[tokio::test]
async fn a_running_run_moves_only_once_it_is_done() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    env.write(&a.id, &closed(&a, &b));
    env.write(&b.id, &b.open);
    env.insert_run("r1", "p1", &a.id).await;
    env.exec("UPDATE runs SET status = 'running'").await;

    assert!(matches!(env.sync(&a.id).await, SyncOutcome::Skipped));
    // B seen meanwhile: no card of its own either.
    assert!(matches!(env.sync(&b.id).await, SyncOutcome::Skipped));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(a.id.clone()))]);

    env.exec("UPDATE runs SET status = 'done'").await;
    assert!(updated(env.sync(&a.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
}

/// A trashed card and a live one, or a card in another project: never merged.
#[tokio::test]
async fn cards_in_the_trash_or_another_project_are_not_merged() {
    for case in ["trashed", "other_project"] {
        let env = Env::new().await;
        let a = session(&env.cwd, 1, None);
        let b = session(&env.cwd, 2, Some(&a));
        env.write(&a.id, &closed(&a, &b));
        env.write(&b.id, &b.open);
        env.insert_run("r1", "p1", &a.id).await;
        if case == "trashed" {
            env.exec("UPDATE runs SET deleted_at = 'c' WHERE id = 'r1'").await;
            env.insert_run("r2", "p1", &b.id).await;
        } else {
            env.insert_run("r2", "p2", &b.id).await;
        }
        env.sync(&a.id).await;
        let expected = vec![("r1".to_string(), Some(a.id.clone())), ("r2".to_string(), Some(b.id.clone()))];
        assert_eq!(env.runs().await, expected, "{case}");
        assert!(env.chain("r1").await.is_empty(), "{case}");
    }
}

/// Opening the project merges every duplicate pair and says so; the second time, nothing.
#[tokio::test]
async fn the_project_open_reconcile_merges_existing_pairs() {
    let env = Env::new().await;
    for (n, (ra, rb)) in [("r1", "r2"), ("r3", "r4")].into_iter().enumerate() {
        let a = session(&env.cwd, 1 + 2 * n as u32, None);
        let b = session(&env.cwd, 2 + 2 * n as u32, Some(&a));
        env.write(&a.id, &closed(&a, &b));
        env.write(&b.id, &b.open);
        env.insert_run(ra, "p1", &a.id).await;
        env.insert_run(rb, "p1", &b.id).await;
    }
    let project = Project { id: "p1".into(), name: "p".into(), path: env.cwd.clone() };
    let stores = [env.stores.clone()];

    assert!(reconcile(&env.db, &project, &stores).await.unwrap() > 0);
    let kept: Vec<String> = env.runs().await.into_iter().map(|r| r.0).collect();
    assert_eq!(kept, vec!["r1".to_string(), "r3".to_string()]);
    assert_eq!(env.chain("r1").await.len(), 1);
    assert_eq!(env.chain("r3").await.len(), 1);

    let before = env.snapshot().await;
    assert_eq!(reconcile(&env.db, &project, &stores).await, Ok(0));
    assert_eq!(env.snapshot().await, before);
}

/// Two cards, A not yet continued: r1 holds A, card B imported on its own. Returns B's run.
async fn two_cards(env: &Env, a: &Session, b: &Session) -> String {
    env.write(&a.id, &a.open);
    env.write(&b.id, &b.open);
    env.insert_run("r1", "p1", &a.id).await;
    let SyncOutcome::Imported(rb) = env.sync(&b.id).await else { panic!("B is a card of its own") };
    rb
}

/// The watcher syncs A and B in two tasks at once: the merge waits until card B's own
/// sync ended, so no usage row or log is written for a card that is already gone.
#[tokio::test]
async fn a_merge_waits_for_the_sync_of_the_card_it_removes() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    let rb = two_cards(&env, &a, &b).await;
    env.write(&a.id, &closed(&a, &b));

    let dirs = vec![env.dir.clone()];
    let in_flight = follow(&env.db, "p1", "p", &env.cwd, &env.cwd, &b.id, &dirs, None).await.unwrap();
    assert!(in_flight.done.is_none());
    let (db, cwd, sid) = (env.db.clone(), env.cwd.clone(), a.id.clone());
    let merge = tokio::spawn(async move {
        upsert_claude_session_in(&db, "p1", "p", &cwd, &cwd, &sid, &dirs, None, true).await.unwrap()
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!merge.is_finished());
    // Card B's sync writes its usage meanwhile; the merge then removes it with the card.
    sqlx::query("INSERT INTO run_usage (id, run_id, project_id, engine, input_tokens, output_tokens, total_tokens, created_at) VALUES ('late', ?, 'p1', 'claude', 20, 2, 22, 'c')")
        .bind(&rb)
        .execute(&env.db)
        .await
        .unwrap();
    assert_eq!(env.runs().await.len(), 2);

    drop(in_flight);
    assert!(updated(merge.await.unwrap(), "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    assert_eq!(env.usage().await, (30, 3));
}

/// The sync after a merge did not rebuild the log: card B's log is already in the kept
/// run's, so the next rebuild still carries B's quote card.
#[tokio::test]
async fn card_b_log_is_carried_even_when_the_rebuild_comes_later() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    let rb = two_cards(&env, &a, &b).await;
    // Card B's prompt was sent from the app with a quote.
    let quoted: String = env
        .log(&rb)
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if v["type"] == "user" && v["message"]["content"] == "prompt 2" {
                v["quote_set"] = json!("qb");
            }
            format!("{v}\n")
        })
        .collect();
    fs::write(env.log_path(&rb), &quoted).unwrap();
    // The follow-up sync is skipped (here: B's session tombstoned, a state the sync skips on).
    env.exec(&format!("INSERT INTO deleted_sessions (project_id, session_id, engine, deleted_at) VALUES ('p1', '{}', 'claude', 'c')", b.id)).await;
    env.write(&a.id, &closed(&a, &b));
    assert!(updated(env.sync(&a.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    assert!(env.log("r1").contains("\"quote_set\":\"qb\""));
    assert!(!env.log_path(&rb).exists());

    env.exec("DELETE FROM deleted_sessions").await;
    assert!(updated(env.sync(&b.id).await, "r1"));
    let log = env.log("r1");
    once_in_order(&log, &["prompt 1", "answer 1", "prompt 2", "answer 2"]);
    let line = log.lines().find(|l| l.contains("prompt 2") && l.contains("\"user\"")).unwrap();
    assert!(line.contains("\"quote_set\":\"qb\""), "{line}");
}

/// Card A's last turn was sent from the app with a quote, and B's file starts with its
/// copy. After the merge that turn keeps its quote card and its duration, once; card B's
/// run folder stays, handed over, and its images are reachable from the merged log.
#[tokio::test]
async fn a_quoted_turn_copied_into_card_b_keeps_its_card_and_duration() {
    let env = Env::new().await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    env.write(&a.id, &a.open);
    env.insert_run("r1", "p1", &a.id).await;
    assert!(updated(env.sync(&a.id).await, "r1"));
    // The app's line of the prompt: its quote set and the app's time; then its duration.
    let mut carried: String = env
        .log("r1")
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if v["type"] == "user" && v["message"]["content"] == "prompt 1" {
                v["quote_set"] = json!("qa");
                v["at"] = json!(1_000);
            }
            format!("{v}\n")
        })
        .collect();
    carried.push_str(&format!("{}\n", crate::runs::turn_marks::turn_end(5_200, Some(4_200))));
    fs::write(env.log_path("r1"), &carried).unwrap();
    env.write(&b.id, &b.open);
    let SyncOutcome::Imported(rb) = env.sync(&b.id).await else { panic!("B is a card of its own") };
    let root = crate::data_root::get();
    let b_dir = root.run_dir(&env.cwd, &rb);
    for file in ["mcp-results/r.txt", "images/0123456789abcdef.png"] {
        fs::create_dir_all(b_dir.join(file).parent().unwrap()).unwrap();
        fs::write(b_dir.join(file), "x").unwrap();
    }

    env.write(&a.id, &closed(&a, &b));
    assert!(updated(env.sync(&a.id).await, "r1"));
    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))]);
    let log = env.log("r1");
    once_in_order(&log, &["prompt 1", "answer 1", "prompt 2", "answer 2"]);
    let line = log.lines().find(|l| l.contains("prompt 1")).unwrap();
    assert!(line.contains("\"quote_set\":\"qa\""), "{line}");
    assert_eq!(log.matches("\"duration_ms\":4200").count(), 1, "{log}");
    assert!(b_dir.join("mcp-results/r.txt").is_file());
    assert_eq!(session_merge::merged_owner(&b_dir).as_deref(), Some("r1"));
    assert!(root.run_dir(&env.cwd, "r1").join("images/0123456789abcdef.png").is_file());
}

/// Another writer (a watcher sync, the usage tally) commits while the merge's transaction
/// waits to write: the merge waits for it and still happens in this pass, instead of
/// failing on a stale read ("database is locked") until the next app start.
#[tokio::test]
async fn a_write_committed_during_the_merge_does_not_stop_it() {
    use sqlx::Connection;
    let env = Env::open(true).await;
    let a = session(&env.cwd, 1, None);
    let b = session(&env.cwd, 2, Some(&a));
    let rb = two_cards(&env, &a, &b).await;
    env.write(&a.id, &closed(&a, &b));

    let file = sqlx::sqlite::SqliteConnectOptions::new().filename(env.root.join("data.db"));
    let mut other = sqlx::SqliteConnection::connect_with(&file).await.unwrap();
    sqlx::query("BEGIN IMMEDIATE").execute(&mut other).await.unwrap();
    sqlx::query("INSERT INTO deleted_sessions (project_id, session_id, engine, deleted_at) VALUES ('p2', 'x', 'claude', 'c')")
        .execute(&mut other)
        .await
        .unwrap();
    let commit = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        sqlx::query("COMMIT").execute(&mut other).await.unwrap();
    };
    let (outcome, ()) = tokio::join!(env.sync(&a.id), commit);
    other.close().await.unwrap();

    assert_eq!(env.runs().await, vec![("r1".to_string(), Some(b.id.clone()))], "card {rb} merged in this pass");
    assert!(updated(outcome, "r1"));
    once_in_order(&env.log("r1"), &["prompt 1", "answer 1", "prompt 2", "answer 2"]);
    env.db.close().await;
}
