//! Scheduled prompts (`orchestration.schedules`, report §5.2.4): open a new
//! session in a project and send it a prompt on a timer — every N minutes,
//! daily, on some weekdays, or once — only while the app is open.
//!
//! - [`Timing`], [`next_run`] (pure): when a schedule comes due next.
//! - [`runner`]: the 30 s loop. It fires through `start_run_inner`, the path
//!   every run takes (credential broker + shim, no token in the env, Rewind
//!   snapshot), and does nothing while [`FEATURE`] is off.
//! - [`commands`]: list / save / delete / switch on, for the Schedules screen.
//!
//! A scheduled run has nobody watching it (AWOG `schedule-propose-tool.ts`),
//! so only the person at this machine starts one: an agent can only propose
//! a schedule (MCP tool `schedule_propose`: `proposed = 1`, off, never fires
//! until approved from the screen, [`approve`], or saved there).

pub mod approve;
pub mod blocked;
pub mod catch_up;
pub mod commands;
pub mod firings;
pub mod last_run;
pub mod issues;
pub mod pause;
pub mod pins;
pub mod runner;
mod start_error;
mod timing;

use crate::db::Db;
use last_run::{COLUMNS as LAST_RUN_COLUMNS, JOIN as LAST_RUN_JOIN};
use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;

pub const FEATURE: &str = "orchestration.schedules";
/// Emitted after every write, so an open Schedules screen reloads.
pub const CHANGED_EVENT: &str = "schedules:changed";

/// Longest interval: a week (longer is a weekly timing).
pub const MAX_INTERVAL_MINUTES: u32 = 7 * 24 * 60;
/// Modes a schedule may run in. `plan` (read and think, no writes) is the
/// default and the only one an agent proposes. In `default` a tool that needs
/// approval waits for someone to answer, which blocks the next firings; `auto`
/// declines what its classifier cannot approve instead of asking.
pub const PERMISSION_MODES: &[&str] = &["plan", "auto", "default", "acceptEdits", "bypassPermissions"];
const ENGINES: &[&str] = &["claude", "codex"];
const MAX_NAME_CHARS: usize = 200;
const MAX_PROMPT_CHARS: usize = 20_000;
/// Days scanned for the next daily / weekly slot (weekly needs at most 8):
/// a broken timing ends as `None` instead of a long loop.
const MAX_DAY_SCAN: i64 = 14;

/// When a schedule fires, in the machine's local time. Stored as JSON in
/// `schedules.timing`; the MCP tool writes the same shape. Rows written before
/// `times` existed hold one `time`: they still read ([`timing::TimingWire`])
/// and are written back as `times` on their next save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", try_from = "timing::TimingWire")]
pub enum Timing {
    /// Every N minutes. With `anchor` (`HH:MM`) the slots are fixed wall-clock
    /// times, anchor + k·N each day, so a late tick never shifts them; without
    /// one, N after the last run.
    Interval {
        every_minutes: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        anchor: Option<String>,
    },
    /// `HH:MM` times, ascending, every day.
    Daily { times: Vec<String> },
    /// `HH:MM` times, ascending, on these days, 0 = Sunday … 6 = Saturday.
    Weekly { weekdays: Vec<u8>, times: Vec<String> },
    /// `YYYY-MM-DDTHH:MM`, one time only.
    Once { at: String },
}

impl Timing {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Timing::Interval { every_minutes, .. } if !(1..=MAX_INTERVAL_MINUTES).contains(every_minutes) => {
                Err(format!("every_minutes must be 1–{MAX_INTERVAL_MINUTES}"))
            }
            Timing::Interval { every_minutes, anchor } => {
                anchor.as_deref().map_or(Ok(()), |a| timing::check_anchor(*every_minutes, a))
            }
            Timing::Daily { times } => timing::check_times(times),
            Timing::Weekly { weekdays, times } => {
                if weekdays.is_empty() || weekdays.iter().any(|d| *d > 6) {
                    return Err("schedule_weekdays_invalid: Weekdays must be 0 (Sunday) … 6 (Saturday), at least one.".into());
                }
                timing::check_times(times)
            }
            Timing::Once { at } => once_at(at)
                .map(|_| ())
                .ok_or_else(|| format!("invalid date and time \"{at}\": expected YYYY-MM-DDTHH:MM")),
        }
    }
}

