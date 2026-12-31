//! The schedule loop: every 30 s, while [`FEATURE`] is on, fire each enabled
//! schedule that came due. It reads the switch on
//! every tick, so turning it off stops the firing within one tick; the
//! [`on_features_changed`] hook only moves the slots on when it comes back.
//!
//! Per due schedule, in this order:
//! 1. claim it: move `next_run_at` on from now (switch a `once` off) before
//!    anything runs, so a slow start cannot make the next tick fire it again,
//!    and however many slots were missed (app closed, machine asleep) it runs
//!    once, for the latest — the "wake-up" catch-up of AWOG `schedules/cron.ts` —
//!    unless its [`catch_up`] policy records them as missed instead;
//! 2. skip it (`last_status = 'skipped'`) while the session it opened last
//!    time is still running;
//! 3. fire: open a new session in its project and start it with the prompt
//!    through `start_run_inner`, as the Start button would.
//!
//! A start that fails is announced once for its slot ([`FAILED_EVENT`] for
//! the desktop notification, `RemoteRunEvent::ScheduleFailed` for the phone
//! push); a skip only when it is the second in a row ([`super::blocked`]).
//! The claim in step 1 already moved the slot on, so the
//! next tick does not try, or announce, the same slot again.
//!
//! A database error on one schedule (moving, claiming, checking, recording) is
//! logged and the tick goes on with the next one.
//!
//! A slot still ahead is moved when the machine's zone changed since it was
//! worked out ([`on_this_clock`]).

use super::catch_up;
use super::firings::{self, Status};
use super::{next_run, parse_stamp, stamp, Timing, CHANGED_EVENT, FEATURE};
use crate::db::Db;
use crate::features::{self, apply::Change};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde::Serialize;
use std::future::Future;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const TICK: Duration = Duration::from_secs(30);
const FIRST_TICK: Duration = Duration::from_secs(20);
/// `last_message` is shown in a list row.
const MAX_MESSAGE_CHARS: usize = 500;
/// Coded skip messages (the screen translates them); no run id on screen.
const STILL_RUNNING: &str = "schedule_last_running: The session this schedule opened last time is still running.";
const CHECK_FAILED: &str = "schedule_last_check_failed: Could not check whether the last session is still running.";
/// Emitted per schedule that came due but could not start its session; the
/// frontend shows the desktop notification (`desktop_notify.schedule`).
pub const FAILED_EVENT: &str = "schedule:failed";

/// What firing one schedule needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Firing {
    pub schedule_id: String,
    pub project_id: String,
    pub name: String,
    pub prompt: String,
    pub engine: Option<String>,
    /// The schedule's pins ([`super::pins`]), as saved.
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: String,
}

/// A schedule whose session did not start: the [`FAILED_EVENT`] payload.
/// `message` is the reason, as stored in `last_message`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FailedStart {
    pub schedule_id: String,
    pub name: String,
    pub message: String,
    /// This failure switched the schedule off ([`super::pause`]).
    pub paused: bool,
}

/// Schedule ids by outcome, for tests and the log; a failed start also
/// carries what its notification says.
#[derive(Debug, Default, PartialEq)]
pub struct TickResult {
    /// Slots moved to the machine's new zone.
    pub moved: Vec<String>,
    pub fired: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<FailedStart>,
    /// Too late for their [`catch_up`] policy: recorded as missed, none fired.
    pub missed: Vec<String>,
    /// Skips that made it twice in a row (one entry also in `skipped`).
    pub blocked: Vec<super::blocked::BlockedSchedule>,
}

impl TickResult {
    fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.fired.is_empty() && self.skipped.is_empty() && self.failed.is_empty() && self.missed.is_empty()
    }
}

