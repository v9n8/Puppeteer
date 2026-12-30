//! Re-fork (`runs::rewind_fork`) when it fails part way, and on a fork whose
//! source was itself a fork: the run is re-forked fully or left as it was, and
//! a cut re-forks the session that holds the kept turn at any depth.

use serde_json::{json, Value};

use super::fork_tests::{
    assistant, claude_fork_log, claude_start, claude_turn, codex_turn, fixture, fork_of_a_fork_log, fork_records, init,
    kind_of, log_of, offset, prompt, record, start_of, Fixture,
};
use super::{preview, rewind};
use crate::runs::fork::{self, ForkStart};
use crate::runs::rewind_fork::resume_source;

/// Fail the re-fork's chain delete, as a database busy past its timeout would.
async fn fail_chain_delete(f: &Fixture) {
    sqlx::query("CREATE TRIGGER chain_busy BEFORE DELETE ON run_transcript_chain BEGIN SELECT RAISE(ABORT, 'chain busy'); END")
        .execute(&f.db)
        .await
        .unwrap();
}

async fn limit_resume_at(f: &Fixture) -> Option<String> {
    sqlx::query_scalar("SELECT limit_resume_at FROM runs WHERE id = 'r1'").fetch_one(&f.db).await.unwrap()
}

async fn bookmark_offsets(f: &Fixture) -> Vec<i64> {
    crate::runs::bookmarks::of_run(&f.db, "r1").await.unwrap().into_iter().map(|b| b.log_offset).collect()
}

async fn quote_sets(f: &Fixture) -> Vec<String> {
    crate::runs::quotes::of_run(&f.db, "r1").await.unwrap().into_iter().map(|q| q.quote_set).collect()
}

/// The run as the fixture made it: own session F, its transcript, one chain row.
async fn assert_untouched(f: &Fixture, text: &str) {
    assert_eq!(f.text(), text);
    assert_eq!(f.row().await, (Some("F".into()), Some("/t/F.jsonl".into()), Some(10)));
    assert_eq!(f.chain_rows().await, 1);
    assert!(f.tombstones().await.is_empty());
}

#[tokio::test]
async fn a_refork_whose_database_step_fails_changes_nothing_and_can_be_confirmed_again() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    crate::runs::bookmarks::add(&f.db, "r1", offset(&text, 3) as i64, "question", "b").await.unwrap();
    let q = crate::runs::quotes::QuoteInput { kind: "text".into(), excerpt: "x".into(), ..Default::default() };
    crate::runs::quotes::save(&f.db, "r1", "set-3", vec![q]).await.unwrap();
    sqlx::query("UPDATE runs SET limit_resume_at = '2099-01-01T00:00:00Z', limit_resume_mode = 'default' WHERE id = 'r1'")
        .execute(&f.db)
        .await
        .unwrap();
    let usage = [("opus".to_string(), crate::runs::model_usage::Usage { cost: 2.5, ..Default::default() })].into();
    let baseline = crate::runs::model_usage::Baseline { usage, carries_over: true };
    crate::runs::model_usage::reset_baseline(&f.db, "r1", &baseline).await.unwrap();
    fail_chain_delete(&f).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    let e = rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err();
    assert_eq!(e.as_deref(), Some("cannot_rewind: refork_failed"));
    assert_untouched(&f, &text).await;
    assert_eq!(bookmark_offsets(&f).await, [offset(&text, 3) as i64]);
    assert_eq!(quote_sets(&f).await, ["set-3"]);
    assert_eq!(crate::runs::model_usage::load_baseline(&f.db, "r1").await, Some(baseline));
    assert!(limit_resume_at(&f).await.is_some(), "the auto-sends stay armed");

    // Nothing to clean up: the same preview goes through once the database does.
    sqlx::query("DROP TRIGGER chain_busy").execute(&f.db).await.unwrap();
    rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.unwrap();
    let lines = f.lines();
    assert!(f.text().starts_with(&text[..offset(&text, 2)]));
    assert_eq!(start_of(&serde_json::from_str(lines.last().unwrap()).unwrap()), claude_start("S", "sa1"));
    assert_eq!(fork_records(&lines), 1);
    assert_eq!(f.row().await, (None, None, None));
    assert_eq!(f.tombstones().await, ["F", "F0"]);
    assert_eq!(f.chain_rows().await, 0);
    assert_eq!(limit_resume_at(&f).await, None);
}

