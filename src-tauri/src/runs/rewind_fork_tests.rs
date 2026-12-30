//! Rewind on a fork (`runs::rewind_fork`): a cut in the part the fork copied,
//! or at its first own turn, forks the source session again at the cut; a cut
//! in the fork's later own turns, and every cut of a normal session, stays as it was.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::{preview, rewind, RewindOutcome};
use crate::data_root::test_support::TempTree;
use crate::db::Db;
use crate::runs::fork::{self, ForkStart};
use crate::runs::rewind_fork::resume_source;
use crate::runs::RunRegistry;

pub(super) struct Fixture {
    pub(super) db: Db,
    pub(super) registry: RunRegistry,
    dir: TempTree,
}

impl Fixture {
    pub(super) fn log(&self) -> PathBuf {
        crate::data_root::get().run_log(self.dir.path().to_str().unwrap(), "r1")
    }

    pub(super) fn text(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap()
    }

    pub(super) fn lines(&self) -> Vec<String> {
        self.text().lines().map(str::to_string).collect()
    }

    pub(super) fn append(&self, records: &[Value]) {
        std::fs::write(self.log(), format!("{}{}", self.text(), log_of(records))).unwrap();
    }

    pub(super) async fn set_session(&self, session: Option<&str>) {
        sqlx::query("UPDATE runs SET session_id = ? WHERE id = 'r1'").bind(session).execute(&self.db).await.unwrap();
    }

    /// `session_id`, `transcript_path`, `transcript_synced_size` of `r1`.
    pub(super) async fn row(&self) -> (Option<String>, Option<String>, Option<i64>) {
        sqlx::query_as("SELECT session_id, transcript_path, transcript_synced_size FROM runs WHERE id = 'r1'")
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    pub(super) async fn tombstones(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT session_id FROM deleted_sessions ORDER BY session_id").fetch_all(&self.db).await.unwrap()
    }

    pub(super) async fn chain_rows(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM run_transcript_chain").fetch_one(&self.db).await.unwrap()
    }

    pub(super) async fn confirm(&self, turn: i64) -> Result<RewindOutcome, String> {
        let p = preview(&self.db, &self.registry, "r1", turn).await?;
        rewind(&self.db, &self.registry, "r1", turn, &p.fingerprint).await
    }

    /// Confirm a rewind to `turn` of `before` (the log text then): the log keeps
    /// what preceded that turn's prompt, plus the one record returned.
    pub(super) async fn rewound(&self, before: &str, turn: i64) -> Value {
        self.confirm(turn).await.unwrap_or_else(|e| panic!("turn {turn}: {e}"));
        let kept = &before[..offset(before, turn)];
        let text = self.text();
        assert!(text.starts_with(kept), "{text}");
        let rest: Vec<&str> = text[kept.len()..].lines().collect();
        assert_eq!(rest.len(), 1, "one record after the cut: {text}");
        serde_json::from_str(rest[0]).unwrap()
    }
}

pub(super) fn prompt(turn: i64) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": format!("p{turn}") }, "turn": turn,
            "quote_set": format!("set-{turn}") })
}

pub(super) fn init(session: &str) -> Value {
    json!({ "type": "system", "subtype": "init", "session_id": session })
}

pub(super) fn assistant(uuid: &str, session: &str) -> Value {
    json!({ "type": "assistant", "uuid": uuid, "session_id": session, "parent_tool_use_id": null,
            "message": { "content": [{ "type": "text", "text": "ok" }] } })
}

/// A `_puppeteer_fork` record as `fork::write_log` writes it.
pub(super) fn record(start: ForkStart) -> Value {
    let mut v = serde_json::to_value(start).unwrap();
    v["type"] = json!(fork::MARKER);
    v["from_run"] = json!("src");
    v
}

pub(super) fn claude_start(session: &str, resume_at: &str) -> ForkStart {
    ForkStart {
        session_id: Some(session.into()),
        transcript_path: Some(format!("/t/{session}.jsonl")),
        resume_at: Some(resume_at.into()),
        keep_turns: None,
    }
}

