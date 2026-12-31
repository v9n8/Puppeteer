//! Run history of schedules (`schedule_firings`): one row per slot a tick
//! fired, skipped or failed to start, per "Run now" press, and per slot the
//! catch-up policy records as missed. The "Run history" tab reads it through
//! [`list`]; `schedules.last_*` keeps only the latest outcome for the list.
//!
//! Each schedule keeps its [`KEEP_PER_SCHEDULE`] newest rows by slot, pruned
//! in the transaction that writes a row. The rows stay while the schedule is
//! in the Trash and go with it on a purge (foreign key, `ON DELETE CASCADE`).

use super::{parse_stamp, stamp};
use crate::db::Db;
use chrono::{DateTime, Duration, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;

/// Rows kept per schedule, newest slots first.
pub const KEEP_PER_SCHEDULE: i64 = 100;
/// Later than this after its slot, a tick firing counts as a catch-up: a tick
/// is at most one 30 s sleep plus the last tick's work late, so more means the
/// app was closed or the machine asleep when the slot came.
pub const CATCH_UP_AFTER_SECS: i64 = 60;
/// Same limit as `last_message` (`runner::MAX_MESSAGE_CHARS`).
const MAX_MESSAGE_CHARS: usize = 500;
const MAX_PER_PAGE: i64 = 100;
const MAX_Q_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    OnTime,
    CatchUp,
    Manual,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::OnTime => "on_time",
            Trigger::CatchUp => "catch_up",
            Trigger::Manual => "manual",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Started,
    Skipped,
    Error,
    Missed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Started => "started",
            Status::Skipped => "skipped",
            Status::Error => "error",
            Status::Missed => "missed",
        }
    }
}

/// One row to write.
#[derive(Debug, Clone)]
pub struct NewFiring<'a> {
    pub schedule_id: &'a str,
    pub slot_at: DateTime<Utc>,
    /// `None` for a missed slot.
    pub fired_at: Option<DateTime<Utc>>,
    pub trigger: Trigger,
    pub status: Status,
    pub run_id: Option<&'a str>,
    /// `None`: taken from `message` ([`message_code`]).
    pub message_code: Option<&'a str>,
    pub message: Option<&'a str>,
}

/// `CatchUp` when the tick fired the slot more than [`CATCH_UP_AFTER_SECS`] late.
pub fn trigger_for(slot_at: DateTime<Utc>, fired_at: DateTime<Utc>) -> Trigger {
    if (fired_at - slot_at).num_seconds() > CATCH_UP_AFTER_SECS {
        Trigger::CatchUp
    } else {
        Trigger::OnTime
    }
}

/// The code of a coded backend error, `"<code>: <detail>"` or
/// `"<code>:<id>: <detail>"` (the shape the UI translates, `backendError.ts`);
/// `None` for any other text. The id part is never returned.
pub fn message_code(message: &str) -> Option<String> {
    let end = message.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    let (code, rest) = message.split_at(end);
    let rest = rest.strip_prefix(':')?;
    let coded = rest.starts_with(' ')
        || rest.split_once(": ").is_some_and(|(id, _)| !id.is_empty() && !id.contains(char::is_whitespace));
    (!code.is_empty() && coded).then(|| code.to_string())
}

/// Writes one row and prunes the schedule to its [`KEEP_PER_SCHEDULE`] newest
/// slots (ties: the lower id goes), both or neither. A row older than all the
/// kept ones (a late `missed`) is pruned by its own write: the history shows
/// the newest slots, not the newest writes.
pub async fn record(db: &Db, f: &NewFiring<'_>) -> Result<(), String> {
    let message: Option<String> = f.message.map(|m| m.chars().take(MAX_MESSAGE_CHARS).collect());
    let code = f.message_code.map(str::to_string).or_else(|| f.message.and_then(message_code));
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    // A started row's engine is the one its run started with (`runner::fire`
    // resolves a NULL schedule engine); any other row's is the schedule's.
    sqlx::query(
        "INSERT INTO schedule_firings
            (schedule_id, slot_at, fired_at, trigger, status, run_id, engine, message_code, message, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6,
            COALESCE(CASE WHEN ?5 = 'started' THEN (SELECT engine FROM runs WHERE id = ?6) END,
                     (SELECT engine FROM schedules WHERE id = ?1)),
            ?7, ?8, ?9)",
    )
    .bind(f.schedule_id)
    .bind(stamp(f.slot_at))
    .bind(f.fired_at.map(stamp))
    .bind(f.trigger.as_str())
    .bind(f.status.as_str())
    .bind(f.run_id)
    .bind(code)
    .bind(message)
    .bind(stamp(Utc::now()))
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    sqlx::query(
        "DELETE FROM schedule_firings WHERE schedule_id = ?1 AND id NOT IN
            (SELECT id FROM schedule_firings WHERE schedule_id = ?1 ORDER BY slot_at DESC, id DESC LIMIT ?2)",
    )
    .bind(f.schedule_id)
    .bind(KEEP_PER_SCHEDULE)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())
}

