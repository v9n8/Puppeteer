//! Fork of a CLI-synced session (RT-55), against a DB, a project folder and a
//! Claude transcript store in a temp dir — never `~/.claude` or the app's data.
//! Transcripts follow the shape the Claude CLI writes (anonymised).

use super::*;
use crate::commands::sessions::{encode_project_dir, upsert_claude_session_in};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use uuid::Uuid;

const SID: &str = "4c00cde2-0000-4000-8000-000000000001";
const NEXT: &str = "1b8158d0-0000-4000-8000-000000000002";

// ── transcript lines ──

fn ts(turn: u32, sec: u32) -> String {
    format!("2026-12-23T02:{turn:02}:{sec:02}.000Z")
}

fn ms(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).unwrap().timestamp_millis()
}

fn line(v: Value) -> String {
    format!("{v}\n")
}

fn question(n: u32) -> String {
    format!("question number {n}")
}

fn prompt(cwd: &str, n: u32) -> String {
    line(json!({ "type": "user", "cwd": cwd, "sessionId": SID, "uuid": format!("p{n}"), "parentUuid": format!("a{}", n - 1),
                 "isSidechain": false, "timestamp": ts(n, 0), "message": { "role": "user", "content": question(n) } }))
}

fn answer(cwd: &str, n: u32) -> String {
    line(json!({ "type": "assistant", "cwd": cwd, "sessionId": SID, "uuid": format!("a{n}"), "parentUuid": format!("p{n}"),
                 "isSidechain": false, "timestamp": ts(n, 2),
                 "message": { "role": "assistant", "model": "claude-x", "content": [{ "type": "text", "text": format!("answer number {n}") }] } }))
}

/// A whole turn: prompt, answer, a sub-agent's entry, the turn's end.
fn turn(cwd: &str, n: u32) -> String {
    let sub = json!({ "type": "assistant", "cwd": cwd, "sessionId": SID, "uuid": format!("s{n}"), "isSidechain": true, "timestamp": ts(n, 3),
                      "message": { "role": "assistant", "content": [{ "type": "text", "text": "sub" }] } });
    let end = json!({ "type": "system", "subtype": "turn_duration", "durationMs": 3000, "isSidechain": false, "cwd": cwd,
                      "uuid": format!("d{n}"), "timestamp": ts(n, 4) });
    format!("{}{}{}{}", prompt(cwd, n), answer(cwd, n), line(sub), line(end))
}

/// A turn as a CLI that writes no `turn_duration` leaves it: the answer's `stop_reason` tells it ended.
fn unmarked(cwd: &str, n: u32, stop: &str) -> String {
    let mut a: Value = serde_json::from_str(&answer(cwd, n)).unwrap();
    a["message"]["stop_reason"] = json!(stop);
    format!("{}{}", prompt(cwd, n), line(a))
}

fn meta(kind: &str) -> String {
    line(json!({ "type": kind, "sessionId": SID }))
}

fn continued_in(next: &str) -> String {
    line(json!({ "type": "continued-in", "timestamp": ts(9, 0), "sessionId": SID, "continuedInSessionId": next }))
}

// ── a project with a Claude store ──

struct Fx {
    root: PathBuf,
    cwd: String,
    /// The Claude config dir standing for `~/.claude`.
    claude: PathBuf,
    transcript: PathBuf,
    db: Db,
    registry: RunRegistry,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fx {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-fork-mirrored-{}", Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        let claude = root.join("claude");
        let store = claude.join("projects").join(encode_project_dir(&cwd));
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir_all(&store).unwrap();
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        let transcript = store.join(format!("{SID}.jsonl"));
        Fx { root, cwd, claude, transcript, db, registry: RunRegistry::default() }
    }

    fn dirs(&self) -> Vec<PathBuf> {
        vec![self.transcript.parent().unwrap().to_path_buf()]
    }