/// Claude turn `t` in `session`, its answer `<tag><t>`.
pub(super) fn claude_turn(t: i64, session: &str, tag: &str) -> Vec<Value> {
    vec![prompt(t), init(session), assistant(&format!("{tag}{t}"), session)]
}

/// Codex turn `t` on thread `session`.
pub(super) fn codex_turn(t: i64, session: &str) -> Vec<Value> {
    vec![prompt(t), init(session), json!({ "type": "result" })]
}

pub(super) fn log_of(records: &[Value]) -> String {
    records.iter().map(|r| format!("{r}\n")).collect()
}

/// Byte offset of turn `t`'s prompt line.
pub(super) fn offset(text: &str, t: i64) -> usize {
    text.find(&prompt(t).to_string()).unwrap_or_else(|| panic!("no prompt {t}"))
}

/// A Claude fork: turns 1–3 copied from S, its record, own turns 4–5 in F.
pub(super) fn claude_fork_log() -> String {
    let mut r: Vec<Value> = (1..=3).flat_map(|t| claude_turn(t, "S", "sa")).collect();
    r.push(record(claude_start("S", "sa3")));
    r.extend((4..=5).flat_map(|t| claude_turn(t, "F", "fa")));
    log_of(&r)
}

/// A Codex fork: turns 1–3 copied from thread S, its record, own turns 4–5 on F.
fn codex_fork_log() -> String {
    let mut r: Vec<Value> = (1..=3).flat_map(|t| codex_turn(t, "S")).collect();
    r.push(record(ForkStart {
        session_id: Some("S".into()),
        transcript_path: Some("/t/S.jsonl".into()),
        resume_at: None,
        keep_turns: Some(3),
    }));
    r.extend((4..=5).flat_map(|t| codex_turn(t, "F")));
    log_of(&r)
}

/// Stopped run `r1` holding `log_text`. With a session, it has its own transcript
/// `/t/<session>.jsonl` and one earlier file (session F0) in its chain.
pub(super) async fn fixture(engine: &str, session: Option<&str>, log_text: &str) -> Fixture {
    let dir = TempTree::new("rewind-fork");
    std::fs::create_dir_all(dir.path()).unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    crate::commands::settings::set_setting(&db, "feature.sessions.rewind", "true").await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', ?, 'c')")
        .bind(dir.path().to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at)
         VALUES ('r1', 'p1', 'session', 'done', ?, ?, ?, ?, 'c')",
    )
    .bind(engine)
    .bind(session)
    .bind(session.map(|s| format!("/t/{s}.jsonl")))
    .bind(session.map(|_| 10i64))
    .execute(&db)
    .await
    .unwrap();
    if session.is_some() {
        sqlx::query("INSERT INTO run_transcript_chain (run_id, seq, session_id, transcript_path, added_at) VALUES ('r1', 0, 'F0', '/t/F0.jsonl', 'c')")
            .execute(&db)
            .await
            .unwrap();
    }
    let f = Fixture { db, registry: RunRegistry::default(), dir };
    std::fs::create_dir_all(f.log().parent().unwrap()).unwrap();
    std::fs::write(f.log(), log_text).unwrap();
    f
}

pub(super) fn kind_of(v: &Value) -> &str {
    v["type"].as_str().unwrap_or_default()
}

pub(super) fn fork_records(lines: &[String]) -> usize {
    lines.iter().filter(|l| l.contains(&format!("\"{}\"", fork::MARKER))).count()
}

pub(super) fn start_of(v: &Value) -> ForkStart {
    serde_json::from_value(v.clone()).unwrap()
}

#[tokio::test]
async fn a_copied_turn_reforks_the_source_and_the_run_leaves_its_own_session() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason, p.fresh), (true, None, false));
    let v = f.rewound(&text, 2).await;
    assert_eq!(kind_of(&v), fork::MARKER);
    let expected = fork::analyze(text.as_bytes(), "claude", Some("S"), Some(offset(&text, 1) as u64)).unwrap().unwrap().start;
    assert_eq!(expected.resume_at.as_deref(), Some("sa1"));
    assert_eq!(start_of(&v), ForkStart { transcript_path: Some("/t/S.jsonl".into()), ..expected });
    assert_eq!(f.row().await, (None, None, None));
    assert_eq!(f.tombstones().await, ["F", "F0"]);
    assert_eq!(f.chain_rows().await, 0);
}