/// One pass at `now`. `fire` opens and starts the session and returns its
/// run id. Nothing is read beyond the switch while [`FEATURE`] is off.
pub async fn tick<Tz: TimeZone, F, Fut>(db: &Db, now: DateTime<Tz>, mut fire: F) -> Result<TickResult, String>
where
    F: FnMut(Firing) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let mut out = TickResult::default();
    if !features::is_on(db, FEATURE).await {
        return Ok(out);
    }
    let now_utc = now.with_timezone(&Utc);
    for s in super::list_for_runner(db).await? {
        if !s.enabled || s.proposed {
            continue;
        }
        let Some(stored) = s.next_run_at.as_deref().and_then(parse_stamp) else { continue };
        let due = on_this_clock(s.timing.as_ref(), stored, &now);
        if due > now_utc {
            if due != stored {
                // Conditional like the claim below: a switch-off or an edit in between wins.
                let moved = sqlx::query(
                    "UPDATE schedules SET next_run_at = ?
                     WHERE id = ? AND enabled = 1 AND proposed = 0 AND next_run_at = ? AND deleted_at IS NULL",
                )
                .bind(stamp(due))
                .bind(&s.id)
                .bind(&s.next_run_at)
                .execute(db)
                .await;
                // One schedule's failed write must not drop the rest of the tick;
                // the slot stays as it was and the next tick tries again.
                let moved = match moved {
                    Ok(r) => r.rows_affected() == 1,
                    Err(e) => {
                        tracing::warn!(event = "schedule_move_failed", schedule_id = %s.id, error = %e);
                        false
                    }
                };
                if moved {
                    out.moved.push(s.id);
                }
            }
            continue;
        }
        let next = s.timing.as_ref().and_then(|t| next_run(t, &now));
        // Conditional on the row read above: a switch-off, an edit or a move to
        // the Trash in between wins.
        let claimed = sqlx::query(
            "UPDATE schedules SET next_run_at = ?, enabled = ?, updated_at = ?
             WHERE id = ? AND enabled = 1 AND proposed = 0 AND next_run_at = ? AND deleted_at IS NULL",
        )
        .bind(next.map(stamp))
        .bind(next.is_some())
        .bind(now_utc.to_rfc3339())
        .bind(&s.id)
        .bind(&s.next_run_at)
        .execute(db)
        .await;
        let claimed = match claimed {
            Ok(r) => r.rows_affected() == 1,
            Err(e) => {
                // Not claimed, so not fired: the next tick tries again.
                tracing::warn!(event = "schedule_claim_failed", schedule_id = %s.id, error = %e);
                false
            }
        };
        if !claimed {
            continue;
        }
        // Of the slots missed meanwhile, the latest runs or none does (its policy).
        let plan = catch_up::decide(&s.catch_up, s.timing.as_ref(), due, &now);
        catch_up::record(db, &s.id, &plan.missed, plan.code).await;
        let Some(due) = plan.fire else {
            out.missed.push(s.id);
            continue;
        };
        // The slot is claimed already: without the check a start could overlap
        // the last session, so a failed check skips this slot (with a trace).
        let (skip, blocking) = match still_running(db, s.last_run_id.as_deref()).await {
            Ok(running) => (running.as_ref().map(|_| STILL_RUNNING.to_string()), running),
            Err(e) => {
                // The raw DB error stays in the log, not on screen.
                tracing::warn!(event = "schedule_check_failed", schedule_id = %s.id, error = %e);
                (Some(CHECK_FAILED.to_string()), None)
            }
        };
        if let Some(message) = skip {
            firings::record_in_tick(db, &s.id, due, now_utc, Status::Skipped, blocking.as_deref(), Some(&message)).await;
            record_in_tick(db, &s.id, now_utc, "skipped", None, Some(message)).await;
            if let Some(run_id) = blocking.as_deref() {
                out.blocked.extend(super::blocked::after_skip(db, &s.id, &s.project_id, &s.name, run_id).await);
            }
            out.skipped.push(s.id);
            continue;
        }
        let firing = Firing {
            schedule_id: s.id.clone(),
            project_id: s.project_id,
            name: s.name.clone(),
            prompt: s.prompt,
            engine: s.engine,
            account_id: s.account_id,
            model: s.model,
            effort: s.effort,
            permission_mode: s.permission_mode,
        };
        match fire(firing).await {
            Ok(run_id) => {
                firings::record_in_tick(db, &s.id, due, now_utc, Status::Started, Some(&run_id), None).await;
                record_in_tick(db, &s.id, now_utc, "started", Some(&run_id), None).await;
                out.fired.push(s.id);
            }
            Err(e) => {
                tracing::warn!(event = "schedule_fire_failed", schedule_id = %s.id, error = %e);
                let message = clip_message(super::start_error::coded(e));
                firings::record_in_tick(db, &s.id, due, now_utc, Status::Error, None, Some(&message)).await;
                record_in_tick(db, &s.id, now_utc, "error", None, Some(message.clone())).await;
                let paused = super::pause::count_failure(db, &s.id).await.unwrap_or_else(|e| {
                    tracing::warn!(event = "schedule_pause_count_failed", schedule_id = %s.id, error = %e);
                    false
                });
                if paused {
                    tracing::warn!(event = "schedule_paused", schedule_id = %s.id, reason = super::pause::REPEATED_FAILURES, failures = super::pause::PAUSE_AFTER_FAILURES);
                }
                out.failed.push(FailedStart { schedule_id: s.id, name: s.name, message, paused });
            }
        }
    }
    Ok(out)
}

/// How a "Run now" press ended. Serialized for the Schedules screen.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RunNowOutcome {
    Started { run_id: String },
    /// The session the schedule opened last time is still going; nothing was started.
    StillRunning { run_id: String },
}

/// Fire one saved schedule once, on the person's request: switched on or off,
/// and `next_run_at` and `enabled` stay as they are. Unlike a tick it records
/// no `skipped` (the person pressed, not the schedule) and announces no
/// failure (the person is there to see the error returned).
pub async fn run_now_with<F, Fut>(db: &Db, id: &str, fire: F) -> Result<RunNowOutcome, String>
where
    F: FnOnce(Firing) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let s = super::get_for_runner(db, id).await?;
    if s.proposed {
        return Err("schedule_proposed_unsaved: Save the proposed schedule before running it.".into());
    }
    let running = still_running(db, s.last_run_id.as_deref()).await.map_err(|e| {
        // The raw DB error stays in the log, not in the toast.
        tracing::warn!(event = "schedule_check_failed", schedule_id = %s.id, error = %e);
        CHECK_FAILED.to_string()
    })?;
    if let Some(run_id) = running {
        return Ok(RunNowOutcome::StillRunning { run_id });
    }
    let firing = Firing {
        schedule_id: s.id.clone(),
        project_id: s.project_id,
        name: s.name,
        prompt: s.prompt,
        engine: s.engine,
        account_id: s.account_id,
        model: s.model,
        effort: s.effort,
        permission_mode: s.permission_mode,
    };
    let now = Utc::now();
    match fire(firing).await {
        Ok(run_id) => {
            firings::record_manual(db, &s.id, now, Status::Started, Some(&run_id), None).await;
            record(db, &s.id, now, "started", Some(&run_id), None).await?;
            Ok(RunNowOutcome::Started { run_id })
        }
        Err(e) => {
            tracing::warn!(event = "schedule_run_now_failed", schedule_id = %s.id, error = %e);
            let e = super::start_error::coded(e);
            firings::record_manual(db, &s.id, now, Status::Error, None, Some(&e)).await;
            record(db, &s.id, now, "error", None, Some(e.clone())).await?;
            Err(e)
        }
    }
}