/// One `missed` row for a slot that was not fired (`trigger = on_time`,
/// `fired_at` / `run_id` / `message` NULL, engine = the schedule's), pruned
/// like any write. `message_code` says why. Returns the error: the caller
/// decides whether to log or pass it on.
pub async fn record_missed(db: &Db, schedule_id: &str, slot_at: DateTime<Utc>, message_code: &str) -> Result<(), String> {
    let f = NewFiring {
        schedule_id,
        slot_at,
        fired_at: None,
        trigger: Trigger::OnTime,
        status: Status::Missed,
        run_id: None,
        message_code: Some(message_code),
        message: None,
    };
    record(db, &f).await
}

/// Rows that came in a row as `skipped`, newest slot first; the first row of
/// any other status (started, error, missed, or a manual row) ends the run.
/// 0 when the newest is not skipped.
pub async fn skipped_in_a_row(db: &Db, schedule_id: &str) -> Result<u32, String> {
    let statuses: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM schedule_firings WHERE schedule_id = ? ORDER BY slot_at DESC, id DESC LIMIT ?",
    )
    .bind(schedule_id)
    .bind(KEEP_PER_SCHEDULE)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(statuses.iter().take_while(|s| *s == Status::Skipped.as_str()).count() as u32)
}

/// [`record`] for a slot a tick claimed. The outcome already happened (a
/// session may be running), so a failed write is logged and the tick goes on.
pub(crate) async fn record_in_tick(
    db: &Db,
    schedule_id: &str,
    slot_at: DateTime<Utc>,
    fired_at: DateTime<Utc>,
    status: Status,
    run_id: Option<&str>,
    message: Option<&str>,
) {
    let trigger = trigger_for(slot_at, fired_at);
    let f = NewFiring { schedule_id, slot_at, fired_at: Some(fired_at), trigger, status, run_id, message_code: None, message };
    log_failed(schedule_id, status, record(db, &f).await);
}

/// [`record`] for a "Run now" press at `at` (its slot and firing time). Logged
/// like [`record_in_tick`]: the press already started or failed.
pub(crate) async fn record_manual(
    db: &Db,
    schedule_id: &str,
    at: DateTime<Utc>,
    status: Status,
    run_id: Option<&str>,
    message: Option<&str>,
) {
    let f = NewFiring {
        schedule_id,
        slot_at: at,
        fired_at: Some(at),
        trigger: Trigger::Manual,
        status,
        run_id,
        message_code: None,
        message,
    };
    log_failed(schedule_id, status, record(db, &f).await);
}

fn log_failed(schedule_id: &str, status: Status, written: Result<(), String>) {
    if let Err(e) = written {
        tracing::warn!(event = "schedule_firing_record_failed", schedule_id = %schedule_id, status = status.as_str(), error = %e);
    }
}

/// `list_schedule_firings` input (C-2). `None` or a missing key is no filter;
/// a value given must be valid, else the query is refused
/// (`schedule_firings_invalid_query: <field>`). `from` (inclusive) and `to`
/// (exclusive) are RFC 3339 instants on the slot; `q` is a case-insensitive
/// (ASCII) substring of the schedule name, the project name or the message.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FiringQuery {
    pub schedule_id: Option<String>,
    pub project_id: Option<String>,
    /// A [`FiringCounts`] bucket other than `all`.
    pub result: Option<String>,
    pub trigger: Option<String>,
    pub engine: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub q: Option<String>,
    /// From 1. Signed, so a 0 or a negative reaches the coded refusal.
    pub page: i64,
    pub per_page: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FiringRow {
    pub id: i64,
    pub schedule_id: String,
    pub schedule_name: String,
    pub project_id: String,
    pub project_name: String,
    pub slot_at: String,
    pub fired_at: Option<String>,
    pub trigger: String,
    pub status: String,
    /// The run fields are `None` when the run is gone or in the Trash.
    pub run_id: Option<String>,
    pub run_status: Option<String>,
    pub run_end_reason: Option<String>,
    /// Whole seconds of a finished run.
    pub duration_s: Option<i64>,
    pub engine: Option<String>,
    pub message_code: Option<String>,
    pub message: Option<String>,
}

