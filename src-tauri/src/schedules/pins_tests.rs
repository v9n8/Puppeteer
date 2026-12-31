//! A schedule's engine and pins: what a save accepts, what a firing starts with,
//! and the session row it opens.

use super::*;
use crate::commands::models::fixtures::{add_account, memory_db, scanned, scanned_aliases, set};
use crate::schedules::runner::{run_now_with, tick, Firing};
use crate::schedules::tests::{at, input};
use crate::schedules::{get, list, save, set_enabled, Timing};
use chrono::Local;
use std::sync::{Arc, Mutex};

const OPUS: &str = "claude-opus-5-5";
const GONE: &str = "claude-opus-4-1";

/// Claude `ca-1` (default) and `ca-2`, Codex `cx-1`, all scanned, and project `p1`.
async fn db() -> Db {
    let db = memory_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    add_account(&db, "claude", "ca-2", false).await;
    scanned(&db, "claude", &[OPUS, "claude-opus-4-8", "claude-sonnet-5-5"], Some(OPUS)).await;
    add_account(&db, "codex", "cx-1", true).await;
    scanned(&db, "codex", &["gpt-a", "gpt-b"], Some("gpt-a")).await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/p1', 'c')").execute(&db).await.unwrap();
    db
}

fn now() -> chrono::DateTime<chrono::FixedOffset> {
    at("2026-11-08T08:00:00+07:00")
}

fn pinned(id: Option<&str>, engine: Option<&str>, account: Option<&str>, model: Option<&str>, effort: Option<&str>) -> ScheduleInput {
    let own = |v: Option<&str>| v.map(str::to_string);
    ScheduleInput {
        engine: own(engine),
        account_id: own(account),
        model: own(model),
        effort: own(effort),
        ..input(id, Timing::Daily { times: vec!["08:30".into()] })
    }
}

/// (engine, account_id, model, effort) as stored.
fn pins_of(s: &Schedule) -> (Option<&str>, Option<&str>, Option<&str>, Option<&str>) {
    (s.engine.as_deref(), s.account_id.as_deref(), s.model.as_deref(), s.effort.as_deref())
}

#[tokio::test]
async fn a_save_without_an_engine_stores_the_projects_effective_one() {
    let db = db().await;
    let s = save(&db, pinned(None, None, None, None, None), &now()).await.unwrap();
    assert_eq!(s.engine.as_deref(), Some("claude"));
    sqlx::query("UPDATE projects SET default_engine_override = 'codex' WHERE id = 'p1'").execute(&db).await.unwrap();
    let s = save(&db, pinned(Some(&s.id), Some("  "), None, None, None), &now()).await.unwrap();
    assert_eq!(s.engine.as_deref(), Some("codex"), "the Project's override at save time");
    sqlx::query("UPDATE projects SET default_engine_override = NULL WHERE id = 'p1'").execute(&db).await.unwrap();
    set(&db, "default_engine", "codex").await;
    let s = save(&db, pinned(None, None, None, None, None), &now()).await.unwrap();
    assert_eq!(s.engine.as_deref(), Some("codex"), "else the app setting");
}

#[tokio::test]
async fn pins_are_stored_and_blank_means_follow_the_project() {
    let db = db().await;
    let s = save(&db, pinned(None, Some("claude"), Some(" ca-2 "), Some("claude-opus-4-8"), Some("high")), &now()).await.unwrap();
    assert_eq!(pins_of(&s), (Some("claude"), Some("ca-2"), Some("claude-opus-4-8"), Some("high")));
    assert_eq!(list(&db).await.unwrap(), [s.clone()]);
    let s = save(&db, pinned(Some(&s.id), Some("codex"), Some("cx-1"), Some("gpt-b"), Some("xhigh")), &now()).await.unwrap();
    assert_eq!(pins_of(&s), (Some("codex"), Some("cx-1"), Some("gpt-b"), Some("xhigh")));
    let s = save(&db, pinned(Some(&s.id), Some("codex"), Some(""), Some(" "), Some("")), &now()).await.unwrap();
    assert_eq!(pins_of(&s), (Some("codex"), None, None, None));
}

