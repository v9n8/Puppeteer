//! A steer's quotes from `steer_run` to the drain's verdict, against a
//! stand-in sidecar that echoes like `cat` (see `commands::runs::steer_tests`).
//! Each test has a run id of its own: records queued for the windows
//! (`live_records`) are kept per run id, process-wide.

use super::*;
use crate::commands::runs::{steer_run_as, SendUserMessagePayload, SteerAck, SteerOutcome};
use crate::runs::bg_tasks::stop_tests::{insert_live, Echo};
use crate::runs::stdin_writer::queued_tests::{dead, log_of, message, run_db, running};
use crate::runs::{steer_outcome, TurnGate};
use serde_json::json;
use std::time::Duration;
use tokio::task::JoinHandle;

/// Quotes of every kind, with notes, as the composer sends them.
pub(crate) fn mixed_quotes(run_id: &str) -> Vec<QuoteInput> {
    let q = |kind: &str, excerpt: &str, note: &str| QuoteInput { kind: kind.into(), excerpt: excerpt.into(), note: note.into(), ..Default::default() };
    vec![
        QuoteInput { source_run_id: Some(run_id.into()), source_entry_id: Some("msg-1".into()), start_offset: Some(0), end_offset: Some(5), ..q("entry", "alpha", "first") },
        QuoteInput { source_run_id: Some(run_id.into()), prompt_offset: Some(42), start_offset: Some(0), end_offset: Some(4), ..q("prompt", "beta", "") },
        QuoteInput { path: Some("src/main.rs".into()), line_start: Some(3), line_end: Some(4), ..q("file", "gamma", "third") },
        q("text", "delta", "fourth"),
    ]
}