/// Rows per result under every filter but `result`. A started row whose run
/// is gone is only in `all`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FiringCounts {
    pub all: i64,
    pub done: i64,
    pub failed: i64,
    pub missed: i64,
    pub skipped: i64,
    pub running: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FiringPage {
    pub rows: Vec<FiringRow>,
    /// Rows matching every filter, `result` included.
    pub total: i64,
    pub counts: FiringCounts,
}

const RESULTS: [&str; 5] = ["done", "failed", "missed", "skipped", "running"];
const TRIGGERS: [&str; 3] = ["on_time", "catch_up", "manual"];
const ENGINES: [&str; 2] = ["claude", "codex"];

/// Only rows of live schedules in live projects, like `schedules::list`; the
/// run only when it exists and is not in the Trash. Every value is bound.
const FROM_WHERE: &str = "FROM schedule_firings f
     JOIN schedules s ON s.id = f.schedule_id AND s.deleted_at IS NULL
     JOIN projects p ON p.id = s.project_id AND p.deleted_at IS NULL
     LEFT JOIN runs r ON r.id = f.run_id AND r.deleted_at IS NULL
     WHERE (?1 IS NULL OR f.schedule_id = ?1) AND (?2 IS NULL OR s.project_id = ?2)
       AND (?3 IS NULL OR f.trigger = ?3) AND (?4 IS NULL OR f.engine = ?4)
       AND (?5 IS NULL OR f.slot_at >= ?5) AND (?6 IS NULL OR f.slot_at < ?6)
       AND (?7 IS NULL OR s.name LIKE ?7 ESCAPE '\\' OR p.name LIKE ?7 ESCAPE '\\' OR f.message LIKE ?7 ESCAPE '\\')";

/// The `result` bucket of a row; NULL for a started row with no live run.
const BUCKET: &str = "CASE WHEN f.status = 'missed' THEN 'missed'
     WHEN f.status = 'skipped' THEN 'skipped'
     WHEN f.status = 'error' THEN 'failed'
     WHEN r.status IN ('failed', 'cancelled') THEN 'failed'
     WHEN r.status IN ('running', 'fetched') THEN 'running'
     WHEN r.status = 'done' THEN 'done' END";

/// A checked [`FiringQuery`], as bound.
struct Filters {
    schedule_id: Option<String>,
    project_id: Option<String>,
    result: Option<String>,
    trigger: Option<String>,
    engine: Option<String>,
    from: Option<String>,
    to: Option<String>,
    like: Option<String>,
    limit: i64,
    offset: i64,
}

fn invalid(field: &str) -> String {
    format!("schedule_firings_invalid_query: {field}")
}

fn one_of(value: &Option<String>, allowed: &[&str], field: &str) -> Result<Option<String>, String> {
    match value {
        Some(v) if !allowed.contains(&v.as_str()) => Err(invalid(field)),
        v => Ok(v.clone()),
    }
}

/// An instant as stored slots compare with it. Slots are whole seconds, so a
/// fraction rounds up: `slot >= 10:00:00.5` and `slot < 10:00:00.5` both mean
/// the same as with 10:00:01.
fn bound(t: DateTime<Utc>) -> String {
    let whole = t.trunc_subsecs(0);
    stamp(if whole < t { whole + Duration::seconds(1) } else { whole })
}

fn check(q: &FiringQuery) -> Result<Filters, String> {
    if q.page < 1 {
        return Err(invalid("page"));
    }
    if !(1..=MAX_PER_PAGE).contains(&q.per_page) {
        return Err(invalid("per_page"));
    }
    let offset = (q.page - 1).checked_mul(q.per_page).ok_or_else(|| invalid("page"))?;
    let result = one_of(&q.result, &RESULTS, "result")?;
    let trigger = one_of(&q.trigger, &TRIGGERS, "trigger")?;
    let engine = one_of(&q.engine, &ENGINES, "engine")?;
    let from = match q.from.as_deref() {
        Some(s) => Some(parse_stamp(s).ok_or_else(|| invalid("from"))?),
        None => None,
    };
    let to = match q.to.as_deref() {
        Some(s) => Some(parse_stamp(s).ok_or_else(|| invalid("to"))?),
        None => None,
    };
    if let (Some(from), Some(to)) = (from, to) {
        if from >= to {
            return Err(invalid("to"));
        }
    }
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if text.is_some_and(|t| t.chars().count() > MAX_Q_CHARS) {
        return Err(invalid("q"));
    }
    Ok(Filters {
        schedule_id: q.schedule_id.clone(),
        project_id: q.project_id.clone(),
        result,
        trigger,
        engine,
        from: from.map(bound),
        to: to.map(bound),
        like: text.map(crate::commands::notes::like_pattern),
        limit: q.per_page,
        offset,
    })
}