#[tokio::test]
async fn the_next_resume_forks_the_source_from_its_transcript() {
    // A Rewind marker still pending in the kept part (no engine start after it).
    let mut r = claude_turn(1, "S", "sa");
    r.push(json!({ "type": crate::runs::rewind::MARKER, "session_id": "S", "fresh": false, "resume_at": "sa0", "drop_turns": 1 }));
    r.extend((2..=3).flat_map(|t| claude_turn(t, "S", "sa")));
    r.push(record(claude_start("S", "sa3")));
    r.extend((4..=5).flat_map(|t| claude_turn(t, "F", "fa")));
    let text = log_of(&r);
    let f = fixture("claude", Some("F"), &text).await;
    let v = f.rewound(&text, 2).await;
    let lines = f.lines();
    let start = fork::pending(&lines).expect("the re-fork is pending");
    assert_eq!(start, start_of(&v));
    assert!(!fork::rewound_after(&lines), "the older Rewind marker does not win over the re-fork");
    let (session, transcript) = (Some("S".to_string()), Some("/t/S.jsonl".to_string()));
    let (row_session, row_transcript, _) = f.row().await;
    assert_eq!(resume_source(row_session, row_transcript, Some(&start)), (session.clone(), transcript.clone()));
    // A warm process closing late wrote the fork's own pair back: the record still wins.
    let own = (Some("F".to_string()), Some("/t/F.jsonl".to_string()));
    assert_eq!(resume_source(own.0.clone(), own.1.clone(), Some(&start)), (session, transcript));
    assert_eq!(resume_source(own.0.clone(), own.1.clone(), Some(&ForkStart::default())), own);
    let transcript = log_of(&[assistant("sa1", "S")]);
    assert_eq!(
        fork::resume_env("claude", &start, Some(transcript.as_bytes())),
        Some(vec![("PUPPETEER_FORK_SESSION", "1".to_string()), ("PUPPETEER_RESUME_AT", "sa1".to_string())])
    );
}

#[tokio::test]
async fn the_first_own_turn_reforks_through_the_last_copied_turn() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 4).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, false));
    let v = f.rewound(&text, 4).await;
    assert_eq!(kind_of(&v), fork::MARKER, "{v}");
    assert_eq!(start_of(&v), claude_start("S", "sa3"));
}

#[tokio::test]
async fn a_reforked_run_rewinds_in_its_new_session_and_reforks_again() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    f.rewound(&text, 3).await;
    f.append(&[claude_turn(6, "F2", "g"), claude_turn(7, "F2", "g")].concat());
    f.set_session(Some("F2")).await;
    let before = f.text();
    let v = f.rewound(&before, 7).await;
    assert_eq!(kind_of(&v), crate::runs::rewind::MARKER);
    assert_eq!((v["session_id"].as_str(), v["resume_at"].as_str()), (Some("F2"), Some("g6")));
    assert_eq!(fork_records(&f.lines()), 1, "no new fork record");
    let before = f.text();
    let v = f.rewound(&before, 2).await;
    assert_eq!(start_of(&v), claude_start("S", "sa1"));
}

#[tokio::test]
async fn a_pending_fork_is_replaced_by_one_pending_refork() {
    let mut r: Vec<Value> = (1..=3).flat_map(|t| claude_turn(t, "S", "sa")).collect();
    r.push(record(claude_start("S", "sa3")));
    let text = log_of(&r);
    let f = fixture("claude", None, &text).await;
    f.rewound(&text, 2).await;
    let lines = f.lines();
    assert_eq!(fork_records(&lines), 1);
    assert_eq!(fork::pending(&lines), Some(claude_start("S", "sa1")));
    assert_eq!(f.row().await, (None, None, None));
}

