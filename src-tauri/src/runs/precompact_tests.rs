//! TR-16: the schedule (single owner, fake clock), its cancels and the
//! blocking conditions of the send.

use super::*;
use serde_json::json;

/// `on_setting_changed` clears every run's schedule: tests that read the map
/// take turns.
static MAP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn t() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-10T09:00:00Z").unwrap().with_timezone(&Utc)
}

fn minutes(n: i64) -> chrono::Duration {
    chrono::Duration::minutes(n)
}

fn big(ttl: Option<Duration>) -> Observed {
    Observed { context: 250_000, ttl, compacted: false, last_request: Some(t()) }
}

fn end(observed: Observed) -> TurnEnd {
    TurnEnd { setting_on: true, claude: true, interactive: true, observed, auto_compact: false, failed: false }
}

fn assistant(usage: Value, parent: Value) -> Value {
    json!({ "type": "assistant", "parent_tool_use_id": parent, "message": { "usage": usage } })
}

fn usage_1h(input: u64) -> Value {
    json!({
        "input_tokens": input, "output_tokens": 1_000,
        "cache_read_input_tokens": 150_000, "cache_creation_input_tokens": 50_000,
        "cache_creation": { "ephemeral_1h_input_tokens": 50_000, "ephemeral_5m_input_tokens": 0 }
    })
}

/// Every condition holds: the send goes out.
fn ok_facts() -> Facts {
    Facts {
        setting_on: true,
        limit_armed: false,
        archived: false,
        trashed: false,
        cache_expired: false,
        in_flight: false,
        pending_permission: false,
        background_tasks: false,
        context: 250_000,
        warn_tier_on: true,
        quota_warn: false,
        guard_over: false,
    }
}

#[test]
fn every_condition_alone_blocks_the_send_with_its_reason() {
    assert_eq!(decide(&ok_facts()), Ok(()));
    let cases: [(fn(&mut Facts), Skip); 10] = [
        (|f| f.setting_on = false, Skip::SettingOff),
        (|f| f.limit_armed = true, Skip::LimitArmed),
        (|f| f.archived = true, Skip::Archived),
        (|f| f.trashed = true, Skip::Trashed),
        (|f| f.cache_expired = true, Skip::Expired),
        (|f| f.in_flight = true, Skip::Running),
        (|f| f.pending_permission = true, Skip::PendingPermission),
        (|f| f.background_tasks = true, Skip::BackgroundTask),
        (|f| f.context = CONTEXT_MIN - 1, Skip::SmallContext),
        (|f| f.quota_warn = true, Skip::Budget),
    ];
    for (flip, skip) in cases {
        let mut f = ok_facts();
        flip(&mut f);
        assert_eq!(decide(&f), Err(skip), "{}", skip.reason());
    }
    let mut at_min = ok_facts();
    at_min.context = CONTEXT_MIN;
    assert_eq!(decide(&at_min), Ok(()));
}

#[test]
fn the_budget_uses_the_warn_tier_or_falls_back_to_the_block_tier() {
    let with = |warn_tier_on, quota_warn, guard_over| decide(&Facts { warn_tier_on, quota_warn, guard_over, ..ok_facts() });
    // Warn tier set and reached.
    assert_eq!(with(true, true, false), Err(Skip::Budget));
    // Warn tier off: the block tier decides (D-B6).
    assert_eq!(with(false, false, true), Err(Skip::Budget));
    assert_eq!(with(false, false, false), Ok(()));
    assert_eq!(with(false, true, false), Ok(()));
    // Past the block tier, whatever the warn tier says.
    assert_eq!(with(true, false, true), Err(Skip::Budget));
}

#[test]
fn due_is_two_minutes_before_the_cache_expires() {
    assert_eq!(due_at(t(), Some(TTL_1H)), Some(t() + minutes(58)));
    assert_eq!(due_at(t(), Some(TTL_5M)), Some(t() + minutes(3)));
    assert_eq!(due_at(t(), None), None);
    let due = t() + minutes(58);
    assert!(!cache_expired(due, due));
    assert!(!cache_expired(due, due + chrono::Duration::seconds(119)));
    assert!(cache_expired(due, due + minutes(2)));
}