/// [`run_now_with`] through the real session start.
pub async fn run_now(app: &AppHandle, db: &Db, id: &str) -> Result<RunNowOutcome, String> {
    run_now_with(db, id, |f| fire(app, db, f)).await
}

/// The slot `stored` stands for on the clock of `now`. A daily, weekly, once
/// or anchored-interval slot is a wall-clock time, stored as an instant worked out with the
/// machine's zone at the time; after the zone changes (travel, a new zone
/// setting) that instant is another hour here, so the slot is worked out
/// again. A slot already past is left as it is: it fires as a missed one.
/// A once that the change put behind `now` fires now rather than never.
fn on_this_clock<Tz: TimeZone>(timing: Option<&Timing>, stored: DateTime<Utc>, now: &DateTime<Tz>) -> DateTime<Utc> {
    let now_utc = now.with_timezone(&Utc);
    match timing {
        None | Some(Timing::Interval { anchor: None, .. }) => stored,
        _ if stored <= now_utc => stored,
        Some(t @ Timing::Once { .. }) => next_run(t, now).unwrap_or(now_utc),
        Some(t) => next_run(t, now).unwrap_or(stored),
    }
}

/// `run_id` when that run is still going.
async fn still_running(db: &Db, run_id: Option<&str>) -> Result<Option<String>, String> {
    let Some(run_id) = run_id else { return Ok(None) };
    let running: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runs WHERE id = ? AND status = 'running')")
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(running.then(|| run_id.to_string()))
}

fn clip_message(message: String) -> String {
    message.chars().take(MAX_MESSAGE_CHARS).collect()
}