/// Every count in one aggregate; `?8` is the `result` filter, used by `n_total` only.
fn counts_sql() -> String {
    format!(
        "SELECT COUNT(*) AS n_all,
            COALESCE(SUM(b = 'done'), 0) AS n_done, COALESCE(SUM(b = 'failed'), 0) AS n_failed,
            COALESCE(SUM(b = 'missed'), 0) AS n_missed, COALESCE(SUM(b = 'skipped'), 0) AS n_skipped,
            COALESCE(SUM(b = 'running'), 0) AS n_running, COALESCE(SUM(?8 IS NULL OR b = ?8), 0) AS n_total
         FROM (SELECT {BUCKET} AS b {FROM_WHERE})"
    )
}

fn page_sql() -> String {
    format!(
        "SELECT f.id, f.schedule_id, s.name AS schedule_name, s.project_id, p.name AS project_name,
            f.slot_at, f.fired_at, f.trigger, f.status, r.id AS run_id, r.status AS run_status,
            r.end_reason AS run_end_reason, r.started_at, r.finished_at, f.engine, f.message_code, f.message
         {FROM_WHERE} AND (?8 IS NULL OR {BUCKET} = ?8)
         ORDER BY f.slot_at DESC, f.id DESC LIMIT ?9 OFFSET ?10"
    )
}

/// One page of the run history, newest slot first, with its counts. The
/// query is checked before any SQL runs.
pub async fn list(db: &Db, query: &FiringQuery) -> Result<FiringPage, String> {
    let f = check(query)?;
    let c = sqlx::query(&counts_sql())
        .bind(&f.schedule_id)
        .bind(&f.project_id)
        .bind(&f.trigger)
        .bind(&f.engine)
        .bind(&f.from)
        .bind(&f.to)
        .bind(&f.like)
        .bind(&f.result)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let counts = FiringCounts {
        all: c.get("n_all"),
        done: c.get("n_done"),
        failed: c.get("n_failed"),
        missed: c.get("n_missed"),
        skipped: c.get("n_skipped"),
        running: c.get("n_running"),
    };
    let rows = sqlx::query(&page_sql())
        .bind(&f.schedule_id)
        .bind(&f.project_id)
        .bind(&f.trigger)
        .bind(&f.engine)
        .bind(&f.from)
        .bind(&f.to)
        .bind(&f.like)
        .bind(&f.result)
        .bind(f.limit)
        .bind(f.offset)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(FiringPage { rows: rows.iter().map(firing_row).collect(), total: c.get("n_total"), counts })
}

fn firing_row(r: &sqlx::sqlite::SqliteRow) -> FiringRow {
    let started = r.get::<Option<String>, _>("started_at").as_deref().and_then(parse_stamp);
    let finished = r.get::<Option<String>, _>("finished_at").as_deref().and_then(parse_stamp);
    FiringRow {
        id: r.get("id"),
        schedule_id: r.get("schedule_id"),
        schedule_name: r.get("schedule_name"),
        project_id: r.get("project_id"),
        project_name: r.get("project_name"),
        slot_at: r.get("slot_at"),
        fired_at: r.get("fired_at"),
        trigger: r.get("trigger"),
        status: r.get("status"),
        run_id: r.get("run_id"),
        run_status: r.get("run_status"),
        run_end_reason: r.get("run_end_reason"),
        duration_s: duration_s(started, finished),
        engine: r.get("engine"),
        message_code: r.get("message_code"),
        message: r.get("message"),
    }
}

/// Whole seconds from start to finish; `None` while running, or when the
/// clock went back in between (never a negative duration).
fn duration_s(started: Option<DateTime<Utc>>, finished: Option<DateTime<Utc>>) -> Option<i64> {
    let secs = (finished? - started?).num_seconds();
    (secs >= 0).then_some(secs)
}

#[cfg(test)]
#[path = "firings_tests.rs"]
mod tests;