#[tokio::test]
async fn setting_off_codex_worker_unattended_or_unknown_ttl_schedule_nothing() {
    let _map = MAP.lock().await;
    let run = "precompact-none";
    let cases = [
        TurnEnd { setting_on: false, ..end(big(Some(TTL_1H))) },
        TurnEnd { claude: false, ..end(big(Some(TTL_1H))) },
        TurnEnd { interactive: false, ..end(big(Some(TTL_1H))) },
        // The plan quota refused the turn (an error `result`): no cache to keep warm.
        TurnEnd { failed: true, ..end(big(Some(TTL_1H))) },
        end(big(None)),
    ];
    for case in cases {
        assert_eq!(on_turn_end_with(run, &case), None);
        assert!(!pending().lock().unwrap().contains_key(run));
    }
    assert!(!is_interactive(Some("worker"), false));
    assert!(!is_interactive(None, true));
    assert!(!is_interactive(Some("conductor"), true));
    assert!(is_interactive(None, false));
    assert!(is_interactive(Some("conductor"), false));
}

/// FU-58: a completed turn the CLI flagged only for auto-mode skips keeps the
/// cache warm like any good turn; a real error next to them does not.
#[tokio::test]
async fn an_auto_mode_only_result_still_schedules() {
    use crate::runs::auto_mode_unchecked::{result_failed, sample, SKIP};
    let _map = MAP.lock().await;
    let run = "precompact-auto-mode-only";
    let skips = TurnEnd { failed: result_failed(&sample("success", &[SKIP])), ..end(big(Some(TTL_1H))) };
    assert!(on_turn_end_with(run, &skips).is_some());
    let mixed = TurnEnd { failed: result_failed(&sample("success", &[SKIP, "API Error: 500"])), ..end(big(Some(TTL_1H))) };
    assert_eq!(on_turn_end_with(run, &mixed), None);
    cancel(run);
}

#[tokio::test]
async fn a_send_to_the_run_cancels_the_schedule() {
    let _map = MAP.lock().await;
    let run = "precompact-cancel";
    let entry = on_turn_end_with(run, &end(big(Some(TTL_1H)))).unwrap();
    assert_eq!(entry.due, t() + minutes(58));
    // The user sends at T + 30 min: `send_user_message_inner` runs the shared hook.
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    crate::runs::auto_send::cancel_pending(&db, run).await;
    assert_eq!(take_if_current(run, entry.token), None);
}

#[tokio::test]
async fn the_next_turn_replaces_the_schedule_so_only_one_sends() {
    let _map = MAP.lock().await;
    let run = "precompact-replace";
    let first = on_turn_end_with(run, &end(big(Some(TTL_1H)))).unwrap();
    let later = Observed { last_request: Some(t() + minutes(10)), ..big(Some(TTL_5M)) };
    let second = on_turn_end_with(run, &end(later)).unwrap();
    assert_ne!(first.token, second.token);
    assert_eq!(pending().lock().unwrap().iter().filter(|(k, _)| k.as_str() == run).count(), 1);
    // The first sleeper wakes and finds it lost; the second sends once.
    assert_eq!(take_if_current(run, first.token), None);
    assert_eq!(take_if_current(run, second.token), Some(second));
    assert_eq!(take_if_current(run, second.token), None);
}

#[tokio::test]
async fn a_compact_turn_schedules_nothing_and_the_next_turn_does() {
    let _map = MAP.lock().await;
    let run = "precompact-compact-turn";
    observe(run, "claude", &assistant(usage_1h(100), Value::Null));
    observe(run, "claude", &json!({ "type": "system", "subtype": "compact_boundary" }));
    let seen = end_turn_observed(run);
    assert!(seen.compacted);
    assert_eq!(on_turn_end_with(run, &end(seen)), None);
    // The turn after it writes the cache again and is scheduled.
    observe(run, "claude", &assistant(usage_1h(100), Value::Null));
    let seen = end_turn_observed(run);
    assert!(!seen.compacted);
    assert!(on_turn_end_with(run, &end(seen)).is_some());
    cancel(run);
}