fn bad_time(time: &str) -> String {
    format!("invalid time \"{time}\": expected HH:MM (24 h)")
}

fn time_of_day(s: &str) -> Option<NaiveTime> {
    (s.len() == 5).then(|| NaiveTime::parse_from_str(s, "%H:%M").ok()).flatten()
}

fn once_at(s: &str) -> Option<NaiveDateTime> {
    (s.len() == 16).then(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()).flatten()
}

/// `naive` on the wall clock of `tz`: the first of the two on a repeated hour,
/// an hour later in a skipped one (a 02:30 slot runs at 03:30 the night clocks
/// go forward instead of not at all).
fn at_local<Tz: TimeZone>(tz: &Tz, naive: NaiveDateTime) -> Option<DateTime<Tz>> {
    tz.from_local_datetime(&naive)
        .earliest()
        .or_else(|| tz.from_local_datetime(&(naive + Duration::hours(1))).earliest())
}

/// The first moment strictly after `from` that `timing` comes due, `None`
/// when nothing comes next (a past `once`, an invalid timing). Always after
/// `from`, so the slot that just fired is never returned again, and missed
/// slots collapse into one: the loop re-anchors from the time it fired.
pub fn next_run<Tz: TimeZone>(timing: &Timing, from: &DateTime<Tz>) -> Option<DateTime<Utc>> {
    timing.validate().ok()?;
    match timing {
        Timing::Interval { every_minutes, anchor: None } => {
            Some(from.with_timezone(&Utc) + Duration::minutes(i64::from(*every_minutes)))
        }
        Timing::Once { at } => at_local(&from.timezone(), once_at(at)?)
            .filter(|t| t > from)
            .map(|t| t.with_timezone(&Utc)),
        _ => timing::next_slot(timing, from),
    }
}

/// How instants are stored (`next_run_at`, `last_run_at`).
pub(crate) fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub(crate) fn parse_stamp(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&Utc))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Schedule {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub prompt: String,
    /// `None` only on a proposal (and old data the runner still takes).
    pub engine: Option<String>,
    /// The account, model and effort pins ([`pins`]); `None` = follow the Project.
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: String,
    /// `None` when the stored JSON does not parse: shown, never due.
    pub timing: Option<Timing>,
    pub enabled: bool,
    pub proposed: bool,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub last_run_id: Option<String>,
    pub last_status: Option<String>,
    pub last_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Failed tick firings in a row ([`pause`]).
    pub consecutive_failures: i64,
    /// Why the app switched it off (`pause::REPEATED_FAILURES`); cleared when switched on.
    pub paused_reason: Option<String>,
    /// The run of `last_run_id` as it ended; None when none, purged or in the Trash.
    pub last_run: Option<last_run::LastRun>,
    /// Missed-slot policy ([`catch_up::POLICIES`]).
    pub catch_up: String,
    /// What the config health pin checks find on it; filled by `list_schedules` only.
    pub issues: Vec<issues::ScheduleIssue>,
    /// The session that blocked the last slot, while it still runs; filled by
    /// `list_schedules` only ([`blocked::mark`]).
    pub blocked_by_run_id: Option<String>,
    /// The Session whose agent proposed it; kept after the review.
    pub proposed_by_run_id: Option<String>,
    /// That Session's title: '' when it has none, `None` when it is gone or in the Trash
    /// (and on the runner's reads, which do not read `runs`).
    pub proposed_by_run_title: Option<String>,
}