#[tokio::test]
async fn turn_one_of_a_fork_starts_a_new_session() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 1).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason, p.fresh), (true, None, true));
    let v = f.rewound(&text, 1).await;
    assert_eq!(kind_of(&v), fork::MARKER, "{v}");
    let start = start_of(&v);
    assert_eq!(start, ForkStart::default());
    assert_eq!(resume_source(None, None, Some(&start)), (None, None));
    assert_eq!(fork::resume_env("claude", &start, None), None);
}

/// G turns 1–2, the fork record to G, P turns 3–4, the fork record to P, F turn 5.
pub(super) fn fork_of_a_fork_log() -> String {
    let mut r: Vec<Value> = (1..=2).flat_map(|t| claude_turn(t, "G", "ga")).collect();
    r.push(record(claude_start("G", "ga2")));
    r.extend((3..=4).flat_map(|t| claude_turn(t, "P", "pa")));
    r.push(record(claude_start("P", "pa4")));
    r.extend(claude_turn(5, "F", "fa"));
    log_of(&r)
}

#[tokio::test]
async fn a_cut_in_the_grand_parents_part_reforks_the_grand_parent() {
    let text = fork_of_a_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason, p.fresh), (true, None, false));
    assert_eq!(start_of(&f.rewound(&text, 2).await), claude_start("G", "ga1"));

    let f = fixture("claude", Some("F"), &text).await;
    assert_eq!(start_of(&f.rewound(&text, 4).await), claude_start("P", "pa3"));
}

#[test]
fn a_source_transcript_gone_or_compacted_past_the_cut_starts_a_new_session() {
    let start = claude_start("S", "sa1");
    assert_eq!(fork::resume_env("claude", &start, None), None);
    let compacted = log_of(&[
        assistant("sa1", "S"),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "cb" }),
        assistant("sa2", "S"),
    ]);
    assert_eq!(fork::resume_env("claude", &start, Some(compacted.as_bytes())), None);
}

#[tokio::test]
async fn a_fork_that_started_fresh_rewinds_its_copied_part_to_a_new_session() {
    let mut r: Vec<Value> = (1..=3).flat_map(|t| claude_turn(t, "S", "sa")).collect();
    r.push(record(ForkStart::default()));
    r.extend((4..=5).flat_map(|t| claude_turn(t, "F", "fa")));
    let text = log_of(&r);
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason, p.fresh), (true, None, true));
    assert_eq!(start_of(&f.rewound(&text, 2).await), ForkStart::default());
}

#[tokio::test]
async fn the_preview_says_when_a_new_session_drops_kept_history() {
    // The new session began with turn 2: going back before it keeps turn 1 on screen only.
    let changed = log_of(&[prompt(1), init("old"), assistant("a1", "old"), prompt(2), init("new"), assistant("a2", "new")]);
    let f = fixture("claude", Some("new"), &changed).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, true));
    // Turn 1 of a normal session: nothing kept, nothing lost.
    let f = fixture("claude", Some("s1"), &log_of(&[claude_turn(1, "s1", "a"), claude_turn(2, "s1", "a")].concat())).await;
    let p = preview(&f.db, &f.registry, "r1", 1).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, false));
}

#[tokio::test]
async fn a_codex_fork_keeps_the_copied_turns_before_the_cut() {
    let text = codex_fork_log();
    let f = fixture("codex", Some("F"), &text).await;
    let v = f.rewound(&text, 3).await;
    assert_eq!(kind_of(&v), fork::MARKER, "{v}");
    let expected = ForkStart { session_id: Some("S".into()), transcript_path: Some("/t/S.jsonl".into()), resume_at: None, keep_turns: Some(2) };
    assert_eq!(start_of(&v), expected);

    let f = fixture("codex", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 4).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, false));
    assert_eq!(start_of(&f.rewound(&text, 4).await), ForkStart { keep_turns: Some(3), ..expected });
}