#[tokio::test]
async fn a_pin_the_engine_cannot_use_is_refused_and_nothing_is_written() {
    let db = db().await;
    let cases = [
        (pinned(None, Some("claude"), Some("cx-1"), None, None), "schedule_account_invalid: "),
        (pinned(None, Some("codex"), Some("ca-1"), None, None), "schedule_account_invalid: "),
        (pinned(None, Some("codex"), None, None, Some("max")), "schedule_effort_invalid: Effort 'max' "),
        (pinned(None, Some("claude"), None, None, Some("turbo")), "schedule_effort_invalid: Effort 'turbo' "),
        (pinned(None, Some("claude"), None, Some("gpt-a"), None), "session_model_unavailable: Model 'gpt-a' "),
        (pinned(None, Some("claude"), Some("ca-1"), Some(GONE), None), "session_model_unavailable: "),
        (pinned(None, Some("gpt"), None, None, None), "schedule_engine_invalid: Unknown engine 'gpt'"),
    ];
    for (case, code) in cases {
        let err = save(&db, case.clone(), &now()).await.unwrap_err();
        assert!(err.starts_with(code), "{case:?}: {err}");
    }
    assert!(list(&db).await.unwrap().is_empty());

    // An edit that moves to the other engine keeps its pins only when they fit it.
    let s = save(&db, pinned(None, Some("claude"), Some("ca-1"), Some(OPUS), Some("max")), &now()).await.unwrap();
    for case in [
        pinned(Some(&s.id), Some("codex"), Some("ca-1"), None, None),
        pinned(Some(&s.id), Some("codex"), None, None, Some("max")),
        pinned(Some(&s.id), Some("codex"), None, Some(OPUS), None),
    ] {
        assert!(save(&db, case.clone(), &now()).await.is_err(), "{case:?}");
    }
    assert_eq!(get(&db, &s.id).await.unwrap(), s, "nothing written");
}