const COLUMNS: &str = "id, project_id, name, prompt, engine, account_id, model, effort, permission_mode, timing, enabled, proposed, \
     next_run_at, last_run_at, last_run_id, last_status, last_message, created_at, updated_at, consecutive_failures, paused_reason, catch_up, \
     proposed_by_run_id";
/// Read with `last_run`: the runner's reads take `schedules` only.
const SOURCE_TITLE: &str = "(SELECT COALESCE(title, '') FROM runs WHERE runs.id = schedules.proposed_by_run_id AND runs.deleted_at IS NULL) \
     AS proposed_by_run_title";

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Schedule {
    Schedule {
        id: r.get("id"),
        project_id: r.get("project_id"),
        name: r.get("name"),
        prompt: r.get("prompt"),
        engine: r.get("engine"),
        account_id: r.get("account_id"),
        model: r.get("model"),
        effort: r.get("effort"),
        permission_mode: r.get("permission_mode"),
        timing: serde_json::from_str(r.get::<&str, _>("timing")).ok(),
        enabled: r.get::<i64, _>("enabled") != 0,
        proposed: r.get::<i64, _>("proposed") != 0,
        next_run_at: r.get("next_run_at"),
        last_run_at: r.get("last_run_at"),
        last_run_id: r.get("last_run_id"),
        last_status: r.get("last_status"),
        last_message: r.get("last_message"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
        consecutive_failures: r.get("consecutive_failures"),
        paused_reason: r.get("paused_reason"),
        last_run: last_run::from_row(r),
        catch_up: r.get("catch_up"),
        issues: Vec::new(),
        blocked_by_run_id: None,
        proposed_by_run_id: r.get("proposed_by_run_id"),
        proposed_by_run_title: r.try_get::<Option<String>, _>("proposed_by_run_title").ok().flatten(),
    }
}

pub async fn list(db: &Db) -> Result<Vec<Schedule>, String> {
    list_from(db, &format!(", {LAST_RUN_COLUMNS}, {SOURCE_TITLE} FROM schedules {LAST_RUN_JOIN}")).await
}

/// [`list`] without `last_run`, for the runner. It reads `schedules` only, so a
/// failing `runs` read skips one schedule's last-session check, not the tick.
pub(super) async fn list_for_runner(db: &Db) -> Result<Vec<Schedule>, String> {
    list_from(db, " FROM schedules").await
}

async fn list_from(db: &Db, from: &str) -> Result<Vec<Schedule>, String> {
    // A schedule in the Trash, or of a project in the trash, is kept for a
    // restore, but neither shows nor fires meanwhile.
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS}{from} \
         WHERE deleted_at IS NULL AND project_id IN (SELECT id FROM projects WHERE deleted_at IS NULL) \
         ORDER BY created_at, id"
    ))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(from_row).collect())
}

/// Switching on one with no slot to come (a past `once`).
pub(crate) const NO_TIME_LEFT: &str = "schedule_no_time_left: This schedule has no time left to run (a one-time schedule in the past?).";

/// [`get`]'s error for a missing or trashed one: coded, without the id (no UUID on screen).
pub(crate) const NOT_FOUND: &str = "schedule_not_found: This schedule no longer exists (deleted, or in the Trash).";

pub async fn get(db: &Db, id: &str) -> Result<Schedule, String> {
    get_from(db, id, &format!(", {LAST_RUN_COLUMNS}, {SOURCE_TITLE} FROM schedules {LAST_RUN_JOIN}")).await
}

/// [`get`] without `last_run`, for Run now: a failing `runs` read then reaches
/// the coded last-session check instead of failing the read with the raw error.
pub(super) async fn get_for_runner(db: &Db, id: &str) -> Result<Schedule, String> {
    get_from(db, id, " FROM schedules").await
}

async fn get_from(db: &Db, id: &str, from: &str) -> Result<Schedule, String> {
    sqlx::query(&format!("SELECT {COLUMNS}{from} WHERE id = ? AND deleted_at IS NULL"))
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .map(|r| from_row(&r))
        .ok_or_else(|| NOT_FOUND.to_string())
}

