//! A log whose window is our own line gets a new one when the CLI now reports another, once
//! per change: in the sync, in Re-sync, in the background re-check and in the backfill. A
//! live record, a failed probe or a running run keeps what the log holds.

use super::hook_tests::exchange;
use super::tests::{
    asked_count, init, lines, opus_log, ours, probe_answering, reader_with, reply, window, with, Fixture, OLD_LOG, OPUS, SONNET,
};
use super::*;
use crate::commands::sessions::{parse_transcript, upsert_claude_session_in};
use serde_json::json;
use std::fs;
use tokio::sync::Notify;

const V: u64 = 400_000;
const W: u64 = 1_000_000;

fn usage_lines(log: &str) -> usize {
    log.matches(r#""type":"context_usage""#).count()
}

/// `base`, then our line for `model` with `max`.
fn ending_with_ours(base: &str, model: &str, max: u64) -> String {
    format!("{base}{}\n", window_line(model, max))
}

/// A record a live run writes: no `source`, a token count.
fn live(model: &str, max: u64) -> Value {
    let mut record = window(model, json!(max));
    record["totalTokens"] = json!(72_102);
    record
}

fn found(model: &str, ours: Option<u64>) -> Option<Wanted> {
    Some(Wanted { model: model.into(), ours })
}

fn fold(values: &[Value]) -> Option<Wanted> {
    wanted_model(lines(values).as_bytes()).unwrap()
}

#[test]
fn the_fold_reports_our_newest_line_and_leaves_a_live_one() {
    let base = [reply(Some(OPUS), 5)];
    assert_eq!(fold(&base), found(OPUS, None));
    assert_eq!(fold(&with(&base, &[ours(OPUS, V)])), found(OPUS, Some(V)));
    assert_eq!(fold(&with(&base, &[ours(OPUS, V), ours(OPUS, W)])), found(OPUS, Some(W)));
    // The newest record wins: a live one after ours measured the window, ours after a live one is newer.
    assert_eq!(fold(&with(&base, &[ours(OPUS, V), live(OPUS, W)])), None);
    assert_eq!(fold(&with(&base, &[live(OPUS, W), ours(OPUS, V)])), found(OPUS, Some(V)));
    let mut other = ours(OPUS, W);
    other["source"] = json!("other");
    assert_eq!(fold(&with(&base, &[ours(OPUS, V), other])), None);
    // Our line for another model is no record for this one.
    assert_eq!(fold(&with(&base, &[ours(SONNET, V)])), found(OPUS, None));
    // A new window drops our line; the same init model keeps it.
    assert_eq!(fold(&[init(OPUS), ours(OPUS, V), init(SONNET)]), found(SONNET, None));
    assert_eq!(fold(&[init(OPUS), ours(OPUS, V), init(OPUS)]), found(OPUS, Some(V)));
    let fork = json!({"type": crate::runs::fork::MARKER, "session_id": "s0"});
    let codex = json!({"type": "system", "subtype": "init", "engine": "codex", "model": "gpt-x"});
    for phase in [fork, codex] {
        assert_eq!(fold(&with(&base, &[ours(OPUS, V), phase.clone(), reply(Some(OPUS), 5)])), found(OPUS, None), "{phase}");
    }
    // The line a refresh adds is the fixture the frontend test folds, with the new window.
    let fixture = include_str!("../../../src/lib/__tests__/fixtures/claude-cli-window-line.jsonl");
    assert_eq!(window_line(OPUS, W), fixture.trim_end().replace("\"maxTokens\":400000", "\"maxTokens\":1000000"));
}

/// The backfill takes the model and window from our last line, without reading the rest.
#[test]
fn the_backfill_reads_only_our_last_line() {
    let dir = std::env::temp_dir().join(format!("puppeteer-claude-window-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("run.log");
    let opened = |fast: bool| open_needing(&path, fast).unwrap().map(|(_, wanted)| wanted);
    let filler = json!({"type": "user", "message": {"role": "user", "content": "x".repeat(5000)}});
    let head = lines(&[reply(Some(SONNET), 5), filler]);
    // The whole log wants Sonnet: Opus is what the tail alone says.
    let log = ending_with_ours(&head, OPUS, V);
    fs::write(&path, &log).unwrap();
    assert_eq!(opened(true), found(OPUS, Some(V)));
    assert_eq!(opened(false), found(SONNET, None));
    fs::write(&path, format!("{log}\n")).unwrap();
    assert_eq!(opened(true), found(OPUS, Some(V)));
    // A last line the probe cannot take, or no line of ours last: the whole log is read.
    let user = json!({"type": "user", "message": {"role": "user", "content": "hi"}});
    let reads_all = [
        ending_with_ours(&head, " ", V),
        ending_with_ours(&head, OPUS, 0),
        ending_with_ours(&head, "<synthetic>", V),
        ending_with_ours(&head, &"m".repeat(201), V),
        format!("{log}{user}\n"),
    ];
    for log in reads_all {
        fs::write(&path, &log).unwrap();
        assert_eq!(opened(true), found(SONNET, None), "{log}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_stale_line_is_refreshed_once_and_an_equal_one_never() {
    let fx = Fixture::new().await;
    let stale = ending_with_ours(&opus_log(), OPUS, V);
    fx.run("r-rf-stale", &fx.acct, 1, &stale).await;
    fx.run("r-rf-equal", &fx.acct, 1, &stale).await;
    let (probe, asked) = probe_answering(Ok(W), None);
    let (reader, mut rx) = reader_with(probe);
    reader.seed(fx.key(OPUS), Ok(W));
    // The rename-only sync of a dormant log: our old line stays, the new one follows it.
    let out = reader.after_sync(&fx.db, None, Ok(SyncOutcome::Updated("r-rf-stale".into()))).await;
    assert!(matches!(out, Ok(SyncOutcome::Updated(ref id)) if id == "r-rf-stale"));
    let refreshed = ending_with_ours(&stale, OPUS, W);
    assert_eq!(fx.read("r-rf-stale"), refreshed);
    assert!(reader.after_sync(&fx.db, None, Ok(SyncOutcome::Imported("r-rf-stale".into()))).await.is_ok());
    assert!(!reader.ensure(&fx.db, None, "r-rf-stale").await);
    assert!(!reader.ensure(&fx.db, None, "r-rf-stale").await);
    assert_eq!(fx.read("r-rf-stale"), refreshed);
    // The CLI still reports what the line says.
    let (probe, same_asked) = probe_answering(Ok(W), None);
    let (same, mut same_rx) = reader_with(probe);
    same.seed(fx.key(OPUS), Ok(V));
    assert!(!same.ensure(&fx.db, None, "r-rf-equal").await);
    assert!(same.after_sync(&fx.db, None, Ok(SyncOutcome::Updated("r-rf-equal".into()))).await.is_ok());
    assert_eq!(fx.read("r-rf-equal"), stale);
    assert_eq!(asked_count(&asked) + asked_count(&same_asked), 0);
    assert!(rx.try_recv().is_err() && same_rx.try_recv().is_err());
    fx.clean(&["r-rf-stale", "r-rf-equal"]);
}

#[tokio::test]
async fn a_flip_flopping_window_adds_one_line_per_change() {
    let fx = Fixture::new().await;
    fx.run("r-rf-flip", &fx.acct, 1, &ending_with_ours(&opus_log(), OPUS, V)).await;
    let (probe, asked) = probe_answering(Ok(W), None);
    let (reader, _rx) = reader_with(probe);
    for (n, max) in [W, V, W].into_iter().enumerate() {
        reader.seed(fx.key(OPUS), Ok(max));
        assert!(reader.ensure(&fx.db, None, "r-rf-flip").await, "{max}");
        assert!(!reader.ensure(&fx.db, None, "r-rf-flip").await, "{max}");
        let log = fx.read("r-rf-flip");
        assert_eq!(usage_lines(&log), n + 2, "{max}");
        assert!(log.ends_with(&format!("{}\n", window_line(OPUS, max))), "{log}");
    }
    assert!(!reader.ensure(&fx.db, None, "r-rf-flip").await);
    assert_eq!(usage_lines(&fx.read("r-rf-flip")), 4);
    assert_eq!(asked_count(&asked), 0);
    fx.clean(&["r-rf-flip"]);
}

#[tokio::test]
async fn a_live_record_is_never_superseded() {
    let fx = Fixture::new().await;
    let only_live = format!("{}{}\n", opus_log(), live(OPUS, V));
    let live_after_ours = format!("{}{}\n", ending_with_ours(&opus_log(), OPUS, V), live(OPUS, V));
    fx.run("r-rf-live", &fx.acct, 1, &only_live).await;
    fx.run("r-rf-live2", &fx.acct, 1, &live_after_ours).await;
    let (probe, asked) = probe_answering(Ok(W), None);
    let (reader, _rx) = reader_with(probe);
    reader.seed(fx.key(OPUS), Ok(W));
    for id in ["r-rf-live", "r-rf-live2"] {
        assert!(!reader.ensure(&fx.db, None, id).await, "{id}");
    }
    assert!(reader.backfill(&fx.db, &crate::runs::new_registry()).await.is_empty());
    assert_eq!(fx.read("r-rf-live"), only_live);
    assert_eq!(fx.read("r-rf-live2"), live_after_ours);
    assert_eq!(asked_count(&asked), 0);
    fx.clean(&["r-rf-live", "r-rf-live2"]);
}

#[tokio::test]
async fn a_miss_probes_in_the_background_then_refreshes_and_announces() {
    let fx = Fixture::new().await;
    let stale = ending_with_ours(&opus_log(), OPUS, V);
    fx.run("r-rf-bg", &fx.acct, 1, &stale).await;
    let gate = Arc::new(Notify::new());
    let (probe, asked) = probe_answering(Ok(W), Some(gate.clone()));
    let (reader, mut rx) = reader_with(probe);
    let (inline, task) = reader.ensure_or_spawn(&fx.db, None, "r-rf-bg").await;
    assert!(!inline);
    assert_eq!(fx.read("r-rf-bg"), stale);
    gate.notify_one();
    task.expect("a background probe").await.unwrap();
    assert_eq!(rx.try_recv().ok(), Some(("p1".to_string(), "r-rf-bg".to_string())));
    let refreshed = ending_with_ours(&stale, OPUS, W);
    assert_eq!(fx.read("r-rf-bg"), refreshed);
    assert_eq!(*asked.lock().unwrap(), [(ConfigDir::Account(fx.acct.clone()), vec![OPUS.to_string()])]);
    // A fresh start whose probe confirms the line: nothing added, nothing announced.
    let (probe, asked) = probe_answering(Ok(W), None);
    let (reader, mut rx) = reader_with(probe);
    let (inline, task) = reader.ensure_or_spawn(&fx.db, None, "r-rf-bg").await;
    assert!(!inline);
    task.expect("a background probe").await.unwrap();
    assert_eq!(asked_count(&asked), 1);
    assert_eq!(fx.read("r-rf-bg"), refreshed);
    assert!(rx.try_recv().is_err());
    fx.clean(&["r-rf-bg"]);
}

#[tokio::test]
async fn a_failed_probe_keeps_the_old_line() {
    let fx = Fixture::new().await;
    let stale = ending_with_ours(&opus_log(), OPUS, V);
    fx.run("r-rf-fail", &fx.acct, 1, &stale).await;
    let (probe, asked) = probe_answering(Err("not logged in".into()), None);
    let (reader, mut rx) = reader_with(probe);
    let (inline, task) = reader.ensure_or_spawn(&fx.db, None, "r-rf-fail").await;
    assert!(!inline);
    task.expect("a background probe").await.unwrap();
    // The failure is cached: no second probe.
    let (inline, task) = reader.ensure_or_spawn(&fx.db, None, "r-rf-fail").await;
    assert!(!inline && task.is_none());
    assert_eq!(asked_count(&asked), 1);
    assert_eq!(fx.read("r-rf-fail"), stale);
    assert!(rx.try_recv().is_err());
    fx.clean(&["r-rf-fail"]);
}

#[tokio::test]
async fn backfill_refreshes_logs_ending_with_our_line_once_per_login() {
    let fx = Fixture::new().await;
    let (acct2, acct3) = (fx.root.join("acct2"), fx.root.join("acct3"));
    fx.account("a2", &acct2).await;
    fx.account("a3", &acct3).await;
    let sonnet_log = format!("{OLD_LOG}{}\n", reply(Some(SONNET), 5));
    let logs = [
        ("r-rf-b1", &fx.acct, 1, ending_with_ours(&opus_log(), OPUS, V)),
        ("r-rf-b2", &fx.acct, 1, ending_with_ours(&sonnet_log, SONNET, W)),
        ("r-rf-b3", &fx.acct, 1, opus_log()),
        ("r-rf-b4", &acct2, 1, ending_with_ours(&opus_log(), OPUS, V)),
        ("r-rf-b5", &acct3, 1, format!("{}{}\n", opus_log(), live(OPUS, V))),
        ("r-rf-b6", &fx.acct, 0, ending_with_ours(&opus_log(), OPUS, V)),
    ];
    for (id, acct, mirrored, log) in &logs {
        fx.run(id, acct, *mirrored, log).await;
    }
    let (probe, asked) = probe_answering(Ok(W), None);
    let (reader, mut rx) = reader_with(probe);
    let registry = crate::runs::new_registry();
    let mut appended = reader.backfill(&fx.db, &registry).await;
    appended.sort();
    let ids: Vec<&str> = appended.iter().map(|(_, r)| r.as_str()).collect();
    assert_eq!(ids, ["r-rf-b1", "r-rf-b3", "r-rf-b4"]);
    let mut calls = asked.lock().unwrap().clone();
    calls.sort_by_key(|(c, _)| c == &ConfigDir::Account(acct2.clone()));
    calls.iter_mut().for_each(|(_, models)| models.sort());
    assert_eq!(calls, [
        (ConfigDir::Account(fx.acct.clone()), vec![OPUS.to_string(), SONNET.to_string()]),
        (ConfigDir::Account(acct2.clone()), vec![OPUS.to_string()]),
    ]);
    for (id, _, _, log) in &logs {
        let expected = if ids.contains(id) { ending_with_ours(log, OPUS, W) } else { log.clone() };
        assert_eq!(fx.read(id), expected, "{id}");
    }
    assert!(rx.try_recv().is_err());
    // A second start with the same answers: no probe, no line.
    let after: Vec<String> = logs.iter().map(|(id, ..)| fx.read(id)).collect();
    assert!(reader.backfill(&fx.db, &registry).await.is_empty());
    assert_eq!(asked_count(&asked), 2);
    assert_eq!(logs.iter().map(|(id, ..)| fx.read(id)).collect::<Vec<_>>(), after);
    fx.clean(&logs.iter().map(|(id, ..)| *id).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_running_or_held_run_keeps_its_stale_line() {
    let fx = Fixture::new().await;
    let stale = ending_with_ours(&opus_log(), OPUS, V);
    for id in ["r-rf-running", "r-rf-held"] {
        fx.run(id, &fx.acct, 1, &stale).await;
    }
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r-rf-running'").execute(&fx.db).await.unwrap();
    crate::commands::transcript_baseline::hold("r-rf-held", 7);
    let (probe, asked) = probe_answering(Ok(W), None);
    let (reader, mut rx) = reader_with(probe);
    reader.seed(fx.key(OPUS), Ok(W));
    for id in ["r-rf-running", "r-rf-held"] {
        let (inline, task) = reader.ensure_or_spawn(&fx.db, None, id).await;
        assert!(!inline && task.is_none(), "{id}");
    }
    assert!(reader.backfill(&fx.db, &crate::runs::new_registry()).await.is_empty());
    for id in ["r-rf-running", "r-rf-held"] {
        assert_eq!(fx.read(id), stale, "{id}");
    }
    assert_eq!(asked_count(&asked), 0);
    assert!(rx.try_recv().is_err());
    fx.clean(&["r-rf-running", "r-rf-held"]);
}

/// Re-sync through the app's reader, its cache seeded under this test's own account dir.
#[tokio::test]
async fn resync_refreshes_a_stale_line_in_both_branches() {
    let fx = Fixture::new().await;
    READER.seed(fx.key(OPUS), Ok(V));
    let store = fx.store(&fx.acct);
    let file = store.join("s-rf.jsonl");
    fs::write(&file, exchange(&fx.cwd, "2026-12-01T08:00:00Z", "from the CLI", OPUS)).unwrap();
    let dirs = [store.clone()];
    let synced = upsert_claude_session_in(&fx.db, "p1", "p", &fx.cwd, &fx.cwd, "s-rf", &dirs, Some(&file), true).await;
    let Ok(SyncOutcome::Imported(id)) = synced else { panic!("not imported") };
    let parsed = parse_transcript(&file, &fx.cwd).unwrap().log;
    assert_eq!(fx.read(&id), ending_with_ours(&parsed, OPUS, V));

    READER.seed(fx.key(OPUS), Ok(W));
    let stores = crate::commands::run_resync::Stores { claude_dirs: dirs.to_vec(), codex_roots: Vec::new() };
    let registry = crate::runs::new_registry();
    let refreshed = ending_with_ours(&ending_with_ours(&parsed, OPUS, V), OPUS, W);
    for _ in 0..2 {
        let out = crate::commands::run_resync::resync(&fx.db, &registry, &id, &stores).await.unwrap();
        assert!(out.unchanged);
        assert_eq!(fx.read(&id), refreshed);
    }
    sqlx::query("UPDATE runs SET transcript_synced_size = 1 WHERE id = ?").bind(&id).execute(&fx.db).await.unwrap();
    let out = crate::commands::run_resync::resync(&fx.db, &registry, &id, &stores).await.unwrap();
    assert!(!out.unchanged);
    assert_eq!(fx.read(&id), ending_with_ours(&parsed, OPUS, W));
    fx.clean(&[id.as_str()]);
}