#[test]
fn observe_reads_the_main_thread_context_and_keeps_the_ttl() {
    let run = "precompact-observe";
    observe(run, "claude", &assistant(usage_1h(9_000), Value::Null));
    let seen = end_turn_observed(run);
    assert_eq!((seen.context, seen.ttl, seen.compacted), (210_000, Some(TTL_1H), false));
    assert!(seen.last_request.is_some());
    // A subagent's request is not the session's context.
    observe(run, "claude", &assistant(json!({ "input_tokens": 5 }), json!("toolu_1")));
    // A request that only read the cache keeps the lifetime.
    observe(run, "claude", &assistant(json!({ "input_tokens": 10, "cache_read_input_tokens": 220_000 }), Value::Null));
    let seen = end_turn_observed(run);
    assert_eq!((seen.context, seen.ttl, seen.compacted), (220_010, Some(TTL_1H), false));
    // Codex: nothing observed.
    observe("precompact-codex", "codex", &assistant(usage_1h(1), Value::Null));
    assert_eq!(end_turn_observed("precompact-codex"), Observed::default());
}

#[tokio::test]
async fn turning_the_setting_off_drops_every_schedule() {
    let _map = MAP.lock().await;
    let a = on_turn_end_with("precompact-off-a", &end(big(Some(TTL_1H)))).unwrap();
    let b = on_turn_end_with("precompact-off-b", &end(big(Some(TTL_5M)))).unwrap();
    on_setting_changed("another_key", "false");
    on_setting_changed(SETTING, "true");
    assert!(is_current("precompact-off-a", a.token));
    on_setting_changed(SETTING, "false");
    assert!(!is_current("precompact-off-a", a.token));
    assert!(!is_current("precompact-off-b", b.token));
}

/// Memory only: nothing written to the database, nothing restored at start-up.
#[test]
fn the_schedule_is_never_persisted_or_reloaded() {
    let src = include_str!("precompact.rs");
    let code = src.split("#[cfg(test)]").next().unwrap();
    for write in ["INSERT", "UPDATE", "DELETE", "REPLACE"] {
        assert!(!code.contains(write), "{write}");
    }
    assert!(!include_str!("../lib.rs").contains("precompact"));
}

#[test]
fn the_mark_is_one_json_record() {
    let v: Value = serde_json::from_str(line(t()).trim_end()).unwrap();
    assert_eq!(v, json!({ "type": MARKER, "at": "2026-12-10T09:00:00Z" }));
    assert!(line(t()).ends_with('\n'));
}

/// `gather` on a real row: a run whose project is in the Trash counts as
/// trashed, and a TR-06 arm on the run is seen (so the `/compact` cannot cancel it).
#[tokio::test]
async fn gather_sees_a_trashed_project_and_a_limit_arm() {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, engine, status, created_at) VALUES ('pc-g', 'p', 'session', 'claude', 'done', '2026-01-01')")
        .execute(&db)
        .await
        .unwrap();
    let registry = crate::runs::new_registry();
    let entry = Pending { token: 0, due: t(), context: 250_000 };
    let facts = gather(&db, &registry, "pc-g", &entry, t()).await;
    assert!(!facts.trashed && !facts.limit_armed);
    crate::runs::limit_resume::arm(&db, "pc-g", t(), Some("plan")).await.unwrap();
    sqlx::query("UPDATE projects SET deleted_at = '2026-12-09T16:00:00Z' WHERE id = 'p'").execute(&db).await.unwrap();
    let facts = gather(&db, &registry, "pc-g", &entry, t()).await;
    assert!(facts.trashed && facts.limit_armed);
}