    fn append(&self, text: &str) {
        use std::io::Write;
        let mut f = OpenOptions::new().create(true).append(true).open(&self.transcript).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    /// What the transcript watcher does.
    async fn sync(&self) -> SyncOutcome {
        upsert_claude_session_in(&self.db, "p1", "p", &self.cwd, &self.cwd, SID, &self.dirs(), Some(&self.transcript), true)
            .await
            .unwrap()
    }

    /// The CLI session with `turns` finished turns, imported as a synced card.
    async fn card(&self, turns: u32) -> String {
        self.append(&(1..=turns).map(|n| turn(&self.cwd, n)).collect::<String>());
        let SyncOutcome::Imported(id) = self.sync().await else { panic!("not imported") };
        let mirrored: i64 = sqlx::query_scalar("SELECT mirrored FROM runs WHERE id = ?").bind(&id).fetch_one(&self.db).await.unwrap();
        assert_eq!(mirrored, 1);
        id
    }

    async fn fork(&self, id: &str, at: Option<u64>) -> Result<ForkOutcome, ForkRefusal> {
        fork_any_in(&self.db, &self.registry, id, at, Some(self.dirs())).await
    }

    fn log(&self, id: &str) -> String {
        fs::read_to_string(log_path(&self.cwd, id)).unwrap()
    }

    fn runs_dir(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(crate::data_root::get().runs_dir(&self.cwd))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    async fn run_count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(&self.db).await.unwrap()
    }
}

/// The record a fork's first resume applies.
fn pending_of(log: &str) -> ForkStart {
    let lines: Vec<String> = log.lines().map(str::to_string).collect();
    super::super::fork::pending(&lines).expect("a pending fork record")
}

/// Byte offset of the prompt record that holds `text` in a log.
fn prompt_in(log: &str, text: &str) -> u64 {
    let mut offset = 0;
    for l in log.split_inclusive('\n') {
        if l.contains(&format!("\"content\":\"{text}\"")) {
            return offset;
        }
        offset += l.len() as u64;
    }
    panic!("no prompt {text}")
}

/// Size, mtime and SHA-256 of a file.
fn fingerprint(path: &Path) -> (u64, std::time::SystemTime, Vec<u8>) {
    let meta = fs::metadata(path).unwrap();
    (meta.len(), meta.modified().unwrap(), Sha256::digest(fs::read(path).unwrap()).to_vec())
}

// ── pure helpers ──

fn log_of(records: &[Value]) -> String {
    records.iter().map(|r| line(r.clone())).collect()
}

fn log_prompt(text: &str, at: i64) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text }, "at": at })
}

fn log_answer(text: &str) -> Value {
    json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] } })
}

fn synced_end(at: i64) -> Value {
    crate::runs::turn_marks::turn_end(at, Some(3000))
}

#[test]
fn a_synced_end_mark_finishes_a_turn_and_the_drain_mark_alone_does_not() {
    let log = log_of(&[log_prompt("one", 1), log_answer("a"), synced_end(2), log_prompt("two", 3), log_answer("b")]);
    let (done, end) = crate::runs::side_chat::completed_through(log.as_bytes()).unwrap();
    assert_eq!((done, end), (Some(0), log.len() as u64));
    // The drain writes its mark (no duration) after a `result`: the mark alone closes nothing.
    let drain = log_of(&[log_prompt("one", 1), log_answer("a"), crate::runs::turn_marks::turn_end(2, None)]);
    assert_eq!(crate::runs::side_chat::completed_through(drain.as_bytes()).unwrap().0, None);
}

#[test]
fn a_synced_fork_ends_at_a_finished_turn() {
    let log = log_of(&[
        log_prompt("one", 1),
        log_answer("a"),
        synced_end(2),
        log_prompt("two", 3),
        log_answer("b"),
        synced_end(4),
        log_prompt("three", 5),
        log_answer("partial"),
    ]);
    let at = |t: &str| prompt_in(&log, t);
    let point = |log: &str, chosen, from| fork_point(std::io::Cursor::new(log.as_bytes()), chosen, from);
    let end = log.len() as u64;
    assert_eq!(point(&log, None, SyncedFrom::Claude), Ok((Some(at("two")), end)), "the last finished turn");
    assert_eq!(point(&log, Some(at("one")), SyncedFrom::Claude), Ok((Some(at("one")), end)), "a finished turn picked");
    assert_eq!(point(&log, Some(at("three")), SyncedFrom::Claude), Ok((Some(at("two")), end)), "an unfinished turn falls back");
    assert_eq!(point(&log, None, SyncedFrom::Other), Ok((Some(at("two")), end)));
    // The transcript is gone, so no CLI is in a turn: the whole log, as any fork.
    assert_eq!(point(&log, None, SyncedFrom::Gone), Ok((None, end)));
    assert_eq!(point(&log, Some(at("three")), SyncedFrom::Gone), Ok((Some(at("three")), end)));

    // No mark at all (a CLI that writes none): a Claude turn ended when its last answer stopped.
    let stopped = |reason: &str| json!({ "type": "assistant", "message": { "role": "assistant", "content": [], "stop_reason": reason } });
    let old = log_of(&[log_prompt("one", 1), stopped("tool_use"), stopped("end_turn"), log_prompt("two", 3), stopped("tool_use")]);
    let two = prompt_in(&old, "two");
    assert_eq!(point(&old, None, SyncedFrom::Claude), Ok((Some(0), old.len() as u64)), "the turn before the open one");
    assert_eq!(point(&old, Some(two), SyncedFrom::Claude).unwrap().0, Some(0));
    let done = format!("{old}{}", line(stopped("end_turn")));
    assert_eq!(point(&done, None, SyncedFrom::Claude).unwrap().0, None, "all of it");
    assert_eq!(point(&done, Some(two), SyncedFrom::Claude).unwrap().0, Some(two));
    let first = log_of(&[log_prompt("one", 1), stopped("tool_use")]);
    assert_eq!(point(&first, None, SyncedFrom::Claude), Err("not_started".to_string()), "nothing finished yet");
    // Another engine's log without a mark: as asked.
    assert_eq!(point(&old, None, SyncedFrom::Other).unwrap().0, None);
    assert_eq!(point(&old, Some(7), SyncedFrom::Other).unwrap().0, Some(7));
}