/// A kept pin that went bad since it was saved does not block another edit: the
/// firing replaces it. Picking it again, or another unusable one, is refused.
#[tokio::test]
async fn an_unchanged_pin_that_went_bad_still_saves() {
    let db = db().await;
    let s = save(&db, pinned(None, Some("claude"), Some("ca-2"), Some("claude-opus-4-8"), None), &now()).await.unwrap();
    set(&db, crate::model_policy::SETTING, &format!(r#"{{"claude":["{OPUS}"],"codex":null}}"#)).await;
    sqlx::query("DELETE FROM claude_accounts WHERE id = 'ca-2'").execute(&db).await.unwrap();
    let renamed = ScheduleInput { name: "Renamed".into(), ..pinned(Some(&s.id), Some("claude"), Some("ca-2"), Some("claude-opus-4-8"), None) };
    let saved = save(&db, renamed, &now()).await.unwrap();
    assert_eq!((saved.name.as_str(), pins_of(&saved)), ("Renamed", (Some("claude"), Some("ca-2"), Some("claude-opus-4-8"), None)));

    let other_model = pinned(Some(&s.id), Some("claude"), Some("ca-2"), Some("claude-sonnet-5-5"), None);
    assert!(save(&db, other_model, &now()).await.unwrap_err().starts_with("session_model_unavailable: "));
    let other_gone = pinned(Some(&s.id), Some("claude"), Some("ca-9"), Some("claude-opus-4-8"), None);
    assert!(save(&db, other_gone, &now()).await.unwrap_err().starts_with("schedule_account_invalid: "));
}

#[tokio::test]
async fn a_firing_uses_live_pins_as_they_are() {
    let db = db().await;
    let got = resolve(&db, "claude", "p1", Some("ca-2"), Some("claude-opus-4-8"), Some("high")).await.unwrap();
    let want = Resolved {
        account_id: Some("ca-2".into()),
        model: Some("claude-opus-4-8".into()),
        effort: Some("high".into()),
        ..Resolved::default()
    };
    assert_eq!(got, want);
    assert_eq!(resolve(&db, "codex", "p1", None, None, None).await.unwrap(), Resolved::default(), "nothing pinned: as before");
}

#[tokio::test]
async fn a_gone_account_pin_follows_the_default_with_a_note() {
    let db = db().await;
    let got = resolve(&db, "codex", "p1", Some("cx-gone"), Some("gpt-b"), None).await.unwrap();
    assert_eq!((got.account_id, got.account_pin_missing, got.model.as_deref()), (None, true, Some("gpt-b")));
    assert_eq!(
        got.notes,
        ["[log:info] The Codex account pinned on this schedule no longer exists, so this session uses the Project's or the default account.\n"]
    );
    // An id of the other engine's table is no account of this one.
    let other = resolve(&db, "claude", "p1", Some("cx-1"), None, None).await.unwrap();
    assert_eq!((other.account_id, other.account_pin_missing, other.notes.len()), (None, true, 1));
}

/// The notes reach the Session's log: the start writes them into its fresh log buffer
/// (a line written before the start would be replaced by the new log file), first.
#[test]
fn the_start_puts_the_notes_in_its_fresh_log() {
    let start = include_str!("../commands/runs/start.rs").replace("\r\n", "\n");
    let fresh = start.find("let log_buf = Arc::new(TokioMutex::new(LogBuf::new()));").unwrap();
    let notes = start.find("for note in &payload.log_notes { log_buf.lock().await.push_str(note); }").unwrap();
    let moved = start.find("log_buf.lock().await.push_str(&moved.note());").unwrap();
    assert!(fresh < notes && notes < moved);
}

#[tokio::test]
async fn a_pinned_model_no_longer_offered_is_replaced_with_a_note() {
    let db = db().await;
    let got = resolve(&db, "claude", "p1", Some("ca-1"), Some(GONE), Some("max")).await.unwrap();
    assert_eq!(got.model.as_deref(), Some(OPUS));
    assert_eq!(got.model_replaced, Some(ModelReplaced { from: GONE.into(), to: OPUS.into() }));
    assert_eq!(got.notes, [format!("[log:info] Model {GONE} is no longer available, so this session continues with {OPUS}.\n")]);
    assert_eq!(got.effort.as_deref(), Some("max"), "the start lowers it with its own note");

    // Turned off in Settings › Model: replaced the same way.
    set(&db, crate::model_policy::SETTING, &format!(r#"{{"claude":["{OPUS}"],"codex":null}}"#)).await;
    let got = resolve(&db, "claude", "p1", None, Some("claude-opus-4-8"), None).await.unwrap();
    assert_eq!(got.model.as_deref(), Some(OPUS));
    assert_eq!(got.notes.len(), 1);
}

/// A pin on a Claude alias (from an import, or a save while the scan maps it): a
/// mapped alias fires on the id it maps to, with no note; one the scan does not map is
/// refused, so the firing fails with the coded error.
#[tokio::test]
async fn an_alias_pin_fires_on_its_mapped_id_and_an_unmapped_one_is_refused() {
    let db = memory_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    scanned_aliases(&db).await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/p1', 'c')").execute(&db).await.unwrap();
    let got = resolve(&db, "claude", "p1", None, Some("opus"), None).await.unwrap();
    assert_eq!((got.model.as_deref(), got.model_replaced, got.notes.len()), (Some(OPUS), None, 0));
    let refused = resolve(&db, "claude", "p1", None, Some("opusplan"), None).await.unwrap_err();
    assert!(refused.starts_with("session_model_unavailable: Model 'opusplan'"), "{refused}");
}

/// A save re-checks a changed pin the way its firing judges it: a mapped alias is kept
/// as stored, one the scan does not map is refused.
#[tokio::test]
async fn a_save_keeps_a_mapped_alias_pin_and_refuses_an_unmapped_one() {
    let db = memory_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    scanned_aliases(&db).await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/p1', 'c')").execute(&db).await.unwrap();
    let s = save(&db, pinned(None, Some("claude"), Some("ca-1"), Some("opus"), None), &now()).await.unwrap();
    // The account changes, so the model is checked again.
    let moved = save(&db, pinned(Some(&s.id), Some("claude"), None, Some("opus"), None), &now()).await.unwrap();
    assert_eq!(pins_of(&moved), (Some("claude"), None, Some("opus"), None));
    let unmapped = pinned(Some(&s.id), Some("claude"), None, Some("opusplan"), None);
    assert!(save(&db, unmapped, &now()).await.unwrap_err().starts_with("session_model_unavailable: Model 'opusplan'"));
}

async fn run_accounts(db: &Db, id: &str) -> (Option<String>, Option<String>, Option<String>) {
    sqlx::query_as("SELECT engine, claude_account_id, codex_account_id FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn the_run_row_carries_the_pinned_account_of_its_engine() {
    let db = db().await;
    let claude = resolve(&db, "claude", "p1", Some("ca-2"), None, None).await.unwrap();
    insert_run(&db, "r1", "p1", "claude", "t", &claude).await.unwrap();
    assert_eq!(run_accounts(&db, "r1").await, (Some("claude".into()), Some("ca-2".into()), None));
    let codex = resolve(&db, "codex", "p1", Some("cx-1"), None, None).await.unwrap();
    insert_run(&db, "r2", "p1", "codex", "t", &codex).await.unwrap();
    assert_eq!(run_accounts(&db, "r2").await, (Some("codex".into()), None, Some("cx-1".into())));
    let gone = resolve(&db, "claude", "p1", Some("ca-gone"), None, None).await.unwrap();
    insert_run(&db, "r3", "p1", "claude", "t", &gone).await.unwrap();
    assert_eq!(run_accounts(&db, "r3").await, (Some("claude".into()), None, None));
    // Deleted between the resolve and the insert: NULL, not a foreign key error.
    sqlx::query("DELETE FROM claude_accounts WHERE id = 'ca-2'").execute(&db).await.unwrap();
    insert_run(&db, "r4", "p1", "claude", "t", &claude).await.unwrap();
    assert_eq!(run_accounts(&db, "r4").await, (Some("claude".into()), None, None));
}

#[tokio::test]
async fn a_tick_and_run_now_fire_with_the_saved_pins() {
    let db = db().await;
    crate::commands::settings::set_setting(&db, "feature.orchestration.schedules", "true").await.unwrap();
    let s = save(&db, pinned(None, Some("claude"), Some("ca-2"), Some("claude-opus-4-8"), Some("high")), &Local::now()).await.unwrap();
    set_enabled(&db, &s.id, true, &Local::now()).await.unwrap();
    // `always`: a years-old slot still fires (the catch-up policy is not under test here).
    sqlx::query("UPDATE schedules SET next_run_at = '2020-01-01T00:00:00Z', catch_up = 'always' WHERE id = ?").bind(&s.id).execute(&db).await.unwrap();
    let seen: Arc<Mutex<Vec<Firing>>> = Arc::default();
    let record = |f: Firing| {
        seen.lock().unwrap().push(f);
        std::future::ready(Ok::<_, String>("run-1".to_string()))
    };
    assert_eq!(tick(&db, Local::now(), record).await.unwrap().fired, [s.id.clone()]);
    sqlx::query("UPDATE schedules SET last_run_id = NULL WHERE id = ?").bind(&s.id).execute(&db).await.unwrap();
    run_now_with(&db, &s.id, record).await.unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for f in seen.iter() {
        let got = (f.engine.as_deref(), f.account_id.as_deref(), f.model.as_deref(), f.effort.as_deref());
        assert_eq!(got, (Some("claude"), Some("ca-2"), Some("claude-opus-4-8"), Some("high")));
    }
}
