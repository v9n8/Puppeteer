//! Auto-archive (CA-38): a finished session nobody touched for N days goes to
//! the archive on its own; off ("0") by default. Only an archive, which
//! Unarchive undoes, never a delete. Each session is stamped through
//! `run_archive::archive_tree`, so a conductor takes its workers under one
//! stamp and an active one is refused exactly as from the History menu.
//!
//! A round takes the sessions that turned N days old since the previous round
//! (the record keeps that round's cutoff); the first round takes every one older
//! than N days. So a session the user unarchives by hand stays in History until
//! it is used again and ages anew: Unarchive (and the Undo of an archive) keep
//! `last_activity_at`, which orders History, as it was.
//!
//! The same window has a known cost (accepted, CR R-2): a session kept back in the
//! round where it passed the cutoff (pinned, protected, busy, refused, or in the
//! Trash then) is not taken by a later round once it is free again. It stays in
//! History until the user archives it by hand; the Settings hint says so.
//!
//! N and the record are per machine: local-only for Remote Control
//! (`remote::guard`) and left out of a settings backup, like the cleanup's.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tauri::{Emitter, Manager};

use super::{MAX_DAYS, MIN_DAYS};
use crate::db::Db;
use crate::runs::RunRegistry;

/// Age in days, as a whole number; "0" (the default) = off.
pub const DAYS_SETTING: &str = "archive_auto_days";
/// The last round as JSON: [`LastRound`].
pub const LAST_SETTING: &str = "archive_auto_last";
/// Sent after a round archived something: `{run_ids, archived_at}`, the shape
/// `set_run_archived` returns, so the windows mark those runs the same way.
pub const ARCHIVED_EVENT: &str = "run:archived";

/// The record of the last round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastRound {
    pub at: String,
    /// Activity before this was old enough; the next round starts here.
    pub cutoff: String,
    /// Sessions archived (their workers not counted).
    pub sessions: u32,
    /// Sessions the archive refused or failed on (logged).
    pub errors: u32,
}

#[derive(Clone, Serialize)]
struct ArchivedPayload {
    run_ids: Vec<String>,
    archived_at: String,
}

/// A stored N: 7–3650, else 0. Unlike the cleanup's N, anything unreadable is
/// "off": this one changes the user's History, so it never starts on a guess.
fn parse_days(value: Option<&str>) -> u32 {
    match value.map(str::trim).and_then(|v| v.parse::<u32>().ok()) {
        Some(n) if (MIN_DAYS..=MAX_DAYS).contains(&n) => n,
        _ => 0,
    }
}

async fn read(db: &Db, key: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
}

/// A run as a round sees it. Workers count with their session.
struct Candidate {
    id: String,
    conductor: Option<String>,
    status: String,
    /// Pinned or protected: the user keeps it in sight.
    held: bool,
    /// `running` in the table or waiting to resume after a restart.
    busy: bool,
    /// Last activity; None when it does not parse (then never old).
    active_at: Option<DateTime<Utc>>,
}

/// Runs not archived and not in the Trash (nor in a trashed project).
async fn candidates(db: &Db) -> Result<Vec<Candidate>, String> {
    let rows = sqlx::query(
        "SELECT r.id, r.conductor_run_id, r.status, r.pinned, r.protected, r.interrupted_pending, \
                COALESCE(r.last_activity_at, r.finished_at, r.started_at, r.created_at) AS active_at \
         FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.archived_at IS NULL AND r.deleted_at IS NULL AND p.deleted_at IS NULL",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let get_flag = |col: &str| row.try_get::<i64, _>(col).map(|v| v != 0).map_err(|e| e.to_string());
        let status: Option<String> = row.try_get("status").map_err(|e| e.to_string())?;
        let active_at: Option<String> = row.try_get("active_at").map_err(|e| e.to_string())?;
        out.push(Candidate {
            held: get_flag("pinned")? || get_flag("protected")?,
            busy: get_flag("interrupted_pending")? || status.as_deref() == Some("running"),
            id: row.try_get("id").map_err(|e| e.to_string())?,
            conductor: row.try_get("conductor_run_id").map_err(|e| e.to_string())?,
            status: status.unwrap_or_default(),
            active_at: active_at
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|at| at.with_timezone(&Utc)),
        });
    }
    Ok(out)
}