async fn record(
    db: &Db,
    id: &str,
    at: DateTime<Utc>,
    status: &str,
    run_id: Option<&str>,
    message: Option<String>,
) -> Result<(), String> {
    let message = message.map(clip_message);
    sqlx::query(
        "UPDATE schedules SET last_run_at = ?1, last_status = ?2, last_message = ?3,
            last_run_id = COALESCE(?4, last_run_id),
            consecutive_failures = CASE WHEN ?2 = 'started' THEN 0 ELSE consecutive_failures END
         WHERE id = ?5",
    )
    .bind(stamp(at))
    .bind(status)
    .bind(message)
    .bind(run_id)
    .bind(id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// [`record`] for one schedule of a tick. The outcome already happened (a
/// session may be running), so a failed write is logged and the tick goes on
/// with the next due schedule instead of dropping them all.
async fn record_in_tick(db: &Db, id: &str, at: DateTime<Utc>, status: &str, run_id: Option<&str>, message: Option<String>) {
    if let Err(e) = record(db, id, at, status, run_id, message).await {
        tracing::warn!(event = "schedule_record_failed", schedule_id = %id, status, run_id = ?run_id, error = %e);
    }
}

/// Start every enabled schedule afresh from `now`: what came due while the
/// switch was off is dropped, not fired at once on the next tick, and written
/// as missed (a `once` that passed meanwhile is switched off).
pub async fn reanchor(db: &Db, now: DateTime<Local>) -> Result<(), String> {
    for s in super::list_for_runner(db).await? {
        if !s.enabled || s.proposed {
            continue;
        }
        let next = s.timing.as_ref().and_then(|t| next_run(t, &now));
        let r = sqlx::query("UPDATE schedules SET next_run_at = ?, enabled = ? WHERE id = ? AND enabled = 1 AND deleted_at IS NULL")
            .bind(next.map(stamp))
            .bind(next.is_some())
            .bind(&s.id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        if r.rows_affected() == 1 {
            catch_up::record_dropped(db, &s.id, s.timing.as_ref(), s.next_run_at.as_deref(), &now, catch_up::MISSED_FEATURE_OFF).await;
        }
    }
    Ok(())
}

/// `features::apply` hook: turning [`FEATURE`] back on re-anchors the slots.
pub fn on_features_changed(app: &AppHandle, change: &Change<'_>) {
    if features::effective(change.before, FEATURE) || !features::effective(change.after, FEATURE) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let db = app.state::<Db>().inner().clone();
        match reanchor(&db, Local::now()).await {
            Ok(()) => {
                let _ = app.emit(CHANGED_EVENT, ());
            }
            Err(e) => tracing::warn!(event = "schedule_reanchor_failed", error = %e),
        }
    });
}

/// Open a session in the schedule's project and start it with the prompt —
/// the same steps as a session started from the app (`create_session_run`,
/// then `start_run_inner`). A start that fails leaves no empty session.
async fn fire(app: &AppHandle, db: &Db, f: Firing) -> Result<String, String> {
    // Before the session row: a project in the Trash or without its folder leaves none behind.
    crate::commands::runs::preflight::check_project_ready(db, &f.project_id).await?;
    let registry = app
        .try_state::<crate::runs::RunRegistry>()
        .ok_or("the run registry is not ready")?
        .inner()
        .clone();
    let engine = match f.engine {
        Some(e) => e,
        None => crate::commands::session_defaults::default_engine(db, &f.project_id).await,
    };
    let pins = super::pins::resolve(db, &engine, &f.project_id, f.account_id.as_deref(), f.model.as_deref(), f.effort.as_deref()).await?;
    let run_id = uuid::Uuid::new_v4().to_string();
    super::pins::insert_run(db, &run_id, &f.project_id, &engine, &f.name, &pins).await?;
    let payload = firing_payload(&run_id, f.prompt, f.permission_mode, pins);
    if let Err(e) = crate::commands::runs::start_run_inner(app.clone(), db.clone(), registry, payload).await {
        for sql in ["DELETE FROM conductor_sessions WHERE id = ?", "DELETE FROM runs WHERE id = ?"] {
            if let Err(cleanup) = sqlx::query(sql).bind(&run_id).execute(db).await {
                tracing::warn!(event = "schedule_fire_cleanup_failed", run_id = %run_id, sql, error = %cleanup);
            }
        }
        return Err(e);
    }
    Ok(run_id)
}

/// How [`fire`] starts the session: the schedule's prompt, mode and pins, nothing
/// that needs somebody there.
fn firing_payload(run_id: &str, prompt: String, permission_mode: String, pins: super::pins::Resolved) -> crate::commands::runs::StartRunPayload {
    crate::commands::runs::StartRunPayload {
        run_id: run_id.to_string(),
        engine_override: None,
        expected_account_id: None,
        permission_mode_override: Some(permission_mode),
        prompt_override: Some(prompt),
        model_override: pins.model,
        effort_override: pins.effort,
        style_override: None,
        images: Vec::new(),
        // A scheduled run never goes past the budget guard: nobody is there to confirm.
        override_budget: false,
        append_system_prompt: None,
        conductor_token: None,
        // …nor to watch it: the turn gets the unattended limits (AC-23).
        unattended: true,
        project_settings_choice: None,
        log_notes: pins.notes,
    }
}

/// Start the loop (app setup). Runs while the app runs.
pub fn start(app: AppHandle, db: Db) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK).await;
        loop {
            match tick(&db, Local::now(), |f| fire(&app, &db, f)).await {
                Ok(r) if !r.is_empty() => {
                    let failed: Vec<&str> = r.failed.iter().map(|f| f.schedule_id.as_str()).collect();
                    tracing::info!(event = "schedules_tick", moved = ?r.moved, fired = ?r.fired, skipped = ?r.skipped, failed = ?failed, missed = ?r.missed);
                    let _ = app.emit(CHANGED_EVENT, ());
                    announce_failed(&app, &r.failed);
                    super::blocked::announce(&app, &r.blocked);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(event = "schedules_tick_failed", error = %e),
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

/// Tell the desktop and a paired phone about each schedule that did not start.
fn announce_failed(app: &AppHandle, failed: &[FailedStart]) {
    let bus = app.try_state::<crate::remote::RemoteBus>();
    for f in failed {
        let _ = app.emit(FAILED_EVENT, f);
        if let Some(bus) = &bus {
            bus.publish(crate::remote::RemoteRunEvent::ScheduleFailed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{at, db, input};
    use super::super::{get, save, set_enabled, Timing};
    use super::*;
    use std::sync::{Arc, Mutex};

    pub(super) async fn switch(db: &Db, on: bool) {
        crate::commands::settings::set_setting(db, "feature.orchestration.schedules", if on { "true" } else { "false" })
            .await
            .unwrap();
    }

    /// An enabled every-30-minutes schedule whose slot is `due`. Policy `always`:
    /// these tests fire years-old slots.
    pub(super) async fn due_schedule(db: &Db, due: &str) -> String {
        let id = save(db, input(None, Timing::Interval { every_minutes: 30, anchor: None }), &Local::now())
            .await
            .unwrap()
            .id;
        set_enabled(db, &id, true, &Local::now()).await.unwrap();
        let sql = "UPDATE schedules SET next_run_at = ?, catch_up = 'always' WHERE id = ?";
        sqlx::query(sql).bind(due).bind(&id).execute(db).await.unwrap();
        id
    }

    fn recorder() -> (Arc<Mutex<Vec<Firing>>>, impl FnMut(Firing) -> std::future::Ready<Result<String, String>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let inner = seen.clone();
        (seen, move |f: Firing| {
            let mut v = inner.lock().unwrap();
            v.push(f);
            std::future::ready(Ok(format!("run-{}", v.len())))
        })
    }

    fn now() -> DateTime<Local> {
        Local::now()
    }

    #[tokio::test]
    async fn run_now_leaves_the_slot_and_the_switch_alone() {
        let db = db().await;
        let id = due_schedule(&db, "2099-01-01T00:00:00+00:00").await;
        sqlx::query("UPDATE schedules SET enabled = 0 WHERE id = ?").bind(&id).execute(&db).await.unwrap();
        let before = get(&db, &id).await.unwrap();
        let (seen, fire) = recorder();
        let out = run_now_with(&db, &id, fire).await.unwrap();
        assert_eq!(out, RunNowOutcome::Started { run_id: "run-1".into() });
        assert_eq!(seen.lock().unwrap().len(), 1);
        let after = get(&db, &id).await.unwrap();
        assert_eq!(after.next_run_at, before.next_run_at);
        assert!(!after.enabled);
        assert_eq!(after.last_status.as_deref(), Some("started"));
        assert_eq!(after.last_run_id.as_deref(), Some("run-1"));
        assert!(after.last_run_at.is_some());
    }

    #[tokio::test]
    async fn run_now_does_not_open_a_second_session_while_the_last_one_runs() {
        let db = db().await;
        let id = due_schedule(&db, "2099-01-01T00:00:00+00:00").await;
        let project: String = sqlx::query_scalar("SELECT project_id FROM schedules WHERE id = ?")
            .bind(&id)
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('live', ?, 'session', 'running', '2026-01-01')")
            .bind(&project)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE schedules SET last_run_id = 'live', last_status = 'started' WHERE id = ?")
            .bind(&id)
            .execute(&db)
            .await
            .unwrap();
        let (seen, fire) = recorder();
        let out = run_now_with(&db, &id, fire).await.unwrap();
        assert_eq!(out, RunNowOutcome::StillRunning { run_id: "live".into() });
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(get(&db, &id).await.unwrap().last_status.as_deref(), Some("started"));
    }

    #[tokio::test]
    async fn run_now_records_a_start_error_and_returns_it() {
        let db = db().await;
        let id = due_schedule(&db, "2099-01-01T00:00:00+00:00").await;
        let err = run_now_with(&db, &id, |_| std::future::ready(Err("over budget".to_string()))).await.unwrap_err();
        assert_eq!(err, "schedule_start_failed: over budget", "an uncoded error is coded");
        let s = get(&db, &id).await.unwrap();
        assert_eq!(s.last_status.as_deref(), Some("error"));
        assert_eq!(s.last_message.as_deref(), Some(err.as_str()));
        assert!(s.last_run_id.is_none());
    }

    #[tokio::test]
    async fn run_now_refuses_a_proposed_schedule() {
        let db = db().await;
        let id = due_schedule(&db, "2099-01-01T00:00:00+00:00").await;
        sqlx::query("UPDATE schedules SET proposed = 1 WHERE id = ?").bind(&id).execute(&db).await.unwrap();
        let (seen, fire) = recorder();
        let err = run_now_with(&db, &id, fire).await.unwrap_err();
        assert!(err.starts_with("schedule_proposed_unsaved: "), "{err}");
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn a_fired_session_starts_unattended_with_the_schedule_prompt() {
        let notes = vec!["n".to_string()];
        let pins = super::super::pins::Resolved { model: Some("m".into()), effort: Some("high".into()), notes: notes.clone(), ..Default::default() };
        let payload = firing_payload("r1", "run the tests".into(), "acceptEdits".into(), pins);
        assert_eq!((payload.model_override.as_deref(), payload.effort_override.as_deref(), payload.log_notes), (Some("m"), Some("high"), notes));
        assert!(payload.unattended);
        assert!(!payload.override_budget);
        assert_eq!(payload.run_id, "r1");
        assert_eq!(payload.prompt_override.as_deref(), Some("run the tests"));
        assert_eq!(payload.permission_mode_override.as_deref(), Some("acceptEdits"));
    }

    #[tokio::test]
    async fn nothing_fires_while_the_switch_is_off() {
        let db = db().await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        let before = get(&db, &id).await.unwrap();
        let (seen, fire) = recorder();
        // Fresh install: the prop is off by default.
        assert_eq!(tick(&db, now(), fire).await.unwrap(), TickResult::default());
        switch(&db, false).await;
        let (_, fire) = recorder();
        assert_eq!(tick(&db, now(), fire).await.unwrap(), TickResult::default());
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(get(&db, &id).await.unwrap(), before, "the row is left as it was");
    }

    #[tokio::test]
    async fn a_project_in_the_trash_fires_nothing() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").execute(&db).await.unwrap();
        let (seen, fire) = recorder();
        assert!(tick(&db, now(), fire).await.unwrap().is_empty());
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(get(&db, &id).await.unwrap().next_run_at.as_deref(), Some("2020-01-01T00:00:00Z"));
    }

    #[tokio::test]
    async fn a_trashed_schedule_fires_nothing_and_keeps_its_slot() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        assert!(crate::trash_kinds::schedule::trash(&db, &id).await.unwrap());
        let (seen, fire) = recorder();
        assert!(tick(&db, now(), fire).await.unwrap().is_empty());
        assert!(seen.lock().unwrap().is_empty());
        reanchor(&db, now()).await.unwrap();
        let slot: Option<String> = sqlx::query_scalar("SELECT next_run_at FROM schedules WHERE id = ?")
            .bind(&id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(slot.as_deref(), Some("2020-01-01T00:00:00Z"), "neither the tick nor a re-anchor touches it");
    }

    #[tokio::test]
    async fn a_restored_schedule_does_not_fire_what_it_missed() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        crate::trash_kinds::schedule::trash(&db, &id).await.unwrap();
        let t = now();
        crate::trash_kinds::schedule::restore_at(&db, &id, &t).await.unwrap();
        let s = get(&db, &id).await.unwrap();
        assert!(s.enabled);
        assert!(parse_stamp(s.next_run_at.as_deref().unwrap()).unwrap() > t.with_timezone(&Utc), "next slot from the restore");
        let (seen, fire) = recorder();
        assert!(tick(&db, t, fire).await.unwrap().is_empty());
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_due_schedule_fires_once_and_moves_its_slot_on() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        let (seen, mut fire) = recorder();
        let t = now();
        let r = tick(&db, t, &mut fire).await.unwrap();
        assert_eq!(r.fired, [id.clone()]);
        let f = seen.lock().unwrap()[0].clone();
        assert_eq!((f.project_id.as_str(), f.prompt.as_str(), f.permission_mode.as_str()), ("p1", "Review the open PRs", "plan"));

        let s = get(&db, &id).await.unwrap();
        assert_eq!(s.last_status.as_deref(), Some("started"));
        assert_eq!(s.last_run_id.as_deref(), Some("run-1"));
        let next = parse_stamp(s.next_run_at.as_deref().unwrap()).unwrap();
        assert!(next > t.with_timezone(&Utc), "years of missed slots run once, then the next is ahead");

        // The same moment again: nothing is due.
        assert!(tick(&db, t, &mut fire).await.unwrap().is_empty());
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn off_proposed_and_future_schedules_do_not_fire() {
        let db = db().await;
        switch(&db, true).await;
        let off = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        sqlx::query("UPDATE schedules SET enabled = 0 WHERE id = ?").bind(&off).execute(&db).await.unwrap();
        let proposed = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        sqlx::query("UPDATE schedules SET proposed = 1 WHERE id = ?").bind(&proposed).execute(&db).await.unwrap();
        due_schedule(&db, "2999-01-01T00:00:00Z").await;
        let (seen, fire) = recorder();
        assert!(tick(&db, now(), fire).await.unwrap().is_empty());
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_session_still_running_skips_the_slot() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('r1', 'p1', 'session', 'running', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE schedules SET last_run_id = 'r1' WHERE id = ?").bind(&id).execute(&db).await.unwrap();
        let (seen, fire) = recorder();
        let r = tick(&db, now(), fire).await.unwrap();
        assert_eq!(r.skipped, [id.clone()]);
        assert!(r.failed.is_empty(), "a skip is normal: nothing to announce");
        assert!(seen.lock().unwrap().is_empty());
        let s = get(&db, &id).await.unwrap();
        assert_eq!(s.last_status.as_deref(), Some("skipped"));
        assert_eq!(s.last_message.as_deref(), Some(STILL_RUNNING), "coded, with no run id");
        assert!(STILL_RUNNING.starts_with("schedule_last_running: "));
        assert_eq!(s.last_run_id.as_deref(), Some("r1"));
        assert!(parse_stamp(s.next_run_at.as_deref().unwrap()).unwrap() > Utc::now(), "the slot is used up");
    }

    #[tokio::test]
    async fn a_failed_start_is_recorded_and_a_once_switches_off() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        sqlx::query("UPDATE schedules SET timing = '{\"kind\":\"once\",\"at\":\"2020-01-01T07:00\"}' WHERE id = ?")
            .bind(&id)
            .execute(&db)
            .await
            .unwrap();
        let r = tick(&db, now(), |_| std::future::ready(Err::<String, _>("over budget".to_string()))).await.unwrap();
        assert_eq!(
            r.failed,
            [FailedStart { schedule_id: id.clone(), name: "Review PRs".into(), message: "schedule_start_failed: over budget".into(), paused: false }]
        );
        let s = get(&db, &id).await.unwrap();
        assert_eq!((s.last_status.as_deref(), s.last_message.as_deref()), (Some("error"), Some(r.failed[0].message.as_str())));
        assert!(!s.enabled && s.next_run_at.is_none());
    }

    #[tokio::test]
    async fn a_failed_start_is_announced_once_per_slot_with_the_stored_reason() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        let long = "x".repeat(MAX_MESSAGE_CHARS + 50);
        let t = now();
        let mut fail = |_: Firing| std::future::ready(Err::<String, _>(long.clone()));
        let r = tick(&db, t, &mut fail).await.unwrap();
        assert_eq!(r.failed.len(), 1);
        assert!(r.fired.is_empty() && r.skipped.is_empty());
        let s = get(&db, &id).await.unwrap();
        assert_eq!(r.failed[0].message.chars().count(), MAX_MESSAGE_CHARS);
        assert_eq!(s.last_message.as_deref(), Some(r.failed[0].message.as_str()), "the notification says what the screen shows");
        // The slot was claimed before the start: the next tick neither retries nor re-announces it.
        assert!(tick(&db, t, &mut fail).await.unwrap().is_empty());
    }

    /// A firing the session checks refuse (no model left for its account) is
    /// recorded and announced like any failed start, never dropped silently.
    #[tokio::test]
    async fn a_start_refused_for_its_model_is_recorded_and_announced() {
        let db = db().await;
        switch(&db, true).await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        let guard = db.clone();
        let mut fire = move |f: Firing| {
            let db = guard.clone();
            async move {
                crate::commands::runs::session_selection::checked_model(&db, "claude", &f.project_id, None, None, None).await
            }
        };
        let r = tick(&db, now(), &mut fire).await.unwrap();
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].message.starts_with("session_no_model: No model is available for 'claude'"), "{}", r.failed[0].message);
        let s = get(&db, &id).await.unwrap();
        assert_eq!((s.last_status.as_deref(), s.last_message.as_deref()), (Some("error"), Some(r.failed[0].message.as_str())));
    }

    #[tokio::test]
    async fn turning_the_switch_back_on_drops_what_came_due_meanwhile() {
        let db = db().await;
        let id = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        reanchor(&db, now()).await.unwrap();
        switch(&db, true).await;
        let (seen, fire) = recorder();
        assert!(tick(&db, now(), fire).await.unwrap().is_empty());
        assert!(seen.lock().unwrap().is_empty());
        assert!(get(&db, &id).await.unwrap().enabled);
    }

    /// Ticks two due schedules while writing the first one's outcome fails;
    /// `skip_first` leaves its last session running. Returns (first, second, result).
    async fn tick_with_first_record_failing(
        fire_ok: bool,
        skip_first: bool,
    ) -> (Db, String, String, Arc<Mutex<Vec<Firing>>>, TickResult) {
        let db = db().await;
        switch(&db, true).await;
        due_schedule(&db, "2020-01-01T00:00:00Z").await;
        due_schedule(&db, "2020-01-01T00:00:00Z").await;
        let ids: Vec<String> = super::super::list(&db).await.unwrap().into_iter().map(|s| s.id).collect();
        let (first, second) = (ids[0].clone(), ids[1].clone());
        if skip_first {
            sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('r1', 'p1', 'session', 'running', 'c')")
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("UPDATE schedules SET last_run_id = 'r1' WHERE id = ?").bind(&first).execute(&db).await.unwrap();
        }
        sqlx::query(&format!(
            "CREATE TRIGGER no_record BEFORE UPDATE OF last_status ON schedules WHEN OLD.id = '{first}'
             BEGIN SELECT RAISE(ABORT, 'record refused'); END"
        ))
        .execute(&db)
        .await
        .unwrap();
        let (seen, mut ok) = recorder();
        let r = if fire_ok {
            tick(&db, now(), &mut ok).await.unwrap()
        } else {
            tick(&db, now(), |_| std::future::ready(Err::<String, _>("over budget".to_string()))).await.unwrap()
        };
        (db, first, second, seen, r)
    }

    #[tokio::test]
    async fn a_failing_record_does_not_stop_the_next_due_schedule() {
        let (db, first, second, seen, r) = tick_with_first_record_failing(true, false).await;
        assert_eq!(seen.lock().unwrap().len(), 2, "both sessions start");
        assert_eq!(r.fired, [first.clone(), second.clone()], "the first one did start");
        assert_eq!(get(&db, &first).await.unwrap().last_status, None);
        assert_eq!(get(&db, &second).await.unwrap().last_status.as_deref(), Some("started"));
    }

    #[tokio::test]
    async fn a_failed_start_whose_record_fails_is_still_announced() {
        let (db, first, second, _, r) = tick_with_first_record_failing(false, false).await;
        let failed: Vec<&str> = r.failed.iter().map(|f| f.schedule_id.as_str()).collect();
        assert_eq!(failed, [first.as_str(), second.as_str()]);
        assert_eq!(get(&db, &second).await.unwrap().last_status.as_deref(), Some("error"));
    }

    #[tokio::test]
    async fn a_skip_whose_record_fails_does_not_stop_the_next_due_schedule() {
        let (db, first, second, seen, r) = tick_with_first_record_failing(true, true).await;
        assert_eq!(r.skipped, [first]);
        assert_eq!(r.fired, [second.clone()]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(get(&db, &second).await.unwrap().last_status.as_deref(), Some("started"));
    }

    /// Two due schedules, in the order the tick reads them.
    async fn two_due(db: &Db) -> (String, String) {
        switch(db, true).await;
        due_schedule(db, "2020-01-01T00:00:00Z").await;
        due_schedule(db, "2020-01-01T00:00:00Z").await;
        let ids: Vec<String> = super::super::list(db).await.unwrap().into_iter().map(|s| s.id).collect();
        (ids[0].clone(), ids[1].clone())
    }

    #[tokio::test]
    async fn a_failing_claim_does_not_stop_the_next_due_schedule() {
        let db = db().await;
        let (first, second) = two_due(&db).await;
        sqlx::query(&format!(
            "CREATE TRIGGER no_claim BEFORE UPDATE OF next_run_at ON schedules WHEN OLD.id = '{first}'
             BEGIN SELECT RAISE(ABORT, 'claim refused'); END"
        ))
        .execute(&db)
        .await
        .unwrap();
        let (seen, fire) = recorder();
        let r = tick(&db, now(), fire).await.unwrap();
        assert_eq!(r.fired, [second], "not claimed, so not fired; the next tick tries again");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(get(&db, &first).await.unwrap().next_run_at.as_deref(), Some("2020-01-01T00:00:00Z"));
    }

    #[tokio::test]
    async fn a_failing_last_session_check_skips_that_slot_and_fires_the_next() {
        let db = db().await;
        let (first, second) = two_due(&db).await;
        sqlx::query("UPDATE schedules SET last_run_id = 'r1' WHERE id = ?").bind(&first).execute(&db).await.unwrap();
        // Only the first has a last session to look up, so only its check reads `runs`.
        sqlx::query("ALTER TABLE runs RENAME TO runs_gone").execute(&db).await.unwrap();
        let (seen, fire) = recorder();
        let r = tick(&db, now(), fire).await.unwrap();
        assert_eq!(r.skipped, [first.clone()], "claimed but unchecked: not fired, in case it overlaps");
        assert_eq!(r.fired, [second]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        // `get` joins the last run for the screen: put `runs` back to read what the tick recorded.
        sqlx::query("ALTER TABLE runs_gone RENAME TO runs").execute(&db).await.unwrap();
        let s = get(&db, &first).await.unwrap();
        assert_eq!(s.last_status.as_deref(), Some("skipped"));
        assert_eq!(s.last_message.as_deref(), Some(CHECK_FAILED), "coded, no raw DB error on screen");
        assert!(CHECK_FAILED.starts_with("schedule_last_check_failed: "));
    }

    #[tokio::test]
    async fn a_failing_slot_move_does_not_stop_the_next_due_schedule() {
        let db = db().await;
        switch(&db, true).await;
        // Set in Hanoi; ticked in Tokyo before the slot, so the tick moves it.
        let set = "2026-11-08T07:00:00+07:00";
        let daily = save(&db, input(None, Timing::Daily { times: vec!["08:30".into()] }), &at(set)).await.unwrap().id;
        set_enabled(&db, &daily, true, &at(set)).await.unwrap();
        let due = due_schedule(&db, "2020-01-01T00:00:00Z").await;
        sqlx::query(&format!(
            "CREATE TRIGGER no_move BEFORE UPDATE OF next_run_at ON schedules WHEN OLD.id = '{daily}'
             BEGIN SELECT RAISE(ABORT, 'move refused'); END"
        ))
        .execute(&db)
        .await
        .unwrap();
        let (seen, fire) = recorder();
        let r = tick(&db, at("2026-11-08T09:10:00+09:00"), fire).await.unwrap();
        assert!(r.moved.is_empty());
        assert_eq!(r.fired, [due]);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// Enabled at `now`, then ticked at each `(moment, fires)` in turn, with
    /// the offset of the moment as the machine's.
    async fn ticks_after_a_zone_change(timing: Timing, now: &str, ticks: &[(&str, bool)]) {
        let db = db().await;
        switch(&db, true).await;
        let id = save(&db, input(None, timing), &at(now)).await.unwrap().id;
        set_enabled(&db, &id, true, &at(now)).await.unwrap();
        for (i, (moment, fires)) in ticks.iter().enumerate() {
            let (seen, fire) = recorder();
            let r = tick(&db, at(moment), fire).await.unwrap();
            assert_eq!(seen.lock().unwrap().len(), usize::from(*fires), "tick at {moment}");
            if i == 0 && !fires {
                assert_eq!(r.moved, [id.clone()], "the first tick in the new zone moves the slot");
            }
        }
    }

    #[tokio::test]
    async fn a_daily_slot_follows_the_clock_to_a_new_zone() {
        // Set in Hanoi (+07): 08:30 there is 01:30Z. The machine moves to Tokyo
        // (+09), where 01:30Z is 10:30 and 08:30 has already gone today.
        ticks_after_a_zone_change(
            Timing::Daily { times: vec!["08:30".into()] },
            "2026-11-08T07:00:00+07:00",
            &[
                ("2026-11-08T09:10:00+09:00", false),
                ("2026-11-08T10:30:00+09:00", false),
                ("2026-11-09T08:30:00+09:00", true),
            ],
        )
        .await;
        // Westward: set in Tokyo, 08:30 there is 06:30 in Hanoi.
        ticks_after_a_zone_change(
            Timing::Weekly { weekdays: vec![0, 1], times: vec!["08:30".into()] },
            "2026-11-08T07:00:00+09:00",
            &[
                ("2026-11-08T06:00:00+07:00", false),
                ("2026-11-08T06:30:00+07:00", false),
                ("2026-11-08T08:30:00+07:00", true),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn a_daily_slot_follows_a_one_hour_offset_change() {
        // New York's offsets either side of 2026-11-01 (-04 → -05). With `Local`
        // a slot past a daylight-saving change already gets its own day's
        // offset; here the machine's offset itself changes in between (a new
        // zone setting), and the slot worked out at -04 must fire at 09:00 -05.
        ticks_after_a_zone_change(
            Timing::Daily { times: vec!["09:00".into()] },
            "2026-10-31T20:00:00-04:00",
            &[
                ("2026-11-01T07:00:00-05:00", false),
                ("2026-11-01T08:00:00-05:00", false),
                ("2026-11-01T09:00:00-05:00", true),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn a_once_follows_the_clock_and_fires_when_the_zone_put_it_behind() {
        // The screen takes a `once` as a wall-clock time (`datetime-local`).
        ticks_after_a_zone_change(
            Timing::Once { at: "2026-11-09T09:00".into() },
            "2026-11-08T12:00:00+07:00",
            &[
                ("2026-11-09T08:00:00+09:00", false),
                ("2026-11-09T09:00:00+09:00", true),
                ("2026-11-09T11:00:00+09:00", false),
            ],
        )
        .await;
        // East by two hours at 09:30 there: 09:00 has gone, the stored slot
        // (11:00) is ahead. It runs now rather than late or never.
        ticks_after_a_zone_change(
            Timing::Once { at: "2026-11-09T09:00".into() },
            "2026-11-08T12:00:00+07:00",
            &[("2026-11-09T09:30:00+09:00", true)],
        )
        .await;
    }
}

#[cfg(test)]
#[path = "runner_pause_tests.rs"]
mod pause_tests;

#[cfg(test)]
#[path = "runner_firings_tests.rs"]
mod firings_tests;

#[cfg(test)]
#[path = "runner_timing_tests.rs"]
mod timing_tests;
