//! TR-06: detection at run end, arming, the single fire and its skips.

use super::*;
use crate::runs::limit_detect::{apply, detect, observe, Observed};
use serde_json::json;
use std::sync::{Arc, Mutex as StdMutex};

const T: &str = "2026-12-09T15:00:00Z";

fn t() -> DateTime<Utc> {
    parse(T).unwrap()
}

async fn db(runs: &[(&str, &str, &str)]) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'proj', '/tmp/p', '2026-01-01')")
        .execute(&db)
        .await
        .unwrap();
    for (id, engine, status) in runs {
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, status, created_at) VALUES (?, 'p', 'session', ?, ?, '2026-01-01')")
            .bind(id)
            .bind(engine)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
    }
    db
}

async fn armed(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT limit_resume_at FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

async fn armed_mode(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT limit_resume_mode FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

async fn setting(db: &Db, on: bool) {
    crate::commands::settings::set_setting(db, SETTING, if on { "true" } else { "false" }).await.unwrap();
}

/// A Claude turn the plan refused: init, the rejected event, the error result.
fn claude_rejected(run_id: &str, resets_at: Option<i64>) {
    observe(run_id, "claude", &json!({ "type": "system", "subtype": "init", "model": "m" }));
    let mut info = json!({ "status": "rejected", "rateLimitType": "five_hour" });
    if let Some(at) = resets_at {
        info["resetsAt"] = json!(at);
    }
    observe(run_id, "claude", &json!({ "type": "rate_limit_event", "rate_limit_info": info }));
    observe(run_id, "claude", &json!({ "type": "result", "subtype": "success", "is_error": true, "result": "You've hit your limit" }));
}

/// What the fake `send` got: run, text, the column while it ran, the mode.
type Sent = (String, String, Option<String>, String);

/// `tick` with no turn in flight and a `send` that records what it got and
/// what the column held while it ran.
async fn fire(db: &Db, now: DateTime<Utc>, reply: Result<(), String>) -> (Vec<(String, Outcome)>, Vec<Sent>) {
    let sent = Arc::new(StdMutex::new(Vec::new()));
    let out = tick(
        db,
        now,
        |_| async { false },
        |id, text, mode| {
            let (db, sent, reply) = (db.clone(), sent.clone(), reply.clone());
            async move {
                let during = armed(&db, &id).await;
                sent.lock().unwrap().push((id, text.to_string(), during, mode));
                reply
            }
        },
    )
    .await;
    let sent = sent.lock().unwrap().clone();
    (out, sent)
}

#[tokio::test]
async fn claude_rejected_event_arms_at_its_reset() {
    let db = db(&[("ac15", "claude", "failed")]).await;
    setting(&db, true).await;
    claude_rejected("ac15", Some(t().timestamp()));
    assert_eq!(settle_end(&db, "ac15", None, t()).await, Some(t()));
    assert_eq!(armed(&db, "ac15").await.as_deref(), Some(T));
}

#[tokio::test]
async fn setting_off_only_offers_the_reset() {
    let db = db(&[("ac16", "claude", "failed")]).await;
    claude_rejected("ac16", Some(t().timestamp()));
    assert_eq!(settle_end(&db, "ac16", None, t()).await, Some(t()));
    assert_eq!(armed(&db, "ac16").await, None);
    let info = info(&db, "ac16").await.unwrap();
    assert_eq!(info, LimitResumeInfo { resume_at: None, reset_at: Some(T.into()) });
}

#[tokio::test]
async fn a_due_arm_is_cleared_then_sent_once() {
    let db = db(&[("ac17", "claude", "failed")]).await;
    arm(&db, "ac17", t(), Some("plan")).await.unwrap();
    // Not yet due a minute after the reset.
    let (out, sent) = fire(&db, t() + Duration::from_secs(59), Ok(())).await;
    assert!(out.is_empty() && sent.is_empty());
    let (out, sent) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    assert_eq!(out, vec![("ac17".to_string(), Outcome::Sent)]);
    assert_eq!(sent, vec![("ac17".to_string(), MESSAGE.to_string(), None, "plan".to_string())]);
    assert_eq!(armed_mode(&db, "ac17").await, None);
    assert_eq!(MESSAGE, "Continue where you left off.");
    let (out, sent) = fire(&db, t() + Duration::from_secs(200), Ok(())).await;
    assert!(out.is_empty() && sent.is_empty());
}

#[tokio::test]
async fn a_send_archive_or_late_fire_sends_nothing_and_clears() {
    let db = db(&[("ac18-send", "claude", "failed"), ("ac18-arch", "claude", "failed"), ("ac18-late", "claude", "failed")]).await;
    for id in ["ac18-send", "ac18-arch", "ac18-late"] {
        arm(&db, id, t(), Some("plan")).await.unwrap();
    }
    crate::runs::auto_send::cancel_pending(&db, "ac18-send").await;
    assert_eq!(armed(&db, "ac18-send").await, None);
    sqlx::query("UPDATE runs SET archived_at = 'x' WHERE id = 'ac18-arch'").execute(&db).await.unwrap();

    let (mut out, sent) = fire(&db, t() + Duration::from_secs(25 * 3600), Ok(())).await;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(sent.is_empty(), "{sent:?}");
    assert_eq!(
        out,
        vec![
            ("ac18-arch".to_string(), Outcome::Skipped(Skip::Archived)),
            ("ac18-late".to_string(), Outcome::Skipped(Skip::TooLate)),
        ]
    );
    for id in ["ac18-arch", "ac18-late"] {
        assert_eq!(armed(&db, id).await, None);
    }
}

#[tokio::test]
async fn archive_tree_clears_the_arm() {
    let db = db(&[("ac18-tree", "claude", "done")]).await;
    arm(&db, "ac18-tree", t(), Some("plan")).await.unwrap();
    let registry = crate::runs::new_registry();
    crate::commands::run_archive::archive_tree(&db, &registry, "ac18-tree", "now").await.unwrap();
    assert_eq!(armed(&db, "ac18-tree").await, None);
}

#[tokio::test]
async fn a_budget_refusal_is_a_loud_skip() {
    let db = db(&[("ac19", "claude", "failed")]).await;
    arm(&db, "ac19", t(), Some("plan")).await.unwrap();
    let (out, sent) = fire(&db, t() + Duration::from_secs(61), Err("BUDGET_EXCEEDED: claude usage at 100%".into())).await;
    assert_eq!(sent.len(), 1);
    let skip = match &out[..] {
        [(id, Outcome::Skipped(skip))] if id == "ac19" => skip.clone(),
        other => panic!("{other:?}"),
    };
    assert!(matches!(skip, Skip::Budget(_)) && skip.loud() && skip.reason() == "budget");
    assert!(!Skip::Running.loud() && !Skip::Archived.loud() && !Skip::TooLate.loud());
    assert_eq!(armed(&db, "ac19").await, None);
}

#[tokio::test]
async fn an_arm_found_in_the_db_after_a_restart_fires() {
    let db = db(&[("ac20", "codex", "done")]).await;
    sqlx::query("UPDATE runs SET limit_resume_at = ?, limit_resume_mode = 'plan' WHERE id = 'ac20'")
        .bind(T)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(next_sleep(&db, t()).await, MAX_SLEEP.min(FIRE_DELAY));
    assert_eq!(next_sleep(&db, t() + Duration::from_secs(50)).await, Duration::from_secs(10));
    let (out, sent) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    assert_eq!(out, vec![("ac20".to_string(), Outcome::Sent)]);
    assert_eq!(sent.len(), 1);
    assert_eq!(next_sleep(&db, t()).await, MAX_SLEEP);
}

#[tokio::test]
async fn no_reset_anywhere_means_no_offer() {
    let db = db(&[("ac81", "claude", "failed"), ("ac81-codex", "codex", "failed")]).await;
    setting(&db, true).await;
    claude_rejected("ac81", None);
    assert_eq!(settle_end(&db, "ac81", None, t()).await, None);
    assert_eq!(info(&db, "ac81").await.unwrap(), LimitResumeInfo::default());
    // Codex 429 with neither a spent window nor a parsed time.
    observe("ac81-codex", "codex", &json!({ "type": "result", "is_error": true, "limit_blocked": true }));
    assert_eq!(settle_end(&db, "ac81-codex", None, t()).await, None);
    assert_eq!(info(&db, "ac81-codex").await.unwrap(), LimitResumeInfo::default());
}

#[tokio::test]
async fn a_quota_stop_arms_at_the_over_window_reset() {
    let db = db(&[("ac82", "claude", "cancelled")]).await;
    setting(&db, true).await;
    let reset = (Utc::now() + Duration::from_secs(3600)).to_rfc3339_opts(SecondsFormat::Secs, true);
    crate::commands::settings::set_setting(&db, "budget_5h_percent", "90").await.unwrap();
    let snapshot = json!({
        "rate_limits_available": true,
        "captured_at": Utc::now().to_rfc3339(),
        "windows": { "five_hour": { "utilization": 92.0, "resets_at": reset, "status": null } },
    });
    crate::commands::settings::set_setting(&db, "plan_usage", &snapshot.to_string()).await.unwrap();
    // Not blocked by the plan, and not a quota stop: nothing.
    assert_eq!(settle_end(&db, "ac82", None, Utc::now()).await, None);
    assert_eq!(settle_end(&db, "ac82", Some(crate::runs::quota_stop::END_REASON), Utc::now()).await, parse(&reset));
    assert_eq!(armed(&db, "ac82").await, Some(reset));
}

#[tokio::test]
async fn a_running_turn_at_fire_time_sends_nothing() {
    let db = db(&[("ac83", "claude", "running")]).await;
    arm(&db, "ac83", t(), Some("plan")).await.unwrap();
    let registry = crate::runs::new_registry();
    assert!(crate::runs::auto_send::turn_in_flight(&db, &registry, "ac83").await);
    let sent = Arc::new(StdMutex::new(0));
    let out = tick(
        &db,
        t() + Duration::from_secs(61),
        |id| {
            let (db, registry) = (db.clone(), registry.clone());
            async move { crate::runs::auto_send::turn_in_flight(&db, &registry, &id).await }
        },
        |_, _, _| {
            *sent.lock().unwrap() += 1;
            async { Ok(()) }
        },
    )
    .await;
    assert_eq!(out, vec![("ac83".to_string(), Outcome::Skipped(Skip::Running))]);
    assert_eq!(*sent.lock().unwrap(), 0);
    assert_eq!(armed(&db, "ac83").await, None);
}

#[tokio::test]
async fn two_arms_are_one_arm_and_one_send() {
    let db = db(&[("ac84", "claude", "failed")]).await;
    setting(&db, true).await;
    claude_rejected("ac84", Some(t().timestamp()));
    settle_end(&db, "ac84", None, t()).await;
    // The click after the setting armed it, then a second click.
    arm(&db, "ac84", offer("ac84").unwrap(), Some("plan")).await.unwrap();
    arm(&db, "ac84", offer("ac84").unwrap(), Some("plan")).await.unwrap();
    assert_eq!(armed(&db, "ac84").await.as_deref(), Some(T));
    let (_, first) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    let (_, second) = fire(&db, t() + Duration::from_secs(62), Ok(())).await;
    assert_eq!((first.len(), second.len()), (1, 0));
}

#[tokio::test]
async fn a_plan_run_with_a_wider_default_continues_in_plan() {
    let db = db(&[("h2-claude", "claude", "failed"), ("h2-codex", "codex", "failed")]).await;
    setting(&db, true).await;
    crate::commands::settings::set_setting(&db, "default_permission_mode", "bypassPermissions").await.unwrap();
    sqlx::query("UPDATE projects SET default_permission_mode = 'acceptEdits' WHERE id = 'p'").execute(&db).await.unwrap();
    // Claude: the mode its sidecar was launched in.
    crate::runs::auto_send::note_launch("h2-claude", "plan");
    claude_rejected("h2-claude", Some(t().timestamp()));
    settle_end(&db, "h2-claude", None, t()).await;
    assert_eq!(armed_mode(&db, "h2-claude").await.as_deref(), Some("plan"));
    // Codex: the mode its last turn ran in wins over the launch (a chip change on a live thread).
    crate::runs::auto_send::note_launch("h2-codex", "acceptEdits");
    sqlx::query("UPDATE runs SET codex_ran_mode = 'plan' WHERE id = 'h2-codex'").execute(&db).await.unwrap();
    assert_eq!(crate::runs::auto_send::ran_mode(&db, "h2-codex").await.as_deref(), Some("plan"));
    arm(&db, "h2-codex", t(), crate::runs::auto_send::ran_mode(&db, "h2-codex").await.as_deref()).await.unwrap();

    let (mut out, mut sent) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    sent.sort();
    assert_eq!(out, vec![("h2-claude".to_string(), Outcome::Sent), ("h2-codex".to_string(), Outcome::Sent)]);
    assert_eq!(sent.iter().map(|s| s.3.as_str()).collect::<Vec<_>>(), ["plan", "plan"]);
}

#[tokio::test]
async fn an_unknown_mode_is_a_loud_skip_never_a_default() {
    let db = db(&[("h2-unknown", "claude", "failed")]).await;
    setting(&db, true).await;
    assert_eq!(crate::runs::auto_send::ran_mode(&db, "h2-unknown").await, None);
    claude_rejected("h2-unknown", Some(t().timestamp()));
    settle_end(&db, "h2-unknown", None, t()).await;
    assert_eq!(armed(&db, "h2-unknown").await.as_deref(), Some(T));
    assert_eq!(armed_mode(&db, "h2-unknown").await, None);
    let (out, sent) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    assert!(sent.is_empty(), "{sent:?}");
    assert_eq!(out, vec![("h2-unknown".to_string(), Outcome::Skipped(Skip::ModeUnknown))]);
    assert!(Skip::ModeUnknown.loud());
}

#[tokio::test]
async fn a_run_whose_project_is_in_the_trash_does_not_fire() {
    let db = db(&[("m1", "claude", "failed")]).await;
    arm(&db, "m1", t(), Some("plan")).await.unwrap();
    sqlx::query("UPDATE projects SET deleted_at = '2026-12-09T16:00:00Z' WHERE id = 'p'").execute(&db).await.unwrap();
    let (out, sent) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    assert!(sent.is_empty(), "{sent:?}");
    assert_eq!(out, vec![("m1".to_string(), Outcome::Skipped(Skip::Trashed))]);
    assert_eq!(armed(&db, "m1").await, None);
}

#[tokio::test]
async fn a_turn_the_user_started_meanwhile_is_a_silent_skip() {
    let db = db(&[("l3", "claude", "failed")]).await;
    arm(&db, "l3", t(), Some("plan")).await.unwrap();
    let (out, _) = fire(&db, t() + Duration::from_secs(61), Err(crate::runs::auto_send::RUNNING.into())).await;
    assert_eq!(out, vec![("l3".to_string(), Outcome::Skipped(Skip::Running))]);
    assert!(!Skip::Running.loud());
}

#[tokio::test]
async fn a_reset_is_auto_armed_once_and_a_far_one_is_not_believed() {
    let db = db(&[("l2", "claude", "failed"), ("l2-far", "claude", "failed")]).await;
    setting(&db, true).await;
    crate::runs::auto_send::note_launch("l2", "plan");
    claude_rejected("l2", Some(t().timestamp()));
    settle_end(&db, "l2", None, t()).await;
    let (out, _) = fire(&db, t() + Duration::from_secs(61), Ok(())).await;
    assert_eq!(out, vec![("l2".to_string(), Outcome::Sent)]);
    // The plan rejects the continue with the same (stale) reset: offered, not re-armed.
    claude_rejected("l2", Some(t().timestamp()));
    assert_eq!(settle_end(&db, "l2", None, t()).await, Some(t()));
    assert_eq!(armed(&db, "l2").await, None);
    assert_eq!(info(&db, "l2").await.unwrap().reset_at.as_deref(), Some(T));
    // A reset weeks away is no reset.
    let far = Utc::now() + Duration::from_secs(30 * 24 * 3600);
    claude_rejected("l2-far", Some(far.timestamp()));
    assert_eq!(settle_end(&db, "l2-far", None, t()).await, None);
    assert_eq!(armed(&db, "l2-far").await, None);
}

/// A reset already more than [`MAX_LATE`] old is offered, never armed (the
/// arm could only be skipped as too late); an hour-old one still arms.
#[tokio::test]
async fn a_reset_past_the_late_limit_is_offered_not_armed() {
    let db = db(&[("fu17-old", "claude", "failed"), ("fu17-hour", "claude", "failed")]).await;
    setting(&db, true).await;
    let now = Utc::now();
    let old = parse(&fmt(now - Duration::from_secs(25 * 3600))).unwrap();
    claude_rejected("fu17-old", Some(old.timestamp()));
    assert_eq!(settle_end(&db, "fu17-old", None, now).await, Some(old));
    assert_eq!(armed(&db, "fu17-old").await, None);
    assert_eq!(info(&db, "fu17-old").await.unwrap().reset_at, Some(fmt(old)));
    let hour = parse(&fmt(now - Duration::from_secs(3600))).unwrap();
    claude_rejected("fu17-hour", Some(hour.timestamp()));
    assert_eq!(settle_end(&db, "fu17-hour", None, now).await, Some(hour));
    assert_eq!(armed(&db, "fu17-hour").await, Some(fmt(hour)));
}

/// `fired()` keeps a reset only while an arm for it could still send: one
/// more than [`MAX_LATE`] old goes when the next continue is recorded, and an
/// arm for it would be a silent too-late skip, so it cannot fire twice.
#[test]
fn old_fired_resets_are_forgotten_and_could_not_fire() {
    let now = t();
    let mut fired = HashMap::from([
        ("a".to_string(), now - Duration::from_secs(25 * 3600)),
        ("b".to_string(), now - Duration::from_secs(3600)),
        ("c".to_string(), now - MAX_LATE),
    ]);
    forget_old_fired(&mut fired, now);
    let mut kept: Vec<_> = fired.keys().cloned().collect();
    kept.sort();
    assert_eq!(kept, ["b", "c"]);
    let arm = ArmRow { at: now - Duration::from_secs(25 * 3600), archived: false, trashed: false, mode: Some("default".into()) };
    assert_eq!(fire_decision(&arm, false, now), Err(Skip::TooLate));
    assert!(!Skip::TooLate.loud());
}

/// The body of `fn <name>` in `src` (up to the next `\n}\n`). A Windows checkout has CRLF.
fn body(src: &str, name: &str) -> String {
    let src = src.replace("\r\n", "\n");
    let start = src.find(name).unwrap_or_else(|| panic!("{name}"));
    let rest = &src[start..];
    rest[..rest.find("\n}\n").unwrap()].to_string()
}

#[test]
fn every_send_path_and_the_archive_cancel_the_arm() {
    let send = include_str!("../commands/runs/send.rs");
    const HOOK: &str = "crate::runs::auto_send::cancel_pending(";
    for name in ["pub(crate) async fn send_user_message_inner(", "pub(crate) async fn steer_run_as("] {
        let b = body(send, name);
        assert_eq!(b.matches(HOOK).count(), 1, "{name}");
        // After the budget guard: a refused send cancels nothing.
        assert!(b.find("enforce_budget(").unwrap() < b.find(HOOK).unwrap(), "{name}");
    }
    // `steer_run_inner` and the `steer_run` command both go through `steer_run_as`.
    assert!(body(send, "pub(crate) async fn steer_run_inner(").contains("steer_run_as("));
    // The mode the run ran in is the one pinned with the arm.
    let own = include_str!("limit_resume.rs");
    let arm_cmd = body(own, "pub async fn arm_limit_resume(");
    assert!(arm_cmd.contains("arm(db.inner(), &run_id, at, Some(mode.as_str()))"));
    let archive = include_str!("../commands/run_archive.rs");
    assert!(body(archive, "pub(crate) async fn archive_tree(").contains(HOOK));
    // A rewind (once its checks passed) and a fork of the run are the user acting on it too.
    let rewind = body(include_str!("rewind.rs"), "pub(crate) async fn rewind(");
    assert!(rewind.find("\"log_changed\"").unwrap() < rewind.find(HOOK).unwrap());
    assert!(body(include_str!("fork_core.rs"), "pub(crate) async fn fork_at(").contains(HOOK));
}

#[test]
fn a_resume_uses_the_ran_mode_never_the_defaults() {
    const NOTE: &str = "crate::runs::auto_send::note_launch(";
    let start = include_str!("../commands/runs/start.rs");
    assert!(start.find("let permission_mode = resolve_permission_mode(").unwrap() < start.find(NOTE).unwrap());
    let resume = include_str!("../commands/runs/resume.rs");
    assert!(resume.find("let permission_mode = resolve_permission_mode(").unwrap() < resume.find(NOTE).unwrap());
    let send = body(include_str!("auto_send.rs"), "pub async fn send(");
    assert!(!send.contains("last_mode") && send.contains("mode.ok_or_else(|| MODE_UNKNOWN.to_string())?"));
    // The continue passes the mode pinned with the arm.
    assert!(body(include_str!("limit_resume.rs"), "pub fn start(").contains("auto_send::send(&app, &id, text, Some(mode))"));
}

#[test]
fn the_commands_are_registered_and_the_column_never_travels() {
    let handlers = include_str!("../handlers.rs");
    for name in ["arm_limit_resume", "cancel_limit_resume", "get_limit_resume"] {
        assert!(handlers.contains(&format!("runs::limit_resume::{name},")), "{name}");
    }
    assert!(crate::commands::settings::is_portable_setting(SETTING));
    for src in [include_str!("../commands/run_archive_backup.rs"), include_str!("../commands/settings_backup.rs")] {
        assert!(!src.contains("limit_resume_at") && !src.contains("limit_resume_mode"));
    }
}

#[test]
fn detection_order_per_engine() {
    let at = |s: i64| DateTime::from_timestamp(s, 0).unwrap();
    // Claude: the text's epoch when the event has no time; an `allowed` event lifts a rejection.
    let mut o = Observed::default();
    apply(&mut o, "claude", &json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "rejected" } }));
    apply(&mut o, "claude", &json!({ "type": "result", "is_error": true, "result": "Claude AI usage limit reached|1765292400" }));
    assert_eq!(detect(&o, "claude", None, None), Some(at(1765292400)));
    apply(&mut o, "claude", &json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "allowed" } }));
    assert!(!o.rejected && o.text_limit);
    // A turn that ends well forgets it all.
    apply(&mut o, "claude", &json!({ "type": "result", "is_error": false, "result": "ok" }));
    assert_eq!(o, Observed::default());
    // An unrelated error is no block.
    apply(&mut o, "claude", &json!({ "type": "result", "is_error": true, "result": "API Error: 500" }));
    assert!(!o.blocked());

    // Codex: the spent window first, then the parsed "Try again at".
    let mut c = Observed::default();
    apply(&mut c, "codex", &json!({ "type": "result", "is_error": true, "limit_blocked": true, "limit_resets_at": "2026-12-09T15:37:00.000Z" }));
    let parsed = parse("2026-12-09T15:37:00Z");
    assert_eq!(detect(&c, "codex", None, None), parsed);
    let spent = Window { full: true, is_over: true, reset: Some(t()) };
    assert_eq!(detect(&c, "codex", None, Some(&spent)), Some(t()));
    let half = Window { full: false, is_over: false, reset: Some(t()) };
    assert_eq!(detect(&c, "codex", None, Some(&half)), parsed);
}