/// The log records in `log`, parsed.
pub(crate) fn records(log: &str) -> Vec<Value> {
    log.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn run_id() -> String {
    format!("sq-{}", uuid::Uuid::new_v4())
}

async fn live(run_id: &str, busy: bool) -> (Db, RunRegistry, Echo) {
    let db = run_db(run_id).await;
    let registry = crate::runs::new_registry();
    let out = insert_live(&registry, run_id, TurnGate { busy, ..Default::default() }).await;
    (db, registry, out)
}

fn quoted(run_id: &str, text: &str, set: Option<&str>) -> SendUserMessagePayload {
    SendUserMessagePayload { quotes: mixed_quotes(run_id), quote_set: set.map(str::to_string), ..message(run_id, text) }
}

fn steer(db: &Db, registry: &RunRegistry, payload: SendUserMessagePayload, id: Option<&str>) -> JoinHandle<Result<SteerAck, String>> {
    let (db, registry, id) = (db.clone(), registry.clone(), id.map(str::to_string));
    tokio::spawn(async move { steer_run_as(&db, &registry, payload, id.as_deref()).await })
}

async fn next_line(out: &mut Echo) -> Option<Value> {
    let line = tokio::time::timeout(Duration::from_millis(300), out.next_line()).await.ok()?.ok()??;
    serde_json::from_str(&line).ok()
}

/// The sidecar's verdict on the steer `sent`, as the drain of `generation` gets it (Codex's shape).
async fn report(registry: &RunRegistry, run_id: &str, generation: u64, taken: bool, sent: &Value) -> Option<String> {
    let kind = if taken { "_puppeteer_steered" } else { "_puppeteer_steer_refused" };
    let line = json!({ "type": kind, "id": sent["id"], "text": sent["text"], "images": sent["images"] });
    let log_buf = registry.lock().await.get(run_id).unwrap().log_buf.clone();
    steer_outcome::on_report(registry, run_id, generation, &log_buf, taken, &line).await
}

async fn ack(task: JoinHandle<Result<SteerAck, String>>) -> SteerAck {
    tokio::time::timeout(Duration::from_secs(5), task).await.expect("the steer got its verdict").unwrap().unwrap()
}

async fn sets(db: &Db, run_id: &str) -> Vec<String> {
    quotes::of_run(db, run_id).await.unwrap().into_iter().map(|q| q.quote_set).collect()
}

async fn pending_count(registry: &RunRegistry, run_id: &str) -> usize {
    registry.lock().await.get(run_id).unwrap().turn_gate.steer_quotes.pending.len()
}

#[tokio::test]
async fn a_free_uuid_is_kept_and_anything_else_replaced() {
    let db = run_db("sq-cand").await;
    let free = uuid::Uuid::new_v4().to_string();
    let (set, kept) = candidate(&db, "sq-cand", Some(&free), mixed_quotes("sq-cand")).await.unwrap();
    assert_eq!((set.as_str(), kept.len()), (free.as_str(), 4));
    quotes::save(&db, "sq-cand", &free, mixed_quotes("sq-cand")).await.unwrap();
    for asked in [Some(free.as_str()), Some("not-a-uuid"), None] {
        let (set, _) = candidate(&db, "sq-cand", asked, mixed_quotes("sq-cand")).await.unwrap();
        assert!(uuid::Uuid::parse_str(&set).is_ok() && set != free, "{asked:?}");
    }
}

#[tokio::test]
async fn quotes_that_validate_to_nothing_make_no_candidate() {
    let db = run_db("sq-none").await;
    let blank = QuoteInput { kind: "entry".into(), excerpt: "  ".into(), ..Default::default() };
    assert!(candidate(&db, "sq-none", None, vec![blank]).await.is_none());
    assert!(candidate(&db, "sq-none", None, Vec::new()).await.is_none());
}

#[test]
fn validating_kept_quotes_again_changes_nothing() {
    let once = quotes::kept(mixed_quotes("r1"));
    assert_eq!(format!("{:?}", quotes::kept(once.clone())), format!("{once:?}"));
}

#[tokio::test]
async fn a_set_already_held_is_replaced() {
    let db = run_db("sq-held").await;
    let mut gate = TurnGate::default();
    let one = || ("set-a".to_string(), quotes::kept(mixed_quotes("sq-held")));
    assert_eq!(register(&mut gate, "s1", one(), &db), "set-a");
    let second = register(&mut gate, "s2", one(), &db);
    assert_ne!(second, "set-a", "pending in another steer");
    note_named(&mut gate, "s3", Some("set-b".into()));
    assert_ne!(register(&mut gate, "s4", ("set-b".into(), quotes::kept(mixed_quotes("sq-held"))), &db), "set-b", "named on a logged steer");
    assert!(id_in_use(&gate, "s1") && id_in_use(&gate, "s3") && !id_in_use(&gate, "s9"));
    forget(&mut gate, "s1");
    assert!(!id_in_use(&gate, "s1"));
}

#[test]
fn the_record_is_a_steer_with_its_id_and_set_and_no_turn() {
    let report = json!({ "type": "_puppeteer_steered", "id": "s1", "text": "> a\n\nuse tabs", "images": [{ "media_type": "image/png", "data": "AA" }] });
    let v: Value = serde_json::from_str(&steered_record(&report, Some("set-1"))).unwrap();
    assert_eq!((v["type"].as_str(), v["steer"].as_bool()), (Some("user"), Some(true)));
    assert_eq!((v["steer_id"].as_str(), v["quote_set"].as_str()), (Some("s1"), Some("set-1")));
    assert!(v.get("turn").is_none());
    assert_eq!(v["message"]["content"][0]["text"].as_str(), Some("> a\n\nuse tabs"));
    assert_eq!(v["message"]["content"][1]["type"].as_str(), Some("image"));
    // No id, no set: today's record.
    let plain = json!({ "type": "_puppeteer_steered", "text": "wrap up" });
    let line = steered_record(&plain, None);
    assert_eq!(line, crate::commands::runs::steered_log_line(&plain));
    assert!(line.ends_with('\n'));
}

// Rows before the record, the record queued for the windows, the set told to the sender.
#[tokio::test]
async fn a_taken_steer_names_its_saved_set_everywhere() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let asked = uuid::Uuid::new_v4().to_string();
    let task = steer(&db, &registry, quoted(&run, "> alpha\n\nuse tabs", Some(&asked)), None);
    let sent = next_line(&mut out).await.unwrap();
    assert_eq!(pending_count(&registry, &run).await, 1, "registered before the verdict");
    assert_eq!(report(&registry, &run, 0, true, &sent).await, None);
    let got = ack(task).await;
    assert_eq!(got, SteerAck { outcome: SteerOutcome::Steered, steer_id: sent["id"].as_str().unwrap().into(), quote_set: Some(asked.clone()) });
    assert_eq!(serde_json::to_value(&got).unwrap(), json!({ "outcome": "steered", "steer_id": sent["id"], "quote_set": asked }));
    assert_eq!(sets(&db, &run).await, vec![asked.clone(); 4]);
    let logged = records(&log_of(&registry, &run).await);
    assert_eq!(logged.len(), 1);
    assert_eq!((logged[0]["quote_set"].as_str(), logged[0]["steer_id"].as_str()), (Some(asked.as_str()), Some(got.steer_id.as_str())));
    assert_eq!(crate::runs::live_records::take_prompts(&run), logged, "the windows get the same record");
    assert_eq!(pending_count(&registry, &run).await, 0);
    assert!(next_line(&mut out).await.is_none(), "written once");
}