/// A schedule as the screen sends it. No `enabled`: only
/// [`set_enabled`] switches one on.
#[derive(Debug, Clone, Deserialize)]
pub struct ScheduleInput {
    /// `None` creates one.
    pub id: Option<String>,
    pub project_id: String,
    pub name: String,
    pub prompt: String,
    /// Blank or absent: the Project's effective engine at save time.
    pub engine: Option<String>,
    /// Blank or absent: follow the Project.
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: String,
    pub timing: Timing,
    /// Absent: [`catch_up::DEFAULT`] on a new one, the stored policy on an update.
    pub catch_up: Option<String>,
}

fn validate(input: &ScheduleInput) -> Result<(), String> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("name must be 1–{MAX_NAME_CHARS} characters"));
    }
    let prompt = input.prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(format!("prompt must be 1–{MAX_PROMPT_CHARS} characters"));
    }
    if let Some(e) = pins::wanted(input.engine.as_deref()) {
        if !ENGINES.contains(&e) {
            return Err(format!("schedule_engine_invalid: Unknown engine '{e}'. Pick Claude or Codex."));
        }
    }
    if !PERMISSION_MODES.contains(&input.permission_mode.as_str()) {
        return Err(format!("schedule_mode_invalid: Unknown permission mode '{}'.", input.permission_mode));
    }
    if let Some(policy) = &input.catch_up {
        catch_up::validate(policy)?;
    }
    input.timing.validate()
}