#[tokio::test]
async fn a_refork_whose_log_cannot_be_written_changes_nothing() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    // A real open failure: the log's directory has no such subdirectory.
    let missing = f.log().with_file_name("missing").join("r1.log");
    let (off, start) = (offset(&text, 2) as u64, claude_start("S", "sa1"));
    let cut = move || crate::runs::rewind_fork::cut_log(&missing, off, &start, 2);
    let e = crate::runs::rewind_fork::refork(&f.db, "r1", "p1", "claude", Some("F"), cut).await.err().unwrap_or_default();
    assert!(e.starts_with("cannot_rewind"), "{e}");
    assert_untouched(&f, &text).await;
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_failed_refork_logs_the_run_and_the_error_only() {
    let text = claude_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    fail_chain_delete(&f).await;
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    // A second dispatcher keeps tracing-core from caching a callsite first hit on another thread as off.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    assert_eq!(f.confirm(2).await.err().as_deref(), Some("cannot_rewind: refork_failed"));
    let out = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let warns: Vec<&str> = out.lines().filter(|l| l.contains("run_refork_failed")).collect();
    assert_eq!(warns.len(), 1, "{out}");
    assert!(warns[0].contains("run_id=r1") && warns[0].contains("chain busy"), "{out}");
    for t in 1..=5 {
        assert!(!warns[0].contains(&format!("p{t}")), "no prompt text: {out}");
    }
}

/// G turns 1–2, fork record to G, P1 turns 3–4, fork record to P1, P2 turns
/// 5–6, fork record to P2, F turns 7–8.
fn three_level_log() -> String {
    let mut r: Vec<Value> = (1..=2).flat_map(|t| claude_turn(t, "G", "ga")).collect();
    r.push(record(claude_start("G", "ga2")));
    r.extend((3..=4).flat_map(|t| claude_turn(t, "P1", "pa")));
    r.push(record(claude_start("P1", "pa4")));
    r.extend((5..=6).flat_map(|t| claude_turn(t, "P2", "qa")));
    r.push(record(claude_start("P2", "qa6")));
    r.extend((7..=8).flat_map(|t| claude_turn(t, "F", "fa")));
    log_of(&r)
}

/// `grand_parent` (turns 1–2 and the record to it), P turns 3–4, `parent`'s
/// record, F turn 5.
fn chain_with(mut grand_parent: Vec<Value>, parent: ForkStart) -> String {
    grand_parent.extend((3..=4).flat_map(|t| claude_turn(t, "P", "pa")));
    grand_parent.push(record(parent));
    grand_parent.extend(claude_turn(5, "F", "fa"));
    log_of(&grand_parent)
}

#[tokio::test]
async fn a_cut_at_the_grand_parents_first_turn_keeps_it() {
    let text = fork_of_a_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, false));
    let v = f.rewound(&text, 2).await;
    assert_eq!(kind_of(&v), fork::MARKER, "{v}");
    let expected = fork::analyze(text.as_bytes(), "claude", Some("G"), Some(offset(&text, 1) as u64)).unwrap().unwrap().start;
    assert_eq!(start_of(&v), ForkStart { transcript_path: Some("/t/G.jsonl".into()), ..expected });
    assert_eq!(start_of(&v), claude_start("G", "ga1"));
    assert_eq!(fork_records(&f.lines()), 1);
}

#[tokio::test]
async fn the_parents_first_own_turn_reforks_the_grand_parent() {
    let text = fork_of_a_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 3).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, false));
    assert_eq!(start_of(&f.rewound(&text, 3).await), claude_start("G", "ga2"));
}