// Claude echoes `text: ''` when it had none and leaves `images` out: same path.
#[tokio::test]
async fn a_claude_shaped_report_takes_the_same_path() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, quoted(&run, "use tabs", None), None);
    let sent = next_line(&mut out).await.unwrap();
    let line = json!({ "type": "_puppeteer_steered", "id": sent["id"], "text": "use tabs" });
    let log_buf = registry.lock().await.get(&run).unwrap().log_buf.clone();
    steer_outcome::on_report(&registry, &run, 0, &log_buf, true, &line).await;
    let got = ack(task).await;
    let set = got.quote_set.clone().expect("a new set");
    assert_eq!(sets(&db, &run).await, vec![set.clone(); 4]);
    assert_eq!(records(&log_of(&registry, &run).await)[0]["quote_set"].as_str(), Some(set.as_str()));
}

#[tokio::test]
async fn a_refused_steer_leaves_no_rows_and_no_record() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, quoted(&run, "use tabs", None), None);
    let sent = next_line(&mut out).await.unwrap();
    report(&registry, &run, 0, false, &sent).await;
    assert_eq!(ack(task).await, SteerAck { outcome: SteerOutcome::Refused, steer_id: sent["id"].as_str().unwrap().into(), quote_set: None });
    assert!(sets(&db, &run).await.is_empty());
    assert!(log_of(&registry, &run).await.is_empty());
    assert_eq!(pending_count(&registry, &run).await, 0);
}

#[tokio::test]
async fn a_steer_never_written_or_with_no_turn_holds_nothing() {
    let run = run_id();
    let (db, registry, _echo) = running(&run, TurnGate { busy: true, ..Default::default() }, dead()).await;
    let got = steer_run_as(&db, &registry, quoted(&run, "use tabs", None), None).await.unwrap();
    assert_eq!((got.outcome, got.quote_set), (SteerOutcome::Ended, None));
    assert_eq!(pending_count(&registry, &run).await, 0, "the failed write dropped them");

    let idle = run_id();
    let (db2, registry2, mut out) = live(&idle, false).await;
    let got = steer_run_as(&db2, &registry2, quoted(&idle, "use tabs", None), None).await.unwrap();
    assert_eq!((got.outcome, got.quote_set), (SteerOutcome::NoTurn, None));
    assert!(next_line(&mut out).await.is_none());
    assert_eq!(pending_count(&registry2, &idle).await, 0);
    assert!(sets(&db, &run).await.is_empty() && sets(&db2, &idle).await.is_empty());
}

#[tokio::test]
async fn a_repeated_report_logs_nothing_more() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, quoted(&run, "use tabs", None), None);
    let sent = next_line(&mut out).await.unwrap();
    report(&registry, &run, 0, true, &sent).await;
    report(&registry, &run, 0, true, &sent).await;
    assert!(ack(task).await.quote_set.is_some());
    assert_eq!(records(&log_of(&registry, &run).await).len(), 1);
    assert_eq!(sets(&db, &run).await.len(), 4, "one set");
    assert_eq!(crate::runs::live_records::take_prompts(&run).len(), 1);
}