#[test]
fn a_whole_copy_carries_the_conversation_to_the_turn_its_log_ends_with() {
    let dir = std::env::temp_dir().join(format!("puppeteer-claude-start-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let (cwd, log, transcript) = ("/proj", dir.join("run.jsonl"), dir.join("t.jsonl"));
    let t1 = turn(cwd, 1);
    // The CLI is in turn 3 now.
    fs::write(&transcript, format!("{t1}{}{}{}", turn(cwd, 2), prompt(cwd, 3), answer(cwd, 3))).unwrap();
    // The sync measured the file with turn 1 only, then read it with turn 2 finished.
    let synced = Some(t1.len() as i64);
    let turn_of = |n: u32| [log_prompt(&question(n), ms(&ts(n, 0))), log_answer("a"), synced_end(ms(&ts(n, 4)))];
    fs::write(&log, log_of(&[turn_of(1), turn_of(2)].concat())).unwrap();
    let start = |transcript: &Path| claude_start(&log, None, Some(SID), transcript.to_str(), synced);
    assert_eq!(start(&transcript).resume_at.as_deref(), Some("a2"), "the line the last end mark was made from");

    // No end mark to go by: the measured size.
    fs::write(&log, log_of(&[log_prompt(&question(1), ms(&ts(1, 0))), log_answer("a")])).unwrap();
    assert_eq!(start(&transcript).resume_at.as_deref(), Some("a1"));
    // A transcript that cannot be read (here a folder): no conversation.
    assert_eq!(start(&dir), ForkStart::default());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_chosen_prompt_is_found_again_in_the_rebuilt_log() {
    let before = log_of(&[log_prompt("one", 1), log_answer("a"), log_prompt("two", 3), log_answer("b")]);
    let chosen = prompt_ordinal(before.as_bytes(), prompt_in(&before, "two")).unwrap().unwrap();
    assert_eq!(prompt_ordinal(before.as_bytes(), 1).unwrap(), None, "no prompt starts there");
    // Rebuilt: bytes moved, one more turn, a non-JSON line.
    let after = format!(
        "[stderr] x\n{}",
        log_of(&[log_prompt("one", 1), log_answer("a."), log_prompt("two", 3), log_answer("b"), log_prompt("three", 5)])
    );
    assert_eq!(prompt_offset(after.as_bytes(), &chosen).unwrap(), Some(prompt_in(&after, "two")));
    // Another prompt at its place: not the one picked.
    let other = log_of(&[log_prompt("zero", 0), log_prompt("one", 1), log_prompt("two", 3)]);
    assert_eq!(prompt_offset(other.as_bytes(), &chosen).unwrap(), None);
    let retimed = log_of(&[log_prompt("one", 1), log_prompt("two", 4)]);
    assert_eq!(prompt_offset(retimed.as_bytes(), &chosen).unwrap(), None);
}

#[test]
fn the_conversation_resumes_at_the_entry_before_the_first_prompt_left_out() {
    let cwd = "/proj";
    let boundary = line(json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b1", "logicalParentUuid": "a1", "timestamp": ts(1, 30) }));
    // After a compact the chain goes on from the boundary, not from a1.
    let after = turn(cwd, 2).replace("\"a1\"", "\"b1\"");
    let t = format!("{}{}{}{}{}", turn(cwd, 1), boundary, after, prompt(cwd, 3), answer(cwd, 3));
    let t = t.as_bytes();
    // The sub-agent entry after a2 is not where the main conversation ends.
    assert_eq!(claude_resume_at(t, Some(ms(&ts(3, 0)))), Some("a2".to_string()));
    assert_eq!(claude_resume_at(t, None), Some("a3".to_string()), "the whole session");
    // Before the last compact: Claude cannot resume there.
    assert_eq!(claude_resume_at(t, Some(ms(&ts(2, 0)))), None);
    // No transcript line at that time.
    assert_eq!(claude_resume_at(t, Some(ms(&ts(7, 0)))), None);
}

#[test]
fn every_old_refusal_stays_a_bare_string_and_the_new_one_is_an_object() {
    let json = |r: &ForkRefusal| serde_json::to_string(r).unwrap();
    assert_eq!(json(&ForkRefusal::from("run_active".to_string())), r#""run_active""#);
    let elsewhere = |run_id: Option<&str>| {
        ForkRefusal::ContinuedElsewhere(ContinuedElsewhere {
            code: CONTINUED_ELSEWHERE,
            session_id: "B".into(),
            run_id: run_id.map(str::to_string),
        })
    };
    assert_eq!(json(&elsewhere(None)), r#"{"code":"continued_elsewhere","session_id":"B","run_id":null}"#);
    assert_eq!(json(&elsewhere(Some("r2"))), r#"{"code":"continued_elsewhere","session_id":"B","run_id":"r2"}"#);
}

// ── fork_any against a DB, a project and a transcript store ──

#[tokio::test]
async fn a_fork_has_the_turn_the_cli_finished_after_the_last_sync() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    fx.append(&turn(&fx.cwd, 2));

    let out = fx.fork(&id, None).await.unwrap();
    assert!(out.conversation);
    assert!(!out.run.mirrored);
    assert_eq!(out.run.forked_from_run_id.as_deref(), Some(id.as_str()));
    assert_eq!((out.run.session_id.as_deref(), out.run.status.as_str()), (None, "done"));
    let (mirrored, from): (i64, Option<String>) = sqlx::query_as("SELECT mirrored, forked_from_run_id FROM runs WHERE id = ?")
        .bind(&out.run.id)
        .fetch_one(&fx.db)
        .await
        .unwrap();
    assert_eq!((mirrored, from.as_deref()), (0, Some(id.as_str())));

    // The source was synced first; the fork holds all of it, turn 2 included.
    let (source, copy) = (fx.log(&id), fx.log(&out.run.id));
    assert!(source.contains(&question(2)));
    assert!(copy.starts_with(&source));
    let start = pending_of(&copy);
    assert_eq!(start.session_id.as_deref(), Some(SID));
    assert_eq!(start.transcript_path.as_deref(), fx.transcript.to_str());
    assert_eq!(start.resume_at.as_deref(), Some("a2"));
}

#[tokio::test]
async fn a_turn_the_cli_has_not_finished_stays_out_of_the_fork() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    // The CLI is in its second turn: a prompt and part of the answer, no end yet.
    fx.append(&format!("{}{}", prompt(&fx.cwd, 2), answer(&fx.cwd, 2)));

    let out = fx.fork(&id, None).await.unwrap();
    let (source, copy) = (fx.log(&id), fx.log(&out.run.id));
    let cut = prompt_in(&source, &question(2)) as usize;
    assert!(copy.starts_with(&source[..cut]));
    assert!(copy.contains(&question(1)) && !copy.contains(&question(2)));
    assert_eq!(pending_of(&copy).resume_at.as_deref(), Some("a1"));

    // Picking the unfinished turn gives the same cut.
    let picked = fx.fork(&id, Some(cut as u64)).await.unwrap();
    let copy = fx.log(&picked.run.id);
    assert!(copy.contains(&question(1)) && !copy.contains(&question(2)));
}

#[tokio::test]
async fn a_session_the_cli_continued_elsewhere_is_refused_and_nothing_is_made() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    fx.append(&format!("{}{}{}{}", meta("api-request-route"), meta("cost-state"), continued_in(NEXT), meta("cost-state")));
    let first = prompt_in(&fx.log(&id), &question(1));
    let (runs, files) = (fx.run_count().await, fx.runs_dir());

    let refusal = |run_id: Option<&str>| {
        Err(ForkRefusal::ContinuedElsewhere(ContinuedElsewhere {
            code: CONTINUED_ELSEWHERE,
            session_id: NEXT.into(),
            run_id: run_id.map(str::to_string),
        }))
    };
    assert_eq!(fx.fork(&id, None).await.map(|o| o.run.id), refusal(None));
    assert_eq!(fx.fork(&id, Some(first)).await.map(|o| o.run.id), refusal(None));
    assert_eq!((fx.run_count().await, fx.runs_dir()), (runs, files.clone()));

    // The app synced the newer session already: the refusal names its card.
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, created_at, mirrored)
         VALUES ('next', 'p1', 'session', 'done', 'claude', ?, 'c', 1)",
    )
    .bind(NEXT)
    .execute(&fx.db)
    .await
    .unwrap();
    assert_eq!(fx.fork(&id, None).await.map(|o| o.run.id), refusal(Some("next")));
    assert_eq!(fx.runs_dir(), files);

    // A pick the log no longer has, or no log at all: still told where the conversation went.
    assert_eq!(fx.fork(&id, Some(first + 1)).await.map(|o| o.run.id), refusal(Some("next")));
    fs::remove_file(log_path(&fx.cwd, &id)).unwrap();
    assert_eq!(fx.fork(&id, Some(first)).await.map(|o| o.run.id), refusal(Some("next")));
    assert_eq!(fx.run_count().await, runs + 1, "only the newer session's card");
}

#[tokio::test]
async fn the_source_transcript_is_never_written_by_the_fork_or_its_first_resume() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    let account = fx.root.join("account");
    sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('acc', 'work', ?, 'c')")
        .bind(account.to_str())
        .execute(&fx.db)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET claude_account_id = 'acc' WHERE id = ?").bind(&id).execute(&fx.db).await.unwrap();
    fx.append(&turn(&fx.cwd, 2));
    let before = fingerprint(&fx.transcript);

    let out = fx.fork(&id, None).await.unwrap();
    assert_eq!(fingerprint(&fx.transcript), before);
    let config: String =
        sqlx::query_scalar("SELECT a.config_dir FROM runs r JOIN claude_accounts a ON a.id = r.claude_account_id WHERE r.id = ?")
            .bind(&out.run.id)
            .fetch_one(&fx.db)
            .await
            .unwrap();
    assert_eq!(config, account.to_str().unwrap(), "the fork runs on the card's account");
    let start = pending_of(&fx.log(&out.run.id));
    let source = start.transcript_path.clone();
    assert_eq!(source.as_deref(), fx.transcript.to_str(), "the fork names the source transcript");

    // First resume, no account (`~/.claude`, here its stand-in): the source is the file resumed.
    let prepare = |config: PathBuf| {
        let (db, cwd, source) = (fx.db.clone(), fx.cwd.clone(), source.clone());
        async move {
            crate::commands::runs::mirror_claude_transcript_for_account(&db, &cwd, SID, source.as_deref(), config.to_str())
                .await
                .unwrap()
                .unwrap()
        }
    };
    let global = prepare(fx.claude.clone()).await;
    assert_eq!(global, fx.transcript);
    assert_eq!(fingerprint(&fx.transcript), before);

    // On its account: a new copy in that profile, which the fork can resume at.
    let copy = prepare(PathBuf::from(config)).await;
    assert_ne!(copy, fx.transcript);
    let copied = fs::read(&copy).unwrap();
    assert_eq!(copied, fs::read(&fx.transcript).unwrap());
    assert!(super::super::fork::resume_env("claude", &start, Some(&copied)).is_some());
    assert_eq!(fingerprint(&fx.transcript), before);
}

#[tokio::test]
async fn a_fork_adds_nothing_to_the_source_log() {
    let (forked, synced) = (Fx::new().await, Fx::new().await);
    let (a, b) = (forked.card(1).await, synced.card(1).await);
    forked.append(&turn(&forked.cwd, 2));
    synced.append(&turn(&synced.cwd, 2));

    forked.fork(&a, None).await.unwrap();
    assert!(matches!(synced.sync().await, SyncOutcome::Updated(_)));
    assert_eq!(forked.log(&a), synced.log(&b));
}

#[tokio::test]
async fn the_chosen_turn_is_kept_after_the_sync_rewrites_the_log() {
    let fx = Fx::new().await;
    let id = fx.card(3).await;
    let first = prompt_in(&fx.log(&id), &question(1));
    fx.append(&turn(&fx.cwd, 4));

    let out = fx.fork(&id, Some(first)).await.unwrap();
    let copy = fx.log(&out.run.id);
    assert!(copy.contains(&question(1)) && !copy.contains(&question(2)));
    assert_eq!(pending_of(&copy).resume_at.as_deref(), Some("a1"));

    // The prompt picked is no longer at its place: refused, not forked elsewhere.
    let extra = line(log_prompt("gone", 1));
    fs::write(log_path(&fx.cwd, &id), format!("{extra}{}", fx.log(&id))).unwrap();
    let stale = prompt_in(&fx.log(&id), &question(1));
    fx.append(&turn(&fx.cwd, 5));
    assert_eq!(fx.fork(&id, Some(stale)).await.map(|o| o.run.id), Err(ForkRefusal::from("fork_point_unknown".to_string())));
}

#[tokio::test]
async fn a_synced_codex_thread_still_forks() {
    let fx = Fx::new().await;
    let rollout = fx.root.join("rollout-thread-1.jsonl");
    let meta = json!({ "type": "session_meta", "payload": { "cwd": fx.cwd, "id": "thread-1", "model": "gpt-x" } });
    let user = json!({ "type": "event_msg", "payload": { "type": "user_message", "message": "Build me a thing" } });
    let reply = json!({ "type": "event_msg", "payload": { "type": "agent_message", "message": "Sure" } });
    fs::write(&rollout, format!("{meta}\n{user}\n{reply}\n")).unwrap();
    let imported =
        crate::commands::codex_sessions::upsert_codex_session_file(&fx.db, "p1", "p", &fx.cwd, Some(&fx.cwd), "thread-1", &rollout, true).await;
    let Ok(SyncOutcome::Imported(id)) = imported else { panic!("not imported") };

    let out = fx.fork(&id, None).await.unwrap();
    assert!(!out.run.mirrored && !out.conversation);
    assert_eq!(out.run.forked_from_run_id.as_deref(), Some(id.as_str()));
    let mirrored: i64 = sqlx::query_scalar("SELECT mirrored FROM runs WHERE id = ?").bind(&out.run.id).fetch_one(&fx.db).await.unwrap();
    assert_eq!(mirrored, 0);
    assert!(fx.log(&out.run.id).starts_with(&fx.log(&id)));
}

#[tokio::test]
async fn a_card_whose_transcript_is_gone_forks_its_log_without_the_conversation() {
    let fx = Fx::new().await;
    let id = fx.card(2).await;
    // The CLI stopped in a third turn, then the session was removed.
    fx.append(&format!("{}{}", prompt(&fx.cwd, 3), answer(&fx.cwd, 3)));
    assert!(matches!(fx.sync().await, SyncOutcome::Updated(_)));
    fs::remove_file(&fx.transcript).unwrap();

    let out = fx.fork(&id, None).await.unwrap();
    assert!(!out.conversation);
    let copy = fx.log(&out.run.id);
    assert!(copy.starts_with(&fx.log(&id)) && copy.contains(&question(3)), "the whole log, as any fork");
    assert_eq!(pending_of(&copy), ForkStart::default());
}

#[tokio::test]
async fn without_end_marks_a_claude_turn_ends_when_its_answer_stopped() {
    // The first turn is still being answered: nothing finished to fork, and nothing is made.
    let running = Fx::new().await;
    running.append(&unmarked(&running.cwd, 1, "tool_use"));
    let SyncOutcome::Imported(first) = running.sync().await else { panic!("not imported") };
    let (runs, files) = (running.run_count().await, running.runs_dir());
    assert_eq!(running.fork(&first, None).await.map(|o| o.run.id), Err(ForkRefusal::from("not_started".to_string())));
    assert_eq!((running.run_count().await, running.runs_dir()), (runs, files));

    let fx = Fx::new().await;
    fx.append(&unmarked(&fx.cwd, 1, "end_turn"));
    let SyncOutcome::Imported(id) = fx.sync().await else { panic!("not imported") };
    let whole = fx.fork(&id, None).await.unwrap();
    assert!(fx.log(&whole.run.id).starts_with(&fx.log(&id)));
    assert_eq!(pending_of(&fx.log(&whole.run.id)).resume_at.as_deref(), Some("a1"));

    fx.append(&unmarked(&fx.cwd, 2, "tool_use"));
    let out = fx.fork(&id, None).await.unwrap();
    let copy = fx.log(&out.run.id);
    assert!(copy.contains(&question(1)) && !copy.contains(&question(2)));
    assert_eq!(pending_of(&copy).resume_at.as_deref(), Some("a1"));
}

#[tokio::test]
async fn other_cards_keep_the_refusals_they_had() {
    let fx = Fx::new().await;
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, created_at, mirrored, deleted_at)
         VALUES ('app', 'p1', 'session', 'done', 'claude', 's-app', 'c', 0, 'd'),
                ('cli', 'p1', 'session', 'done', 'claude', 's-cli', 'c', 1, 'd'),
                ('sh', 'p1', 'session', 'done', 'shell', NULL, 'c', 1, NULL)",
    )
    .execute(&fx.db)
    .await
    .unwrap();
    let code = |c: &str| Err(ForkRefusal::Code(c.to_string()));
    assert_eq!(fx.fork("app", None).await.map(|o| o.run.id), code("run_trashed"));
    assert_eq!(fx.fork("cli", None).await.map(|o| o.run.id), code("run_trashed"));
    assert_eq!(fx.fork("sh", None).await.map(|o| o.run.id), code("engine"));
}