#[tokio::test]
async fn a_later_own_turn_rewinds_in_the_forks_session_as_before() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let v = f.rewound(&text, 5).await;
    assert_eq!(kind_of(&v), crate::runs::rewind::MARKER);
    assert_eq!((v["session_id"].as_str(), v["resume_at"].as_str(), v["fresh"].as_bool()), (Some("F"), Some("fa4"), Some(false)));
    assert_eq!(fork_records(&f.lines()), 1);
    assert_eq!(f.row().await.0.as_deref(), Some("F"));
    assert!(f.tombstones().await.is_empty());

    let text = codex_fork_log();
    let f = fixture("codex", Some("F"), &text).await;
    let v = f.rewound(&text, 5).await;
    assert_eq!(kind_of(&v), crate::runs::rewind::MARKER);
    assert_eq!((v["session_id"].as_str(), v["drop_turns"].as_u64(), v["fresh"].as_bool()), (Some("F"), Some(1), Some(false)));
}

#[tokio::test]
async fn a_normal_session_changed_after_the_cut_is_still_refused() {
    let text = log_of(&[prompt(1), init("old"), assistant("a1", "old"), prompt(2), init("new"), assistant("a2", "new")]);
    let f = fixture("claude", Some("new"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 1).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason), (false, Some("session_changed")));
    let e = rewind(&f.db, &f.registry, "r1", 1, &p.fingerprint).await.err().unwrap_or_default();
    assert!(e.starts_with("cannot_rewind"), "{e}");
    assert_eq!(f.text(), text);
}

#[tokio::test]
async fn a_prompt_appended_after_a_refork_preview_is_refused() {
    let f = fixture("claude", Some("F"), &claude_fork_log()).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    f.append(&[prompt(6)]);
    let appended = f.text();
    assert_eq!(rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err().as_deref(), Some("log_changed"));
    assert_eq!(f.text(), appended);
    assert_eq!(f.row().await.0.as_deref(), Some("F"));
}

#[tokio::test]
async fn a_running_fork_is_not_reforked() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    let _resuming = crate::runs::claim::take(&f.registry, "r1").await.unwrap();
    assert_eq!(rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err().as_deref(), Some("run_active"));
    assert_eq!(f.text(), text);
    assert_eq!(f.row().await.0.as_deref(), Some("F"));
}

#[tokio::test]
async fn a_refork_drops_the_bookmarks_and_quotes_of_the_cut_turns() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let q = crate::runs::quotes::QuoteInput { kind: "text".into(), excerpt: "x".into(), ..Default::default() };
    for t in 1..=5 {
        crate::runs::bookmarks::add(&f.db, "r1", offset(&text, t) as i64, "question", "b").await.unwrap();
        crate::runs::quotes::save(&f.db, "r1", &format!("set-{t}"), vec![q.clone()]).await.unwrap();
    }
    f.rewound(&text, 2).await;
    let marks: Vec<i64> = crate::runs::bookmarks::of_run(&f.db, "r1").await.unwrap().into_iter().map(|b| b.log_offset).collect();
    assert_eq!(marks, [offset(&text, 1) as i64]);
    let sets: Vec<String> = crate::runs::quotes::of_run(&f.db, "r1").await.unwrap().into_iter().map(|q| q.quote_set).collect();
    assert_eq!(sets, ["set-1"]);
    // The re-fork carries the source: its totals go on from a figure the run cannot know.
    let base = crate::runs::model_usage::load_baseline(&f.db, "r1").await.expect("a baseline");
    assert_eq!(base, crate::runs::model_usage::Baseline::unknown());

    // Turn 1 carries nothing: a new session's totals start at zero.
    let f = fixture("claude", Some("F"), &text).await;
    f.rewound(&text, 1).await;
    let base = crate::runs::model_usage::load_baseline(&f.db, "r1").await.expect("a baseline");
    assert_eq!(base, crate::runs::model_usage::Baseline::fresh());
}

#[tokio::test]
async fn a_side_chat_is_not_reforked() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    sqlx::query("UPDATE runs SET side_of_run_id = 'src', side_from = 0 WHERE id = 'r1'").execute(&f.db).await.unwrap();
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason), (false, Some("session_changed")));
    let e = rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err().unwrap_or_default();
    assert!(e.starts_with("cannot_rewind"), "{e}");
    assert_eq!(f.text(), text);
    assert_eq!(f.row().await.0.as_deref(), Some("F"));
}
