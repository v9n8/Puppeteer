//! TR-06: continue a session when the quota that blocked it resets.
//!
//! When a sidecar exits, [`on_run_end`] asks `limit_detect` whether the turn
//! was blocked by the plan quota and when that quota resets. A known reset is
//! offered on the session's quota notice ("Continue at HH:MM",
//! [`arm_limit_resume`]) and armed by itself while `quota_auto_resume` is on
//! (off by default). An arm is `runs.limit_resume_at`: one timer loop
//! ([`start`]) sends `Continue where you left off.` once, a minute after that
//! time, through the normal send path (budget guard and account apply). The
//! mode the run last ran in is pinned with the arm (`runs.limit_resume_mode`)
//! and the resume uses it, never the defaults, which may be wider.
//!
//! The arm is cleared before the send (a conditional UPDATE claims it), so it
//! fires once. Any send to the run (the user's, a steer, another automatic
//! one), an archive or the chip's Cancel clears it too (`auto_send::cancel_pending`).
//! The reset time always comes from what the app detected, never from the
//! client: the command takes a run id only.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use sqlx::Row;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

use crate::db::Db;
use crate::runs::limit_detect::{self, Window};
use crate::runs::RunRegistry;

/// Continue by itself when the quota resets: "true" | "false" (default).
pub const SETTING: &str = "quota_auto_resume";
/// The message sent, fixed and in English (QĐ-07): it shows in the log as is.
pub const MESSAGE: &str = "Continue where you left off.";
/// Emitted with `{ run_id }` whenever a run's offer or arm changes.
pub const CHANGED_EVENT: &str = "limit_resume:changed";
/// Emitted when an armed continue did not go out for a reason the user must
/// hear about (budget guard, resume or send error).
pub const SKIPPED_EVENT: &str = "limit_resume:skipped";
/// Fire this long after the reset: the plan needs a moment to open the window.
pub const FIRE_DELAY: Duration = Duration::from_secs(60);
/// An arm this late after its reset is dropped (QĐ-08).
pub const MAX_LATE: Duration = Duration::from_secs(24 * 3600);
/// The loop looks again at least this often, which also covers a Mac waking
/// from sleep (the timer is monotonic).
pub const MAX_SLEEP: Duration = Duration::from_secs(60);
/// Let the app finish starting before the first look.
const FIRST_TICK: Duration = Duration::from_secs(10);
/// `arm_limit_resume` on a run with no detected reset.
pub const NO_RESET: &str = "no quota reset known for this session";
/// A detected reset further out than this is not believed (the longest plan
/// window is a week).
const MAX_AHEAD: Duration = Duration::from_secs(8 * 24 * 3600);

/// The reset each run's quota notice may offer (memory only: an offer not
/// taken does not outlive the app).
fn offers() -> &'static Mutex<HashMap<String, DateTime<Utc>>> {
    static OFFERS: OnceLock<Mutex<HashMap<String, DateTime<Utc>>>> = OnceLock::new();
    OFFERS.get_or_init(Default::default)
}

fn offer(run_id: &str) -> Option<DateTime<Utc>> {
    offers().lock().unwrap_or_else(|e| e.into_inner()).get(run_id).copied()
}

fn set_offer(run_id: &str, at: Option<DateTime<Utc>>) {
    let mut map = offers().lock().unwrap_or_else(|e| e.into_inner());
    match at {
        Some(at) => map.insert(run_id.to_string(), at),
        None => map.remove(run_id),
    };
}

/// Run → the reset its automatic continue already went out for: a turn the
/// plan rejects again with that same reset (a stale or skewed time) is offered
/// again, never re-armed by itself, so it cannot loop. Entries more than a day
/// old go ([`forget_old_fired`]).
fn fired() -> &'static Mutex<HashMap<String, DateTime<Utc>>> {
    static FIRED: OnceLock<Mutex<HashMap<String, DateTime<Utc>>>> = OnceLock::new();
    FIRED.get_or_init(Default::default)
}

fn fired_for(run_id: &str, at: DateTime<Utc>) -> bool {
    fired().lock().unwrap_or_else(|e| e.into_inner()).get(run_id) == Some(&at)
}

/// Drop the entries whose reset is more than [`MAX_LATE`] old: an arm for such
/// a time never sends ([`fire_decision`] skips it as too late), so forgetting
/// it cannot let a continue go out twice for one reset.
fn forget_old_fired(fired: &mut HashMap<String, DateTime<Utc>>, now: DateTime<Utc>) {
    fired.retain(|_, at| now <= *at + MAX_LATE);
}

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Set by [`start`], so a cancel from a send path can tell the UI.
static APP: OnceLock<AppHandle> = OnceLock::new();

