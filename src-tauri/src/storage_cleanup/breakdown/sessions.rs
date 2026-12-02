//! The Sessions rows: sessions in History (not in the Trash) of one engine,
//! matching the project and whose last activity is in the window. Cleaning one
//! moves its sessions to the Trash, so the row sizes what a purge of those
//! sessions removes (`runs::delete_single_run`): the run log and `<id>/`
//! folder, the pastes folder, the engine transcripts in every store, the task
//! file no other run uses, and the Rewind snapshot blobs only they need.
//! A session "Clear all sessions" keeps (`run_keep`) is counted as kept,
//! with its reason, and left out of the size.

use super::filter::Scope;
use super::snapshots::SnapshotUse;
use super::unlinked::Rollouts;
use super::Row;
use crate::commands::run_keep::keep_reason_sql;
use crate::commands::runs::is_plain_session_id;
use crate::commands::session_scope::session_dirs;
use crate::db::Db;
use crate::storage_cleanup::fs_safe::size_of;
use crate::storage_cleanup::trash::run_files;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(super) struct SessionRun {
    id: String,
    project_id: String,
    engine: String,
    project_path: String,
    session_id: Option<String>,
    transcript_path: Option<String>,
    session_cwd: Option<String>,
    input_path: Option<String>,
    /// Last activity, with the fallbacks the History list uses.
    active_at: Option<String>,
    kept_reason: Option<String>,
    /// A fork not started yet copies this session's transcript at its first
    /// resume, so a purge leaves the transcript.
    fork_waiting: bool,
}

pub(super) struct Sessions {
    runs: Vec<SessionRun>,
    /// Task file → every run (trashed ones too) using it as input or output.
    task_users: HashMap<String, Vec<String>>,
    /// Every Codex thread a run holds: a delete leaves their rollouts.
    codex_threads: HashSet<String>,
}

pub(super) async fn load(db: &Db) -> Result<Sessions, String> {
    let sql = format!(
        "SELECT r.id, r.project_id, r.engine, p.path, r.session_id, r.transcript_path, r.session_cwd, r.input_path, \
                COALESCE(r.last_activity_at, r.finished_at, r.started_at, r.created_at), {}, \
                EXISTS(SELECT 1 FROM runs f WHERE f.forked_from_run_id = r.id AND f.session_id IS NULL) \
         FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.deleted_at IS NULL AND p.deleted_at IS NULL",
        // The rule "Clear all sessions" follows: a cleaned row keeps the same sessions.
        keep_reason_sql("r")
    );
    let rows = sqlx::query(&sql).fetch_all(db).await.map_err(|e| e.to_string())?;
    let mut runs = Vec::with_capacity(rows.len());
    for row in rows {
        use sqlx::Row as _;
        let get = |i: usize| row.try_get::<Option<String>, _>(i).map_err(|e| e.to_string());
        runs.push(SessionRun {
            id: row.try_get(0).map_err(|e| e.to_string())?,
            project_id: row.try_get(1).map_err(|e| e.to_string())?,
            engine: row.try_get(2).map_err(|e| e.to_string())?,
            project_path: row.try_get(3).map_err(|e| e.to_string())?,
            session_id: get(4)?,
            transcript_path: get(5)?,
            session_cwd: get(6)?,
            input_path: get(7)?,
            active_at: get(8)?,
            kept_reason: get(9)?,
            fork_waiting: row.try_get::<i64, _>(10).map_err(|e| e.to_string())? != 0,
        });
    }
    let refs: Vec<(String, String, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, engine, session_id, input_path, output_path FROM runs").fetch_all(db).await.map_err(|e| e.to_string())?;
    let mut task_users: HashMap<String, Vec<String>> = HashMap::new();
    let mut codex_threads = HashSet::new();
    for (id, engine, session, input, output) in refs {
        if engine == "codex" {
            codex_threads.extend(session);
        }
        for path in [input, output].into_iter().flatten() {
            task_users.entry(path).or_default().push(id.clone());
        }
    }
    Ok(Sessions { runs, task_users, codex_threads })
}

/// Where the files of a session live.
pub(super) struct Stores<'a> {
    pub app_data: &'a Path,
    /// Claude `projects/` folders: `~/.claude`'s and every account's.
    pub claude: &'a [PathBuf],
    pub rollouts: Option<&'a Rollouts>,
    pub snapshots: Option<&'a SnapshotUse>,
}

/// The row of `engine`'s sessions in `scope`.
pub(super) fn row(id: &'static str, engine: &str, sessions: &Sessions, scope: &Scope, stores: &Stores) -> Row {
    let mut row = Row::new(id);
    let mut going: HashSet<&str> = HashSet::new();
    for run in &sessions.runs {
        if run.engine != engine || !scope.wants_project(&run.project_id) || !scope.window.contains_stamp(run.active_at.as_deref()) {
            continue;
        }
        match &run.kept_reason {
            Some(reason) => row.keep(reason),
            None => {
                going.insert(&run.id);
            }
        }
    }
    let mut paths: BTreeSet<PathBuf> = BTreeSet::new();
    for run in sessions.runs.iter().filter(|r| going.contains(r.id.as_str())) {
        paths.extend(run_files(&run.project_path, &run.id, None));
        paths.insert(stores.app_data.join("pastes").join(&run.id));
        if !run.fork_waiting {
            paths.extend(transcripts(run, sessions, stores));
        }
        // A task file goes when no run outside this set still uses it.
        if let Some(input) = &run.input_path {
            if sessions.task_users.get(input).is_some_and(|users| users.iter().all(|u| going.contains(u.as_str()))) {
                paths.insert(PathBuf::from(input));
            }
        }
    }
    for path in &paths {
        row.add(size_of(path));
    }
    if let Some(snapshots) = stores.snapshots {
        let share = snapshots.share(|run| going.contains(run));
        // Freed at the next snapshot sweep, and a blob shared with the other
        // engine's sessions is in neither row.
        row.estimated = share.1 > 0;
        row.add(share);
    }
    row
}

/// Every engine transcript of `run`'s session, as a delete finds them.
fn transcripts(run: &SessionRun, sessions: &Sessions, stores: &Stores) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = run.transcript_path.iter().filter(|t| !t.is_empty()).map(PathBuf::from).collect();
    let Some(session) = run.session_id.as_deref().filter(|s| is_plain_session_id(s)) else { return found };
    match run.engine.as_str() {
        "claude" => {
            for dir in session_dirs(stores.claude, run.session_cwd.as_deref().unwrap_or(&run.project_path)) {
                found.push(dir.join(format!("{session}.jsonl")));
                found.push(dir.join(session));
            }
        }
        "codex" => {
            if let Some(rollouts) = stores.rollouts {
                found.extend(rollouts.thread_files(session, &sessions.codex_threads).into_iter().map(Path::to_path_buf));
            }
        }
        _ => {}
    }
    found
}