// ── side chat of a synced card ──

impl Fx {
    async fn side(&self, id: &str) -> Result<crate::runs::side_chat::SideChat, String> {
        crate::runs::side_chat::create_in(&self.db, &self.registry, id, Some(self.dirs())).await
    }
}

#[tokio::test]
async fn a_side_chat_of_a_synced_claude_card_carries_the_conversation() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    fx.append(&turn(&fx.cwd, 2));

    let side = fx.side(&id).await.unwrap();
    assert!(side.conversation);
    // The card was synced first; the copy holds all of it, turn 2 included.
    let (source, copy) = (fx.log(&id), fx.log(&side.id));
    assert!(source.contains(&question(2)));
    assert!(copy.starts_with(&source));
    let start = pending_of(&copy);
    assert_eq!(start.session_id.as_deref(), Some(SID));
    assert_eq!(start.transcript_path.as_deref(), fx.transcript.to_str());
    assert_eq!(start.resume_at.as_deref(), Some("a2"));

    let again = crate::runs::side_chat::list(&fx.db, &id).await.unwrap().pop().expect("the open side chat");
    assert_eq!(again.id, side.id);
    assert!(again.conversation);
    let side_of: Option<String> =
        sqlx::query_scalar("SELECT side_of_run_id FROM runs WHERE id = ?").bind(&side.id).fetch_one(&fx.db).await.unwrap();
    assert_eq!(side_of.as_deref(), Some(id.as_str()));
}