fn emit_changed(app: Option<&AppHandle>, run_id: &str) {
    if let Some(app) = app.or_else(|| APP.get()) {
        let _ = app.emit(CHANGED_EVENT, serde_json::json!({ "run_id": run_id }));
    }
}

fn fmt(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

async fn is_enabled(db: &Db) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(SETTING)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .is_some_and(|v| v.trim() == "true")
}

/// The run's engine and its account of that engine, as the budget guard reads them.
async fn engine_account(db: &Db, run_id: &str) -> Option<(String, Option<String>)> {
    let row = sqlx::query("SELECT engine, claude_account_id, codex_account_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()?;
    let engine: String = row.get("engine");
    let account: Option<String> = row.get(if engine == "codex" { "codex_account_id" } else { "claude_account_id" });
    Some((engine, account))
}

pub(crate) fn window_of(status: &crate::commands::stats::BudgetStatus) -> Window {
    Window {
        full: !status.rolled_over && (status.percent >= 100 || status.status.as_deref() == Some("blocked")),
        is_over: status.is_over,
        reset: status.reset.as_deref().and_then(parse),
    }
}

/// The DB side of [`on_run_end`]: the detected reset of a blocked run, now
/// offered, and armed when the setting is on, unless it is more than
/// [`MAX_LATE`] old (such an arm could only be skipped as too late, taking the
/// offer with it). `None` (not blocked, or no reset time anywhere) also
/// withdraws an earlier offer.
pub async fn settle_end(db: &Db, run_id: &str, end_reason: Option<&str>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let observed = limit_detect::take(run_id).unwrap_or_default();
    // Most runs end unblocked: no snapshot read for them.
    if !observed.blocked() && end_reason != Some(crate::runs::quota_stop::END_REASON) {
        set_offer(run_id, None);
        return None;
    }
    let (engine, account) = engine_account(db, run_id).await?;
    let window = crate::commands::stats::budget_status_for(db, &engine, account.as_deref())
        .await
        .ok()
        .filter(|s| s.source == "plan")
        .map(|s| window_of(&s));
    let reset = limit_detect::detect(&observed, &engine, end_reason, window.as_ref())
        .filter(|at| *at <= now + MAX_AHEAD);
    set_offer(run_id, reset);
    let at = reset?;
    if now <= at + MAX_LATE && is_enabled(db).await && !fired_for(run_id, at) {
        let mode = crate::runs::auto_send::ran_mode(db, run_id).await;
        if let Err(e) = arm(db, run_id, at, mode.as_deref()).await {
            tracing::warn!(event = "limit_resume_arm_failed", run_id = %run_id, error = %e);
        }
    }
    Some(at)
}

/// At a sidecar's exit, before its `run:done`: so the quota notice that
/// `run:done` opens already knows the reset.
pub async fn on_run_end(app: &AppHandle, db: &Db, run_id: &str, end_reason: Option<&str>) {
    if settle_end(db, run_id, end_reason, Utc::now()).await.is_some() {
        emit_changed(Some(app), run_id);
    }
}

/// Arm (or re-arm with the same time: one stored value) `run_id` for `at`,
/// to resume in `mode`, the mode it last ran in (`None`: not known, the fire
/// is a loud skip).
pub async fn arm(db: &Db, run_id: &str, at: DateTime<Utc>, mode: Option<&str>) -> Result<(), String> {
    sqlx::query("UPDATE runs SET limit_resume_at = ?, limit_resume_mode = ? WHERE id = ?")
        .bind(fmt(at))
        .bind(mode)
        .bind(run_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    wake().notify_one();
    Ok(())
}

/// Clear `run_id`'s arm and offer. True when an arm was cleared.
pub async fn cancel(db: &Db, run_id: &str) -> bool {
    set_offer(run_id, None);
    let cleared = sqlx::query(
        "UPDATE runs SET limit_resume_at = NULL, limit_resume_mode = NULL WHERE id = ? AND limit_resume_at IS NOT NULL",
    )
    .bind(run_id)
    .execute(db)
    .await
    .map(|r| r.rows_affected() > 0)
    .unwrap_or_else(|e| {
        tracing::warn!(event = "limit_resume_cancel_failed", run_id = %run_id, error = %e);
        false
    });
    if cleared {
        emit_changed(None, run_id);
    }
    cleared
}

/// Why an armed continue did not go out.
#[derive(Debug, Clone, PartialEq)]
pub enum Skip {
    Archived,
    Trashed,
    /// A turn runs already (resumed another way).
    Running,
    /// More than [`MAX_LATE`] after the reset.
    TooLate,
    /// The mode the run last ran in is not known: no resume on a guess.
    ModeUnknown,
    /// The budget guard refused the send.
    Budget(String),
    /// The resume or the send failed.
    Failed(String),
}

impl Skip {
    pub fn reason(&self) -> &'static str {
        match self {
            Skip::Archived => "archived",
            Skip::Trashed => "trashed",
            Skip::Running => "running",
            Skip::TooLate => "too_late",
            Skip::ModeUnknown => "mode_unknown",
            Skip::Budget(_) => "budget",
            Skip::Failed(_) => "failed",
        }
    }

    /// Whether the user hears about it (an OS notice): only a skip they did
    /// not cause themselves.
    pub fn loud(&self) -> bool {
        matches!(self, Skip::Budget(_) | Skip::Failed(_) | Skip::ModeUnknown)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Sent,
    Skipped(Skip),
}

/// An armed run at fire time.
#[derive(Debug, Clone)]
pub struct ArmRow {
    pub at: DateTime<Utc>,
    pub archived: bool,
    /// The run, or its project, is in the Trash (or gone).
    pub trashed: bool,
    /// The mode pinned with the arm.
    pub mode: Option<String>,
}

/// QĐ-08: whether a due arm may send (the user-sent check is the cancel hook),
/// and in which mode.
pub fn fire_decision(row: &ArmRow, in_flight: bool, now: DateTime<Utc>) -> Result<String, Skip> {
    if row.archived {
        return Err(Skip::Archived);
    }
    if row.trashed {
        return Err(Skip::Trashed);
    }
    if in_flight {
        return Err(Skip::Running);
    }
    if now > row.at + MAX_LATE {
        return Err(Skip::TooLate);
    }
    row.mode.clone().ok_or(Skip::ModeUnknown)
}

fn is_due(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now >= at + FIRE_DELAY
}

/// Fire every due arm once: claim it (the column is NULL before anything is
/// sent; a lost claim sends nothing), check [`fire_decision`], then `send`.
pub async fn tick<I, IF, S, SF>(db: &Db, now: DateTime<Utc>, mut in_flight: I, mut send: S) -> Vec<(String, Outcome)>
where
    I: FnMut(String) -> IF,
    IF: Future<Output = bool>,
    S: FnMut(String, &'static str, String) -> SF,
    SF: Future<Output = Result<(), String>>,
{
    let sql = format!(
        "SELECT r.id, r.limit_resume_at, r.limit_resume_mode, r.archived_at IS NOT NULL AS archived, {} AS trashed \
         FROM runs r LEFT JOIN projects p ON p.id = r.project_id WHERE r.limit_resume_at IS NOT NULL",
        crate::runs::auto_send::TRASHED_SQL,
    );
    let rows = match sqlx::query(&sql).fetch_all(db).await {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(event = "limit_resume_tick_failed", error = %e);
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for row in rows {
        let id: String = row.get("id");
        let raw: String = row.get("limit_resume_at");
        let at = parse(&raw);
        if at.is_some_and(|at| !is_due(at, now)) {
            continue;
        }
        let claimed = sqlx::query(
            "UPDATE runs SET limit_resume_at = NULL, limit_resume_mode = NULL WHERE id = ? AND limit_resume_at = ?",
        )
        .bind(&id)
        .bind(&raw)
        .execute(db)
        .await
        .is_ok_and(|r| r.rows_affected() == 1);
        if !claimed {
            continue;
        }
        set_offer(&id, None);
        let Some(at) = at else {
            tracing::warn!(event = "limit_resume_bad_time", run_id = %id, value = %raw);
            continue;
        };
        let arm = ArmRow { at, archived: row.get("archived"), trashed: row.get("trashed"), mode: row.get("limit_resume_mode") };
        let busy = in_flight(id.clone()).await;
        let outcome = match fire_decision(&arm, busy, now) {
            Err(skip) => Outcome::Skipped(skip),
            Ok(mode) => match send(id.clone(), MESSAGE, mode).await {
                Ok(()) => {
                    let mut fired = fired().lock().unwrap_or_else(|e| e.into_inner());
                    forget_old_fired(&mut fired, now);
                    fired.insert(id.clone(), at);
                    Outcome::Sent
                }
                Err(e) if e.starts_with("BUDGET_EXCEEDED") => Outcome::Skipped(Skip::Budget(e)),
                // A turn started between the check and the send: the user's own.
                Err(e) if e == crate::runs::auto_send::RUNNING => Outcome::Skipped(Skip::Running),
                Err(e) => Outcome::Skipped(Skip::Failed(e)),
            },
        };
        out.push((id, outcome));
    }
    out
}

/// How long the loop may sleep: until the earliest arm is due, at most [`MAX_SLEEP`].
async fn next_sleep(db: &Db, now: DateTime<Utc>) -> Duration {
    let earliest: Option<String> = sqlx::query_scalar("SELECT MIN(limit_resume_at) FROM runs WHERE limit_resume_at IS NOT NULL")
        .fetch_one(db)
        .await
        .unwrap_or(None);
    earliest
        .as_deref()
        .and_then(parse)
        .and_then(|at| (at + FIRE_DELAY - now).to_std().ok())
        .map_or(MAX_SLEEP, |d| d.clamp(Duration::from_secs(1), MAX_SLEEP))
}

/// Log each outcome; tell the UI the arm is gone; an OS notice for a loud skip.
async fn report(app: &AppHandle, db: &Db, outcomes: &[(String, Outcome)]) {
    for (run_id, outcome) in outcomes {
        match outcome {
            Outcome::Sent => tracing::info!(event = "limit_resume_sent", run_id = %run_id),
            Outcome::Skipped(skip) => {
                let detail = match skip {
                    Skip::Budget(e) | Skip::Failed(e) => e.as_str(),
                    _ => "",
                };
                tracing::info!(event = "limit_resume_skipped", run_id = %run_id, reason = skip.reason(), detail = %detail);
                if skip.loud() {
                    let row = sqlx::query("SELECT project_id, title FROM runs WHERE id = ?")
                        .bind(run_id)
                        .fetch_optional(db)
                        .await
                        .ok()
                        .flatten();
                    let (project_id, title): (String, Option<String>) =
                        row.map(|r| (r.get("project_id"), r.get("title"))).unwrap_or_default();
                    let _ = app.emit(
                        SKIPPED_EVENT,
                        serde_json::json!({
                            "run_id": run_id,
                            "project_id": project_id,
                            "title": title,
                            "reason": skip.reason(),
                            "detail": detail,
                        }),
                    );
                }
            }
        }
        emit_changed(Some(app), run_id);
    }
}

/// The timer loop. Arms live in the DB, so a restart picks them up again.
pub fn start(app: AppHandle, db: Db) {
    let _ = APP.set(app.clone());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK).await;
        loop {
            let registry = app.state::<RunRegistry>().inner().clone();
            let outcomes = tick(
                &db,
                Utc::now(),
                |id| {
                    let (db, registry) = (db.clone(), registry.clone());
                    async move { crate::runs::auto_send::turn_in_flight(&db, &registry, &id).await }
                },
                |id, text, mode| {
                    let app = app.clone();
                    async move { crate::runs::auto_send::send(&app, &id, text, Some(mode)).await }
                },
            )
            .await;
            report(&app, &db, &outcomes).await;
            let wait = next_sleep(&db, Utc::now()).await;
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = wake().notified() => {}
            }
        }
    });
}