#[tokio::test]
async fn a_cut_in_the_parents_part_reforks_the_parent_as_before() {
    let text = fork_of_a_fork_log();
    for (turn, resume_at) in [(4, "pa3"), (5, "pa4")] {
        let f = fixture("claude", Some("F"), &text).await;
        assert_eq!(start_of(&f.rewound(&text, turn).await), claude_start("P", resume_at), "turn {turn}");
    }
}

#[tokio::test]
async fn every_turn_of_a_three_level_chain_reforks_its_owner() {
    let text = three_level_log();
    let owners = [(2, "G", "ga1"), (3, "G", "ga2"), (4, "P1", "pa3"), (5, "P1", "pa4"), (6, "P2", "qa5"), (7, "P2", "qa6")];
    for (turn, session, resume_at) in owners {
        let f = fixture("claude", Some("F"), &text).await;
        let p = preview(&f.db, &f.registry, "r1", turn).await.unwrap();
        assert_eq!((p.conversation, p.fresh), (true, false), "turn {turn}");
        assert_eq!(start_of(&f.rewound(&text, turn).await), claude_start(session, resume_at), "turn {turn}");
    }
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 1).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, true));
    assert_eq!(start_of(&f.rewound(&text, 1).await), ForkStart::default());

    let f = fixture("claude", Some("F"), &text).await;
    let v = f.rewound(&text, 8).await;
    assert_eq!(kind_of(&v), crate::runs::rewind::MARKER);
    assert_eq!((v["session_id"].as_str(), v["resume_at"].as_str()), (Some("F"), Some("fa7")));
    assert_eq!(fork_records(&f.lines()), 3, "no new fork record");
}

#[tokio::test]
async fn the_next_resume_forks_the_grand_parent_from_its_transcript() {
    let text = fork_of_a_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let v = f.rewound(&text, 2).await;
    let start = fork::pending(&f.lines()).expect("the re-fork is pending");
    assert_eq!(start, start_of(&v));
    let (session, transcript) = (Some("G".to_string()), Some("/t/G.jsonl".to_string()));
    assert_eq!(resume_source(None, None, Some(&start)), (session, transcript));
    let kept = log_of(&[assistant("ga1", "G")]);
    assert_eq!(
        fork::resume_env("claude", &start, Some(kept.as_bytes())),
        Some(vec![("PUPPETEER_FORK_SESSION", "1".to_string()), ("PUPPETEER_RESUME_AT", "ga1".to_string())])
    );
    assert_eq!(fork::resume_env("claude", &start, None), None);
    let compacted = log_of(&[
        assistant("ga1", "G"),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "cb" }),
        assistant("ga2", "G"),
    ]);
    assert_eq!(fork::resume_env("claude", &start, Some(compacted.as_bytes())), None);
}

#[tokio::test]
async fn a_run_reforked_into_the_grand_parent_rewinds_as_a_single_level_fork() {
    let text = fork_of_a_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    f.rewound(&text, 2).await;
    f.append(&[claude_turn(6, "F2", "g"), claude_turn(7, "F2", "g")].concat());
    f.set_session(Some("F2")).await;
    let before = f.text();
    let v = f.rewound(&before, 7).await;
    assert_eq!(kind_of(&v), crate::runs::rewind::MARKER);
    assert_eq!((v["session_id"].as_str(), v["resume_at"].as_str()), (Some("F2"), Some("g6")));
    let before = f.text();
    assert_eq!(start_of(&f.rewound(&before, 6).await), claude_start("G", "ga1"));
    assert_eq!(fork_records(&f.lines()), 2, "the earlier record stays in the kept part");
}

#[tokio::test]
async fn an_owner_without_a_session_starts_a_new_session() {
    let mut g: Vec<Value> = (1..=2).flat_map(|t| claude_turn(t, "G", "ga")).collect();
    g.push(record(ForkStart::default()));
    let text = chain_with(g, claude_start("P", "pa4"));
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    assert_eq!((p.conversation, p.conversation_reason, p.fresh), (true, None, true));
    assert_eq!(start_of(&f.rewound(&text, 2).await), ForkStart::default());

    let f = fixture("claude", Some("F"), &text).await;
    assert_eq!(start_of(&f.rewound(&text, 4).await), claude_start("P", "pa3"));
}