/// Create or update a schedule. A save is the review of an agent's proposal
/// (`proposed` goes back to 0). An enabled schedule stays on, with its next
/// slot computed again from `now`.
pub async fn save<Tz: TimeZone>(
    db: &Db,
    input: ScheduleInput,
    now: &DateTime<Tz>,
) -> Result<Schedule, String> {
    validate(&input)?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(&input.project_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    if !exists {
        return Err("schedule_project_not_found: The project of this schedule no longer exists. Pick another project.".into());
    }
    let stored = match &input.id {
        Some(id) => Some(get(db, id).await?),
        None => None,
    };
    let pins = pins::checked(db, &input, stored.as_ref()).await?;
    let timing = serde_json::to_string(&input.timing).map_err(|e| e.to_string())?;
    let updated_at = Utc::now().to_rfc3339();
    let id = match stored {
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO schedules (id, project_id, name, prompt, engine, account_id, model, effort, permission_mode, timing, catch_up, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(&input.project_id)
            .bind(input.name.trim())
            .bind(input.prompt.trim())
            .bind(&pins.engine)
            .bind(&pins.account_id)
            .bind(&pins.model)
            .bind(&pins.effort)
            .bind(&input.permission_mode)
            .bind(&timing)
            .bind(input.catch_up.as_deref().unwrap_or(catch_up::DEFAULT))
            .bind(&updated_at)
            .bind(&updated_at)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
            id
        }
        Some(old) => {
            let id = old.id.clone();
            let next = old.enabled.then(|| next_run(&input.timing, now)).flatten();
            sqlx::query(
                "UPDATE schedules SET project_id = ?, name = ?, prompt = ?, engine = ?, account_id = ?, model = ?, effort = ?,
                    permission_mode = ?, timing = ?, catch_up = COALESCE(?, catch_up), proposed = 0, enabled = ?, next_run_at = ?, updated_at = ?
                 WHERE id = ? AND deleted_at IS NULL",
            )
            .bind(&input.project_id)
            .bind(input.name.trim())
            .bind(input.prompt.trim())
            .bind(&pins.engine)
            .bind(&pins.account_id)
            .bind(&pins.model)
            .bind(&pins.effort)
            .bind(&input.permission_mode)
            .bind(&timing)
            .bind(&input.catch_up)
            .bind(next.is_some())
            .bind(next.map(stamp))
            .bind(&updated_at)
            .bind(&id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
            id
        }
    };
    get(db, &id).await
}

/// Switch a schedule on (next slot from `now`) or off. A proposal is switched
/// on by [`approve::approve`] (or saved first); a schedule with nothing to
/// come (a past `once`) cannot be switched on.
pub async fn set_enabled<Tz: TimeZone>(
    db: &Db,
    id: &str,
    enabled: bool,
    now: &DateTime<Tz>,
) -> Result<Schedule, String> {
    let s = get(db, id).await?;
    let next = if enabled {
        if s.proposed {
            return Err(approve::UNREVIEWED.into());
        }
        let next = s.timing.as_ref().and_then(|t| next_run(t, now));
        Some(next.ok_or(NO_TIME_LEFT)?)
    } else {
        None
    };
    // Switching on starts the failure count afresh; switching off keeps the pause label.
    sqlx::query(
        "UPDATE schedules SET enabled = ?1, next_run_at = ?2, updated_at = ?3,
            consecutive_failures = CASE WHEN ?1 THEN 0 ELSE consecutive_failures END,
            paused_reason = CASE WHEN ?1 THEN NULL ELSE paused_reason END
         WHERE id = ?4 AND deleted_at IS NULL",
    )
    .bind(enabled)
    .bind(next.map(stamp))
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    get(db, id).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::FixedOffset;

    /// Hanoi time: no daylight saving, so the wall clock is fixed.
    pub fn at(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }

    fn utc(s: &str) -> Option<DateTime<Utc>> {
        Some(at(s).with_timezone(&Utc))
    }

    pub fn daily(time: &str) -> Timing {
        Timing::Daily { times: vec![time.into()] }
    }

    pub fn interval(every_minutes: u32) -> Timing {
        Timing::Interval { every_minutes, anchor: None }
    }

    #[test]
    fn interval_counts_from_now() {
        let t = interval(90);
        assert_eq!(next_run(&t, &at("2026-11-08T23:00:00+07:00")), utc("2026-11-09T00:30:00+07:00"));
    }

    #[test]
    fn daily_is_today_until_the_time_passes() {
        let t = daily("08:30");
        assert_eq!(next_run(&t, &at("2026-11-08T08:00:00+07:00")), utc("2026-11-08T08:30:00+07:00"));
        // The slot that just fired is not returned again.
        assert_eq!(next_run(&t, &at("2026-11-08T08:30:00+07:00")), utc("2026-11-09T08:30:00+07:00"));
        // Month end rolls over.
        assert_eq!(next_run(&t, &at("2026-11-30T09:00:00+07:00")), utc("2026-12-01T08:30:00+07:00"));
    }

    #[test]
    fn weekly_picks_the_next_listed_day() {
        // 2026-11-08 is a Sunday.
        let t = Timing::Weekly { weekdays: vec![1, 5], times: vec!["09:00".into()] };
        assert_eq!(next_run(&t, &at("2026-11-08T12:00:00+07:00")), utc("2026-11-09T09:00:00+07:00"));
        assert_eq!(next_run(&t, &at("2026-11-09T09:00:00+07:00")), utc("2026-11-13T09:00:00+07:00"));
        let sunday = Timing::Weekly { weekdays: vec![0], times: vec!["07:00".into()] };
        assert_eq!(next_run(&sunday, &at("2026-11-08T08:00:00+07:00")), utc("2026-11-15T07:00:00+07:00"));
    }

    #[test]
    fn once_runs_only_while_it_is_ahead() {
        let t = Timing::Once { at: "2026-11-09T07:15".into() };
        assert_eq!(next_run(&t, &at("2026-11-08T12:00:00+07:00")), utc("2026-11-09T07:15:00+07:00"));
        assert_eq!(next_run(&t, &at("2026-11-09T07:15:00+07:00")), None);
    }

    #[test]
    fn local_time_is_the_wall_clock_of_now() {
        // The same timing and instant, seen from another time zone.
        let utc_now = at("2026-11-08T01:00:00+00:00");
        assert_eq!(next_run(&daily("08:30"), &utc_now), utc("2026-11-08T08:30:00+00:00"));
        let hanoi_now = utc_now.with_timezone(&FixedOffset::east_opt(7 * 3600).unwrap());
        assert_eq!(next_run(&daily("08:30"), &hanoi_now), utc("2026-11-08T08:30:00+07:00"));
    }

    #[test]
    fn invalid_timings_never_come_due() {
        let now = at("2026-11-08T12:00:00+07:00");
        for t in [
            interval(0),
            interval(MAX_INTERVAL_MINUTES + 1),
            daily("8:30"),
            daily("24:00"),
            daily("08:30:00"),
            Timing::Weekly { weekdays: vec![], times: vec!["08:30".into()] },
            Timing::Weekly { weekdays: vec![7], times: vec!["08:30".into()] },
            Timing::Once { at: "2026-11-09 07:15".into() },
            Timing::Once { at: "tomorrow".into() },
        ] {
            assert!(t.validate().is_err(), "{t:?}");
            assert_eq!(next_run(&t, &now), None, "{t:?}");
        }
    }

    #[test]
    fn timing_json_is_the_shape_the_mcp_tool_writes() {
        let cases = [
            (r#"{"kind":"interval","every_minutes":30}"#, interval(30)),
            (
                r#"{"kind":"interval","every_minutes":240,"anchor":"08:00"}"#,
                Timing::Interval { every_minutes: 240, anchor: Some("08:00".into()) },
            ),
            (r#"{"kind":"daily","times":["08:30","17:00"]}"#, Timing::Daily { times: vec!["08:30".into(), "17:00".into()] }),
            (
                r#"{"kind":"weekly","weekdays":[1,3],"times":["08:30","17:00"]}"#,
                Timing::Weekly { weekdays: vec![1, 3], times: vec!["08:30".into(), "17:00".into()] },
            ),
            (r#"{"kind":"once","at":"2026-11-09T08:30"}"#, Timing::Once { at: "2026-11-09T08:30".into() }),
        ];
        for (json, timing) in cases {
            assert_eq!(serde_json::from_str::<Timing>(json).unwrap(), timing);
            assert_eq!(serde_json::to_string(&timing).unwrap(), json);
        }
    }

    pub async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    pub fn input(id: Option<&str>, timing: Timing) -> ScheduleInput {
        ScheduleInput {
            id: id.map(str::to_string),
            project_id: "p1".into(),
            name: " Review PRs ".into(),
            prompt: "Review the open PRs".into(),
            engine: None,
            account_id: None,
            model: None,
            effort: None,
            permission_mode: "plan".into(),
            timing,
            catch_up: None,
        }
    }

    #[tokio::test]
    async fn a_new_schedule_starts_off_and_switching_on_sets_the_next_slot() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        let s = save(&db, input(None, daily("08:30")), &now).await.unwrap();
        assert_eq!(s.name, "Review PRs");
        assert!(!s.enabled && !s.proposed && s.next_run_at.is_none());

        let s = set_enabled(&db, &s.id, true, &now).await.unwrap();
        assert!(s.enabled);
        assert_eq!(s.next_run_at.as_deref(), Some("2026-11-08T01:30:00Z"));
        let s = set_enabled(&db, &s.id, false, &now).await.unwrap();
        assert!(!s.enabled && s.next_run_at.is_none());

        let past = save(&db, input(None, Timing::Once { at: "2026-11-01T08:00".into() }), &now).await.unwrap();
        let err = set_enabled(&db, &past.id, true, &now).await.unwrap_err();
        assert!(err.starts_with("schedule_no_time_left: "), "{err}");
        assert!(!get(&db, &past.id).await.unwrap().enabled);
    }

    #[tokio::test]
    async fn bad_input_is_refused() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        let mut cases = vec![input(None, daily("8:30"))];
        cases.push(ScheduleInput { name: "  ".into(), ..input(None, daily("08:30")) });
        cases.push(ScheduleInput { prompt: String::new(), ..input(None, daily("08:30")) });
        cases.push(ScheduleInput { engine: Some("gpt".into()), ..input(None, daily("08:30")) });
        cases.push(ScheduleInput { permission_mode: "dontAsk".into(), ..input(None, daily("08:30")) });
        cases.push(ScheduleInput { project_id: "nope".into(), ..input(None, daily("08:30")) });
        for case in cases {
            assert!(save(&db, case.clone(), &now).await.is_err(), "{case:?}");
        }
        let err = save(&db, ScheduleInput { project_id: "nope".into(), ..input(None, daily("08:30")) }, &now).await.unwrap_err();
        assert!(err.starts_with("schedule_project_not_found: ") && !err.contains("nope"), "coded, no id: {err}");
        let err = save(&db, ScheduleInput { permission_mode: "dontAsk".into(), ..input(None, daily("08:30")) }, &now).await.unwrap_err();
        assert_eq!(err, "schedule_mode_invalid: Unknown permission mode 'dontAsk'.");
        for weekdays in [vec![], vec![7]] {
            let err = save(&db, input(None, Timing::Weekly { weekdays, times: vec!["08:30".into()] }), &now).await.unwrap_err();
            assert!(err.starts_with("schedule_weekdays_invalid: "), "{err}");
        }
        assert!(list(&db).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn every_listed_mode_is_saved() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        for mode in PERMISSION_MODES {
            let saved = save(&db, ScheduleInput { permission_mode: mode.to_string(), ..input(None, daily("08:30")) }, &now)
                .await
                .unwrap();
            assert_eq!(saved.permission_mode, *mode);
        }
    }

    #[tokio::test]
    async fn a_proposal_runs_only_after_it_is_saved() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        sqlx::query(
            "INSERT INTO schedules (id, project_id, name, prompt, timing, proposed, created_at, updated_at)
             VALUES ('s1', 'p1', 'n', 'p', '{\"kind\":\"daily\",\"time\":\"09:00\"}', 1, 'c', 'c')",
        )
        .execute(&db)
        .await
        .unwrap();
        let err = set_enabled(&db, "s1", true, &now).await.unwrap_err();
        assert!(err.starts_with("schedule_proposed_unsaved: "), "coded: {err}");
        assert!(!get(&db, "s1").await.unwrap().enabled);
        let s = save(&db, input(Some("s1"), daily("09:00")), &now).await.unwrap();
        assert!(!s.proposed && !s.enabled, "saving reviews it, it stays off");
        assert!(set_enabled(&db, "s1", true, &now).await.unwrap().enabled);
    }

    #[tokio::test]
    async fn a_save_keeps_it_on() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        let id = save(&db, input(None, daily("08:30")), &now).await.unwrap().id;
        set_enabled(&db, &id, true, &now).await.unwrap();

        let s = save(&db, input(Some(&id), daily("10:00")), &now).await.unwrap();
        assert!(s.enabled);
        assert_eq!(s.next_run_at.as_deref(), Some("2026-11-08T03:00:00Z"), "slot moved with the time");
    }

    #[tokio::test]
    async fn schedules_of_a_project_in_the_trash_are_hidden() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        let s = save(&db, input(None, daily("08:30")), &now).await.unwrap();
        set_enabled(&db, &s.id, true, &now).await.unwrap();
        sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").execute(&db).await.unwrap();
        assert!(list(&db).await.unwrap().is_empty());
        // Kept for a restore.
        sqlx::query("UPDATE projects SET deleted_at = NULL WHERE id = 'p1'").execute(&db).await.unwrap();
        assert_eq!(list(&db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn schedules_go_with_their_project() {
        let db = db().await;
        let now = at("2026-11-08T08:00:00+07:00");
        save(&db, input(None, daily("08:30")), &now).await.unwrap();
        sqlx::query("DELETE FROM projects WHERE id = 'p1'").execute(&db).await.unwrap();
        assert!(list(&db).await.unwrap().is_empty());
    }
}