/// A `/compact` that must resume the session does so in the mode it ran in,
/// never in the (maybe wider) project or global default.
#[test]
fn a_resume_for_the_compact_uses_the_ran_mode() {
    let src = include_str!("precompact.rs").replace("\r\n", "\n");
    let fire = &src[src.find("async fn fire(").unwrap()..];
    let fire = &fire[..fire.find("\n}\n").unwrap()];
    assert!(fire.contains("auto_send::ran_mode(") && fire.contains("auto_send::send(app, run_id, COMMAND, mode)"));
}

/// The anchor is the last main-thread request: a turn that made none (a
/// local `/cost`, a failed request) schedules for the same time as before.
#[tokio::test]
async fn a_turn_without_a_request_keeps_the_due_time() {
    let _map = MAP.lock().await;
    let run = "precompact-anchor";
    let mut o = Observed::default();
    apply(&mut o, &assistant(usage_1h(100), Value::Null), t());
    let first = on_turn_end_with(run, &end(o)).unwrap();
    assert_eq!(first.due, t() + minutes(58));
    // Fifty minutes later a turn ends with no request of its own.
    apply(&mut o, &json!({ "type": "result", "is_error": false, "result": "Total cost: $1.20" }), t() + minutes(50));
    let second = on_turn_end_with(run, &end(o)).unwrap();
    assert_eq!(second.due, first.due);
    // A subagent's request does not move it either.
    apply(&mut o, &assistant(usage_1h(5), json!("toolu_1")), t() + minutes(51));
    assert_eq!(o.last_request, Some(t()));
    // No main-thread request ever: nothing to anchor on.
    assert_eq!(on_turn_end_with(run, &end(Observed { last_request: None, ..big(Some(TTL_1H)) })), None);
    cancel(run);
}

/// The turn of the app's own `/compact` schedules nothing, even when it
/// failed (no `compact_boundary`): a failing compaction cannot repeat hourly
/// on a cold cache.
#[tokio::test]
async fn the_app_s_own_compact_turn_never_reschedules() {
    let _map = MAP.lock().await;
    let run = "precompact-own-turn";
    assert!(set_auto_turn(run, true));
    let failed_compact = TurnEnd { auto_compact: set_auto_turn(run, false), ..end(big(Some(TTL_1H))) };
    assert!(failed_compact.auto_compact && !failed_compact.observed.compacted);
    assert_eq!(on_turn_end_with(run, &failed_compact), None);
    // The flag is consumed: the user's next turn schedules again.
    assert!(!set_auto_turn(run, false));
    assert!(on_turn_end_with(run, &end(big(Some(TTL_1H)))).is_some());
    cancel(run);
    let src = include_str!("precompact.rs");
    let fire = &src[src.find("async fn fire(").unwrap()..];
    assert!(fire.find("set_auto_turn(run_id, true)").unwrap() < fire.find("auto_send::send(").unwrap());
    assert!(src.contains("let auto_compact = set_auto_turn(run_id, false);"));
}

/// What the stream told about a run is dropped when its sidecar ends.
#[test]
fn a_run_end_forgets_what_was_observed() {
    let run = "precompact-forget";
    observe(run, "claude", &assistant(usage_1h(9_000), Value::Null));
    assert!(observed().lock().unwrap().contains_key(run));
    forget_observed(run);
    assert!(!observed().lock().unwrap().contains_key(run));
    let tail = include_str!("sidecar/drain_tail.rs");
    assert!(tail.contains("crate::runs::precompact::forget_observed(&run_id);"));
}

/// The app's `/compact` resumed the sidecar and it died before its `result`:
/// the user's next turn after a relaunch is not taken for the app's own.
#[test]
fn a_run_end_clears_the_own_compact_flag() {
    let run = "precompact-forget-auto";
    set_auto_turn(run, true);
    forget_observed(run);
    assert!(!auto_turns().lock().unwrap().contains(run));
}