/// FU-58: a completed turn flagged only for auto-mode skips ended well, so it
/// clears an earlier limit block; a usage-limit error next to a skip does not.
#[test]
fn an_auto_mode_only_result_clears_a_limit_block() {
    use crate::runs::auto_mode_unchecked::{sample, SKIP};
    let limit = json!({ "type": "result", "is_error": true, "result": "Claude AI usage limit reached|1765292400" });
    let mut o = Observed::default();
    apply(&mut o, "claude", &limit);
    assert!(o.blocked());
    apply(&mut o, "claude", &sample("success", &[SKIP]));
    assert_eq!(o, Observed::default());
    // Mixed: still an error turn, its text read for a limit as before.
    apply(&mut o, "claude", &limit);
    let mut mixed = sample("success", &[SKIP, "other"]);
    mixed["result"] = json!("Claude AI usage limit reached|1765292400");
    apply(&mut o, "claude", &mixed);
    assert!(o.blocked() && o.text_limit);
}

/// An automatic send (a continue, a `/compact`) that finds a turn running is
/// refused, never queued: queued, it would run right after the user's turn.
#[test]
fn an_automatic_send_never_queues_behind_a_turn() {
    assert!(!crate::runs::auto_send::is_automatic());
    let send = body(include_str!("auto_send.rs"), "pub async fn send(");
    assert!(send.contains("AUTOMATIC.scope((), message).await"));
    let inner = body(include_str!("../commands/runs/send.rs"), "pub(crate) async fn send_user_message_inner(");
    let refuse = "if gate.busy && crate::runs::auto_send::is_automatic() {\n            return Err(crate::runs::auto_send::RUNNING.to_string());";
    assert!(inner.find(refuse).unwrap() < inner.find("gate.queued.push_back(").unwrap());
}