/// The sessions to archive: `done`, not held, not busy, not live, with the
/// latest activity of the session and its workers in `[since, cutoff)`. A worker
/// that is held, busy or live keeps its whole session; a worker never goes alone.
fn pick(runs: &[Candidate], live: &HashSet<String>, since: Option<DateTime<Utc>>, cutoff: DateTime<Utc>) -> Vec<String> {
    let mut workers: HashMap<&str, Vec<&Candidate>> = HashMap::new();
    for run in runs {
        if let Some(session) = run.conductor.as_deref().filter(|c| *c != run.id) {
            workers.entry(session).or_default().push(run);
        }
    }
    let blocked = |r: &Candidate| r.held || r.busy || live.contains(&r.id);
    let mut picked = Vec::new();
    for session in runs.iter().filter(|r| r.conductor.as_deref().is_none_or(|c| c == r.id)) {
        if session.status != "done" {
            continue;
        }
        let tree: Vec<&Candidate> =
            std::iter::once(session).chain(workers.get(session.id.as_str()).into_iter().flatten().copied()).collect();
        if tree.iter().any(|r| blocked(r)) {
            continue;
        }
        let Some(latest) = tree.iter().map(|r| r.active_at).collect::<Option<Vec<_>>>().and_then(|t| t.into_iter().max())
        else {
            continue;
        };
        if latest < cutoff && since.is_none_or(|s| latest >= s) {
            picked.push(session.id.clone());
        }
    }
    picked.sort();
    picked
}

/// What one round did.
pub(crate) struct Round {
    pub record: LastRound,
    /// The sessions and the workers that moved with them.
    pub run_ids: Vec<String>,
}

/// One round at `now` when it is due: N above 0 and no round in the last 24
/// hours. The record is stored even when nothing was old enough.
pub(crate) async fn run(db: &Db, registry: &RunRegistry, now: DateTime<Utc>) -> Result<Option<Round>, String> {
    let days = parse_days(read(db, DAYS_SETTING).await?.as_deref());
    let last: Option<LastRound> = read(db, LAST_SETTING).await?.and_then(|v| serde_json::from_str(&v).ok());
    let stamp = |s: &str| DateTime::parse_from_rfc3339(s).ok().map(|at| at.with_timezone(&Utc));
    let last_at = last.as_ref().and_then(|l| stamp(&l.at));
    if !super::runner::should_run(now, last_at, days, true) {
        return Ok(None);
    }
    let cutoff = now - chrono::TimeDelta::days(i64::from(days));
    let since = last.as_ref().and_then(|l| stamp(&l.cutoff));
    let live: HashSet<String> = registry.lock().await.keys().cloned().collect();
    let sessions = pick(&candidates(db).await?, &live, since, cutoff);

    let at = now.to_rfc3339();
    let (mut run_ids, mut archived, mut errors) = (Vec::new(), 0, 0);
    for id in &sessions {
        match crate::commands::run_archive::archive_tree(db, registry, id, &at).await {
            Ok(ids) => {
                archived += u32::from(!ids.is_empty());
                run_ids.extend(ids);
            }
            Err(e) => {
                errors += 1;
                tracing::warn!(event = "archive_auto_failed", run_id = %id, error = %e);
            }
        }
    }
    // A longer N moves the cutoff back: keep the later one, so a session the
    // user unarchived after an earlier round is not taken again.
    let next = since.map_or(cutoff, |s| s.max(cutoff));
    let record = LastRound { at, cutoff: next.to_rfc3339(), sessions: archived, errors };
    let json = serde_json::to_string(&record).map_err(|e| e.to_string())?;
    crate::commands::settings::set_setting(db, LAST_SETTING, &json).await?;
    tracing::info!(event = "archive_auto_done", days, sessions = archived, runs = run_ids.len(), errors);
    Ok(Some(Round { record, run_ids }))
}