#[tokio::test]
async fn an_owner_the_kept_part_cannot_carry_starts_a_new_session() {
    // The owner names a session that never ran in the kept part.
    let mut named: Vec<Value> = (1..=2).flat_map(|t| claude_turn(t, "G", "ga")).collect();
    named.push(record(claude_start("X", "ga2")));
    // The kept part ends with an entry of another session.
    let mut other = vec![prompt(1), init("G"), assistant("ya1", "Y")];
    other.extend(claude_turn(2, "G", "ga"));
    other.push(record(claude_start("G", "ga2")));
    for g in [named, other] {
        let text = chain_with(g, claude_start("P", "pa4"));
        let f = fixture("claude", Some("F"), &text).await;
        let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
        assert_eq!((p.conversation, p.fresh), (true, true), "{text}");
        assert_eq!(start_of(&f.rewound(&text, 2).await), ForkStart::default());
    }
}

/// Codex: thread G turns 1–3, its fork record, P turns 4–5, its fork record, F turn 6.
fn codex_fork_of_a_fork_log() -> String {
    let codex = |session: &str, keep: u32| {
        record(ForkStart {
            session_id: Some(session.into()),
            transcript_path: Some(format!("/t/{session}.jsonl")),
            resume_at: None,
            keep_turns: Some(keep),
        })
    };
    let mut r: Vec<Value> = (1..=3).flat_map(|t| codex_turn(t, "G")).collect();
    r.push(codex("G", 3));
    r.extend((4..=5).flat_map(|t| codex_turn(t, "P")));
    r.push(codex("P", 5));
    r.extend(codex_turn(6, "F"));
    log_of(&r)
}

#[tokio::test]
async fn a_codex_cut_in_the_grand_parents_part_keeps_its_turns_before_the_cut() {
    let text = codex_fork_of_a_fork_log();
    let expected = ForkStart { session_id: Some("G".into()), transcript_path: Some("/t/G.jsonl".into()), resume_at: None, keep_turns: Some(2) };
    let f = fixture("codex", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 3).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, false));
    assert_eq!(start_of(&f.rewound(&text, 3).await), expected);

    let f = fixture("codex", Some("F"), &text).await;
    assert_eq!(start_of(&f.rewound(&text, 4).await), ForkStart { keep_turns: Some(3), ..expected });
}

#[tokio::test]
async fn a_codex_cut_in_the_parents_later_turns_still_starts_a_new_session() {
    let text = codex_fork_of_a_fork_log();
    let f = fixture("codex", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 5).await.unwrap();
    assert_eq!((p.conversation, p.fresh), (true, true));
    assert_eq!(start_of(&f.rewound(&text, 5).await), ForkStart::default());
}

#[tokio::test]
async fn a_chain_refork_is_refused_when_the_log_changed_and_keeps_an_empty_transcript() {
    let text = fork_of_a_fork_log();
    let f = fixture("claude", Some("F"), &text).await;
    let p = preview(&f.db, &f.registry, "r1", 2).await.unwrap();
    f.append(&[prompt(9)]);
    let appended = f.text();
    assert_eq!(rewind(&f.db, &f.registry, "r1", 2, &p.fingerprint).await.err().as_deref(), Some("log_changed"));
    assert_eq!(f.text(), appended);
    assert_eq!(f.row().await.0.as_deref(), Some("F"));

    // The parent's record names no transcript: the re-fork carries none either.
    let mut g: Vec<Value> = (1..=2).flat_map(|t| claude_turn(t, "G", "ga")).collect();
    g.push(record(claude_start("G", "ga2")));
    let text = chain_with(g, ForkStart { transcript_path: None, ..claude_start("P", "pa4") });
    let f = fixture("claude", Some("F"), &text).await;
    let expected = ForkStart { transcript_path: None, ..claude_start("P", "pa3") };
    assert_eq!(start_of(&f.rewound(&text, 4).await), expected);
}