#[tokio::test]
async fn a_side_chat_leaves_out_the_turn_the_cli_has_not_finished() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    // The CLI is in its second turn: a prompt and part of the answer, no end yet.
    fx.append(&format!("{}{}", prompt(&fx.cwd, 2), answer(&fx.cwd, 2)));

    let side = fx.side(&id).await.unwrap();
    let (source, copy) = (fx.log(&id), fx.log(&side.id));
    let cut = prompt_in(&source, &question(2));
    assert!(copy.starts_with(&source[..cut as usize]));
    assert!(copy.contains(&question(1)) && !copy.contains(&question(2)));
    assert_eq!(pending_of(&copy).resume_at.as_deref(), Some("a1"));
    assert_eq!(side.from, cut);
}

#[tokio::test]
async fn a_side_chat_of_a_synced_log_without_end_marks_carries_the_conversation() {
    let fx = Fx::new().await;
    fx.append(&format!("{}{}", unmarked(&fx.cwd, 1, "end_turn"), unmarked(&fx.cwd, 2, "end_turn")));
    let SyncOutcome::Imported(id) = fx.sync().await else { panic!("not imported") };

    let side = fx.side(&id).await.unwrap();
    assert!(side.conversation);
    let copy = fx.log(&side.id);
    assert!(copy.starts_with(&fx.log(&id)));
    assert_eq!(pending_of(&copy).resume_at.as_deref(), Some("a2"));
}