/// The runner's hourly check: a round when due, then the windows and a paired
/// phone hear what moved.
pub(super) async fn tick(app: &tauri::AppHandle, db: &Db) {
    let Some(registry) = app.try_state::<RunRegistry>() else {
        return;
    };
    let round = match run(db, registry.inner(), Utc::now()).await {
        Ok(Some(round)) => round,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(event = "archive_auto_round_failed", error = %e);
            return;
        }
    };
    if round.run_ids.is_empty() {
        return;
    }
    let payload = ArchivedPayload { run_ids: round.run_ids, archived_at: round.record.at };
    let _ = app.emit(ARCHIVED_EVENT, payload);
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::ListsChanged);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::run_archive::unarchive_tree;
    use crate::commands::session_flags::tests::{add_run, test_db};
    use crate::commands::settings::set_setting;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-11-27T12:00:00Z").unwrap().with_timezone(&Utc)
    }

    fn ago(days: i64) -> String {
        (now() - chrono::TimeDelta::days(days)).to_rfc3339()
    }

    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(db).await.unwrap();
    }

    /// A finished session `id` in p1, last active `days` ago.
    async fn session(db: &Db, id: &str, days: i64) {
        add_run(db, id, "p1", None).await;
        sqlx::query("UPDATE runs SET status = 'done', last_activity_at = ? WHERE id = ?")
            .bind(ago(days))
            .bind(id)
            .execute(db)
            .await
            .unwrap();
    }

    async fn archived(db: &Db) -> Vec<(String, String)> {
        sqlx::query_as("SELECT id, archived_at FROM runs WHERE archived_at IS NOT NULL ORDER BY id")
            .fetch_all(db)
            .await
            .unwrap()
    }

    async fn round(db: &Db, at: DateTime<Utc>) -> Option<Round> {
        run(db, &crate::runs::new_registry(), at).await.unwrap()
    }

    #[test]
    fn days_take_the_valid_range_else_off() {
        for (value, want) in
            [(None, 0), (Some(""), 0), (Some("abc"), 0), (Some("3"), 0), (Some("0"), 0), (Some(" 7 "), 7), (Some("3650"), 3650), (Some("5000"), 0)]
        {
            assert_eq!(parse_days(value), want, "{value:?}");
        }
    }

    #[tokio::test]
    async fn off_by_default_archives_nothing() {
        let db = test_db().await;
        session(&db, "old", 400).await;
        assert!(round(&db, now()).await.is_none());
        set_setting(&db, DAYS_SETTING, "0").await.unwrap();
        assert!(round(&db, now()).await.is_none());
        assert!(archived(&db).await.is_empty());
        assert!(read(&db, LAST_SETTING).await.unwrap().is_none(), "no round, no record");
    }

    #[tokio::test]
    async fn an_old_finished_session_is_archived_and_the_others_stay() {
        let db = test_db().await;
        set_setting(&db, DAYS_SETTING, "30").await.unwrap();
        for (id, days) in [("old", 40), ("recent", 10), ("pinned", 40), ("protected", 40), ("running", 40), ("waiting", 40), ("failed", 40), ("trashed", 40)] {
            session(&db, id, days).await;
        }
        exec(&db, "UPDATE runs SET pinned = 1 WHERE id = 'pinned'").await;
        exec(&db, "UPDATE runs SET protected = 1 WHERE id = 'protected'").await;
        exec(&db, "UPDATE runs SET status = 'running' WHERE id = 'running'").await;
        exec(&db, "UPDATE runs SET interrupted_pending = 1 WHERE id = 'waiting'").await;
        exec(&db, "UPDATE runs SET status = 'failed' WHERE id = 'failed'").await;
        exec(&db, "UPDATE runs SET deleted_at = 'x' WHERE id = 'trashed'").await;
        // A session of a trashed project stays too.
        add_run(&db, "in-trashed-project", "p2", None).await;
        exec(&db, "UPDATE runs SET status = 'done' WHERE id = 'in-trashed-project'").await;
        exec(&db, "UPDATE projects SET deleted_at = 'x' WHERE id = 'p2'").await;

        let done = round(&db, now()).await.unwrap();
        assert_eq!(done.run_ids, ["old"]);
        assert_eq!((done.record.sessions, done.record.errors), (1, 0));
        assert_eq!(archived(&db).await, [("old".to_string(), now().to_rfc3339())]);
    }

    #[tokio::test]
    async fn a_conductor_takes_its_workers_and_a_worker_never_goes_alone() {
        let db = test_db().await;
        set_setting(&db, DAYS_SETTING, "30").await.unwrap();
        for (id, days) in [("c", 40), ("w1", 50), ("w2", 45), ("young", 5), ("yw", 60), ("pc", 40), ("pw", 40)] {
            session(&db, id, days).await;
        }
        exec(&db, "UPDATE runs SET conductor_run_id = 'c', role = 'worker' WHERE id IN ('w1', 'w2')").await;
        // An old worker of a recent conductor, and a pinned worker of an old one.
        exec(&db, "UPDATE runs SET conductor_run_id = 'young', role = 'worker' WHERE id = 'yw'").await;
        exec(&db, "UPDATE runs SET conductor_run_id = 'pc', role = 'worker', pinned = 1 WHERE id = 'pw'").await;

        let done = round(&db, now()).await.unwrap();
        assert_eq!(done.run_ids, ["c", "w1", "w2"]);
        assert_eq!(done.record.sessions, 1);
        let stamps: HashSet<String> = archived(&db).await.into_iter().map(|(_, at)| at).collect();
        assert_eq!(stamps.len(), 1, "one stamp for the whole session");

        // A worker active recently keeps its conductor until it ages too.
        let db = test_db().await;
        set_setting(&db, DAYS_SETTING, "30").await.unwrap();
        session(&db, "c", 40).await;
        session(&db, "w", 3).await;
        exec(&db, "UPDATE runs SET conductor_run_id = 'c', role = 'worker' WHERE id = 'w'").await;
        assert!(round(&db, now()).await.unwrap().run_ids.is_empty());
    }

    #[tokio::test]
    async fn a_round_runs_once_a_day_and_never_takes_back_an_unarchived_session() {
        let db = test_db().await;
        set_setting(&db, DAYS_SETTING, "30").await.unwrap();
        session(&db, "a", 40).await;
        session(&db, "b", 29).await;
        assert_eq!(round(&db, now()).await.unwrap().run_ids, ["a"]);
        // Within 24 hours: no round.
        assert!(round(&db, now() + chrono::TimeDelta::hours(23)).await.is_none());

        // The user brings `a` back; two days on, `b` turned 31 days old.
        unarchive_tree(&db, "a").await.unwrap();
        let later = now() + chrono::TimeDelta::days(2);
        assert_eq!(round(&db, later).await.unwrap().run_ids, ["b"]);
        assert_eq!(archived(&db).await.into_iter().map(|(id, _)| id).collect::<Vec<_>>(), ["b"]);

        // A longer N later does not take `a` back either.
        set_setting(&db, DAYS_SETTING, "90").await.unwrap();
        assert!(round(&db, later + chrono::TimeDelta::days(2)).await.unwrap().run_ids.is_empty());
        let record: LastRound = serde_json::from_str(&read(&db, LAST_SETTING).await.unwrap().unwrap()).unwrap();
        assert_eq!(record.cutoff, (later - chrono::TimeDelta::days(30)).to_rfc3339(), "the later cutoff stays");
    }

    #[test]
    fn the_keys_are_local_only_and_left_out_of_a_backup() {
        for key in [DAYS_SETTING, LAST_SETTING] {
            assert!(!crate::remote::guard::remote_may_set_setting(key), "{key}");
            assert!(!crate::commands::settings::is_portable_setting(key), "{key}");
        }
    }
}