/// What the quota notice and the composer chip show for a run.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LimitResumeInfo {
    /// The armed time (ISO UTC): "Will continue at HH:MM".
    pub resume_at: Option<String>,
    /// The detected reset the notice may offer ("Continue at HH:MM").
    pub reset_at: Option<String>,
}

pub async fn info(db: &Db, run_id: &str) -> Result<LimitResumeInfo, String> {
    let resume_at: Option<String> = sqlx::query_scalar("SELECT limit_resume_at FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .flatten();
    let reset_at = offer(run_id).map(fmt).or_else(|| resume_at.clone());
    Ok(LimitResumeInfo { resume_at, reset_at })
}

/// "Continue at HH:MM" on the quota notice. The time is the one detected for
/// the run, never one from the caller. The mode is the one the run last ran
/// in; from a paired device it passes the permission ceiling now, as
/// `resume_run` does, and that checked mode is what the later fire uses.
#[tauri::command]
pub async fn arm_limit_resume(
    app: AppHandle,
    db: State<'_, Db>,
    run_id: String,
) -> Result<LimitResumeInfo, String> {
    let at = offer(&run_id).ok_or_else(|| NO_RESET.to_string())?;
    let mode = crate::runs::auto_send::ran_mode(db.inner(), &run_id)
        .await
        .ok_or_else(|| crate::runs::auto_send::MODE_UNKNOWN.to_string())?;
    arm(db.inner(), &run_id, at, Some(mode.as_str())).await?;
    emit_changed(Some(&app), &run_id);
    info(db.inner(), &run_id).await
}

/// The composer chip's Cancel.
#[tauri::command]
pub async fn cancel_limit_resume(db: State<'_, Db>, run_id: String) -> Result<(), String> {
    cancel(db.inner(), &run_id).await;
    Ok(())
}

#[tauri::command]
pub async fn get_limit_resume(db: State<'_, Db>, run_id: String) -> Result<LimitResumeInfo, String> {
    info(db.inner(), &run_id).await
}

#[cfg(test)]
#[path = "limit_resume_tests.rs"]
mod tests;