#[tokio::test]
async fn a_side_chat_of_a_synced_card_continued_in_the_app_resumes_at_the_app_turn() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    // The app ran turn 2 and recorded the transcript baseline, so the sync keeps the
    // log: the synced CLI turn, then the app's own engine records.
    let app = log_of(&[
        log_prompt("app question", ms(&ts(2, 0))),
        json!({ "type": "system", "subtype": "init", "session_id": SID }),
        json!({ "type": "assistant", "uuid": "app2", "session_id": SID,
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "app answer" }] } }),
        json!({ "type": "result", "subtype": "success", "session_id": SID }),
    ]);
    let mut f = OpenOptions::new().append(true).open(log_path(&fx.cwd, &id)).unwrap();
    std::io::Write::write_all(&mut f, app.as_bytes()).unwrap();
    drop(f);

    let side = fx.side(&id).await.unwrap();
    assert!(side.conversation);
    let (source, copy) = (fx.log(&id), fx.log(&side.id));
    assert!(source.contains("app question"), "the sync kept the log");
    assert!(copy.starts_with(&source));
    let start = pending_of(&copy);
    assert_eq!(start.session_id.as_deref(), Some(SID));
    assert_eq!(start.resume_at.as_deref(), Some("app2"));
}

#[tokio::test]
async fn a_side_chat_of_a_session_the_cli_continued_elsewhere_is_refused() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    fx.append(&format!("{}{}", meta("api-request-route"), continued_in(NEXT)));
    let (runs, files) = (fx.run_count().await, fx.runs_dir());

    assert_eq!(fx.side(&id).await.map(|s| s.id), Err(CONTINUED_ELSEWHERE.to_string()));
    assert_eq!((fx.run_count().await, fx.runs_dir()), (runs, files));
    assert!(crate::runs::side_chat::list(&fx.db, &id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_side_chat_of_a_synced_codex_thread_is_synced_and_starts_a_new_thread() {
    let fx = Fx::new().await;
    let rollout = fx.root.join("rollout-thread-1.jsonl");
    let meta = json!({ "type": "session_meta", "payload": { "cwd": fx.cwd, "id": "thread-1", "model": "gpt-x" } });
    let user = json!({ "type": "event_msg", "payload": { "type": "user_message", "message": "Build me a thing" } });
    let reply = json!({ "type": "event_msg", "payload": { "type": "agent_message", "message": "Sure" } });
    fs::write(&rollout, format!("{meta}\n{user}\n{reply}\n")).unwrap();
    let imported =
        crate::commands::codex_sessions::upsert_codex_session_file(&fx.db, "p1", "p", &fx.cwd, Some(&fx.cwd), "thread-1", &rollout, true).await;
    let Ok(SyncOutcome::Imported(id)) = imported else { panic!("not imported") };
    // The CLI went on after the import.
    let more = json!({ "type": "event_msg", "payload": { "type": "user_message", "message": "And one more" } });
    let done = json!({ "type": "event_msg", "payload": { "type": "agent_message", "message": "Done" } });
    let mut f = OpenOptions::new().append(true).open(&rollout).unwrap();
    std::io::Write::write_all(&mut f, format!("{more}\n{done}\n").as_bytes()).unwrap();
    drop(f);

    let side = fx.side(&id).await.unwrap();
    // As Fork of a synced Codex card: the history comes along, the thread does not.
    assert!(!side.conversation);
    let source = fx.log(&id);
    assert!(source.contains("And one more"), "synced before the copy");
    assert!(fx.log(&side.id).starts_with(&source));
}

// ── Fork of a synced card continued in the app ──

impl Fx {
    /// The app ran turn 2 of card `id` and recorded the transcript baseline, so the
    /// sync keeps the log: the synced CLI turn, then the app's own engine records.
    fn continue_in_app(&self, id: &str) {
        let app = log_of(&[
            log_prompt("app question", ms(&ts(2, 0))),
            json!({ "type": "system", "subtype": "init", "session_id": SID }),
            json!({ "type": "assistant", "uuid": "app2", "session_id": SID,
                    "message": { "role": "assistant", "content": [{ "type": "text", "text": "app answer" }] } }),
            json!({ "type": "result", "subtype": "success", "session_id": SID }),
        ]);
        let mut f = OpenOptions::new().append(true).open(log_path(&self.cwd, id)).unwrap();
        std::io::Write::write_all(&mut f, app.as_bytes()).unwrap();
    }
}

#[tokio::test]
async fn a_fork_of_a_synced_card_continued_in_the_app_resumes_at_the_app_turn() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    fx.continue_in_app(&id);

    let out = fx.fork(&id, None).await.unwrap();
    assert!(out.conversation);
    let (source, copy) = (fx.log(&id), fx.log(&out.run.id));
    assert!(source.contains("app question"), "the sync kept the log");
    assert!(copy.starts_with(&source));
    let start = pending_of(&copy);
    assert_eq!(start.session_id.as_deref(), Some(SID));
    assert_eq!(start.transcript_path.as_deref(), fx.transcript.to_str());
    assert_eq!(start.resume_at.as_deref(), Some("app2"));
}

#[tokio::test]
async fn a_fork_at_the_cli_turn_before_the_app_turn_resumes_from_the_transcript() {
    let fx = Fx::new().await;
    let id = fx.card(1).await;
    fx.continue_in_app(&id);
    let first = prompt_in(&fx.log(&id), &question(1));

    let out = fx.fork(&id, Some(first)).await.unwrap();
    // The app's prompt is on no transcript line: the end mark of turn 1 tells where it ended.
    assert!(out.conversation);
    let (source, copy) = (fx.log(&id), fx.log(&out.run.id));
    assert!(copy.starts_with(&source[..prompt_in(&source, "app question") as usize]));
    assert!(copy.contains(&question(1)) && !copy.contains("app question"));
    let start = pending_of(&copy);
    assert_eq!(start.session_id.as_deref(), Some(SID));
    assert_eq!(start.resume_at.as_deref(), Some("a1"));
}

#[tokio::test]
async fn a_fork_at_a_turn_before_a_later_compact_carries_no_conversation() {
    let fx = Fx::new().await;
    let boundary = line(json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b1", "logicalParentUuid": "a1", "timestamp": ts(1, 30) }));
    // After a compact the chain goes on from the boundary, not from a1.
    fx.append(&format!("{}{}{}", turn(&fx.cwd, 1), boundary, turn(&fx.cwd, 2).replace("\"a1\"", "\"b1\"")));
    let SyncOutcome::Imported(id) = fx.sync().await else { panic!("not imported") };
    let first = prompt_in(&fx.log(&id), &question(1));

    let out = fx.fork(&id, Some(first)).await.unwrap();
    // a1 is before the last compact in the whole transcript: Claude cannot resume there,
    // even though turn 1's end mark ends before the compact.
    assert!(!out.conversation);
    let copy = fx.log(&out.run.id);
    assert!(copy.contains(&question(1)) && !copy.contains(&question(2)));
}

#[path = "fork_mirrored_codex_tests.rs"]
mod codex;