// Same text, same quotes, same requested set, sent at once: each steer keeps a
// set of its own and each record names it.
#[tokio::test]
async fn identical_steers_never_share_a_set() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let asked = uuid::Uuid::new_v4().to_string();
    let (a, b) = (steer(&db, &registry, quoted(&run, "use tabs", Some(&asked)), None), steer(&db, &registry, quoted(&run, "use tabs", Some(&asked)), None));
    let sent = [next_line(&mut out).await.unwrap(), next_line(&mut out).await.unwrap()];
    for s in &sent {
        report(&registry, &run, 0, true, s).await;
    }
    let acks = [ack(a).await, ack(b).await];
    assert_ne!(acks[0].quote_set, acks[1].quote_set);
    let logged = records(&log_of(&registry, &run).await);
    for got in &acks {
        let record = logged.iter().find(|r| r["steer_id"].as_str() == Some(got.steer_id.as_str())).unwrap();
        assert_eq!(record["quote_set"].as_str(), got.quote_set.as_deref());
    }
    assert_eq!(sets(&db, &run).await.len(), 8);
}

// A report from another spawn of the run finds nothing of this one.
#[tokio::test]
async fn a_report_from_another_generation_saves_nothing() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, quoted(&run, "use tabs", None), None);
    let sent = next_line(&mut out).await.unwrap();
    report(&registry, &run, 1, true, &sent).await;
    assert!(sets(&db, &run).await.is_empty());
    assert_eq!(pending_count(&registry, &run).await, 1, "this spawn's quotes untouched");
    assert!(records(&log_of(&registry, &run).await).iter().all(|r| r.get("quote_set").is_none()));
    report(&registry, &run, 0, true, &sent).await;
    assert!(ack(task).await.quote_set.is_some());
}

#[tokio::test]
async fn a_session_gone_before_the_verdict_saves_nothing() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, quoted(&run, "use tabs", None), None);
    next_line(&mut out).await.unwrap();
    registry.lock().await.remove(&run);
    assert_eq!(ack(task).await.outcome, SteerOutcome::Refused);
    assert!(sets(&db, &run).await.is_empty());
}

// The engine has the steer: it stays taken, readable as plain text, and is
// not written again.
#[tokio::test]
async fn a_storage_failure_keeps_the_steer_taken_and_plain() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, quoted(&run, "> alpha\n\nuse tabs", None), None);
    let sent = next_line(&mut out).await.unwrap();
    sqlx::query("DROP TABLE run_quotes").execute(&db).await.unwrap();
    report(&registry, &run, 0, true, &sent).await;
    let got = ack(task).await;
    assert_eq!((got.outcome, got.quote_set), (SteerOutcome::Steered, None));
    let logged = records(&log_of(&registry, &run).await);
    assert_eq!(logged.len(), 1);
    assert!(logged[0].get("quote_set").is_none());
    assert_eq!(logged[0]["message"]["content"].as_str(), Some("> alpha\n\nuse tabs"));
    assert!(next_line(&mut out).await.is_none(), "not written again");
}

#[tokio::test]
async fn a_steer_with_no_quotes_is_as_before() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let task = steer(&db, &registry, message(&run, "use tabs"), None);
    let sent = next_line(&mut out).await.unwrap();
    assert_eq!(pending_count(&registry, &run).await, 0);
    report(&registry, &run, 0, true, &sent).await;
    assert_eq!(ack(task).await.quote_set, None);
    let logged = records(&log_of(&registry, &run).await);
    let mut expected: Value = serde_json::from_str(&crate::commands::runs::steered_log_line(&json!({ "text": "use tabs" }))).unwrap();
    expected["steer_id"] = sent["id"].clone();
    assert_eq!(logged, [expected]);
}

// An id that already names a logged steer would read as its repeat: the new
// steer goes out under a fresh one.
#[tokio::test]
async fn a_steer_id_already_taken_is_replaced() {
    let run = run_id();
    let (db, registry, mut out) = live(&run, true).await;
    let chosen = uuid::Uuid::new_v4().to_string();
    let first = steer(&db, &registry, message(&run, "use tabs"), Some(&chosen));
    let sent1 = next_line(&mut out).await.unwrap();
    report(&registry, &run, 0, true, &sent1).await;
    assert_eq!(ack(first).await.steer_id, chosen);
    let second = steer(&db, &registry, message(&run, "use spaces"), Some(&chosen));
    let sent2 = next_line(&mut out).await.unwrap();
    assert_ne!(sent2["id"], sent1["id"]);
    report(&registry, &run, 0, true, &sent2).await;
    let got = ack(second).await;
    assert_eq!((got.outcome, got.steer_id.as_str()), (SteerOutcome::Steered, sent2["id"].as_str().unwrap()));
    assert_eq!(records(&log_of(&registry, &run).await).len(), 2);
}
