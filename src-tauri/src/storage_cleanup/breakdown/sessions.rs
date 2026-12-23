//! The Sessions rows: sessions in History (not in the Trash) of one engine,
//! matching the project and whose last activity is in the window. Cleaning one
//! moves its sessions to the Trash, so the row sizes what a purge of those
//! sessions removes (`runs::delete_single_run`): the run log and `<id>/`
//! folder, the pastes folder, the engine transcripts in every store, the task
//! file no other run uses.
//! A session the bulk keep rule holds (`run_keep`) is counted as kept,
//! with its reason, and left out of the size; so is every session of a tree
//! that stays ([`pick`]). A side chat is no session of its own here: it
//! moves to the Trash, and is purged, with its session, so its files count
//! with that session's ([`tree_purge_paths`]).

use super::filter::Scope;
use super::unlinked::Rollouts;
use super::Row;
use crate::commands::run_keep::keep_reason_sql;
use crate::commands::runs::is_plain_session_id;
use crate::commands::session_scope::session_dirs;
use crate::db::Db;
use crate::storage_cleanup::fs_safe::size_of;
use crate::storage_cleanup::trash::run_files;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(super) struct SessionRun {
    pub(super) id: String,
    pub(super) project_id: String,
    pub(super) project_name: String,
    pub(super) engine: String,
    /// `runs.type`: `session`, `review_pr`, …
    pub(super) kind: String,
    pub(super) title: Option<String>,
    /// Synced from a CLI: a purge also takes it off the CLI's resume list.
    pub(super) mirrored: bool,
    project_path: String,
    session_id: Option<String>,
    transcript_path: Option<String>,
    session_cwd: Option<String>,
    input_path: Option<String>,
    pub(super) conductor_run_id: Option<String>,
    /// Last activity, with the fallbacks the History list uses.
    pub(super) active_at: Option<String>,
    pub(super) kept_reason: Option<String>,
    /// A fork not started yet copies this session's transcript at its first
    /// resume, so a purge leaves the transcript. Its own side chats don't
    /// count: they are purged first.
    fork_waiting: bool,
}

pub(super) struct Sessions {
    pub(super) runs: Vec<SessionRun>,
    /// Task file → every run (trashed ones too) using it as input or output.
    task_users: HashMap<String, Vec<String>>,
    /// Every Codex thread a run holds: a delete leaves their rollouts.
    codex_threads: HashSet<String>,
    /// The side chats in History, by their session.
    sides: HashMap<String, Vec<SessionRun>>,
}

pub(super) async fn load(db: &Db) -> Result<Sessions, String> {
    let sql = format!(
        "SELECT r.id, r.project_id, r.engine, p.path, r.session_id, r.transcript_path, r.session_cwd, r.input_path, \
                {}, {}, \
                EXISTS(SELECT 1 FROM runs f WHERE f.forked_from_run_id = r.id AND f.session_id IS NULL AND f.side_of_run_id IS NOT r.id), r.conductor_run_id, \
                p.name, r.type, r.title, r.mirrored, r.side_of_run_id \
         FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.deleted_at IS NULL AND p.deleted_at IS NULL",
        active_at_sql("r"),
        // The bulk keep rule: a cleaned row and the Sessions tab keep the same sessions.
        keep_reason_with_sides_sql("r")
    );
    let rows = sqlx::query(&sql).fetch_all(db).await.map_err(|e| e.to_string())?;
    let mut runs = Vec::with_capacity(rows.len());
    let mut sides: HashMap<String, Vec<SessionRun>> = HashMap::new();
    for row in rows {
        use sqlx::Row as _;
        let get = |i: usize| row.try_get::<Option<String>, _>(i).map_err(|e| e.to_string());
        let run = SessionRun {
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
            conductor_run_id: get(11)?,
            project_name: row.try_get(12).map_err(|e| e.to_string())?,
            kind: row.try_get(13).map_err(|e| e.to_string())?,
            title: get(14)?,
            mirrored: row.try_get::<i64, _>(15).map_err(|e| e.to_string())? != 0,
        };
        match get(16)? {
            Some(session) => sides.entry(session).or_default().push(run),
            None => runs.push(run),
        }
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
    Ok(Sessions { runs, task_users, codex_threads, sides })
}

/// [`keep_reason_sql`], or `running` while a side chat of the run is:
/// `trash_run_tree` refuses the session then.
pub(super) fn keep_reason_with_sides_sql(alias: &str) -> String {
    format!(
        "COALESCE({}, CASE WHEN EXISTS (SELECT 1 FROM runs {alias}_side \
           WHERE {alias}_side.side_of_run_id = {alias}.id AND {alias}_side.status = 'running') THEN 'running' END)",
        keep_reason_sql(alias)
    )
}

/// Where the files of a session live.
pub(super) struct Stores<'a> {
    pub app_data: &'a Path,
    /// Claude `projects/` folders: `~/.claude`'s and every account's.
    pub claude: &'a [PathBuf],
    pub rollouts: Option<&'a Rollouts>,
}

/// Last activity of the run aliased `alias`, with the fallbacks the History list uses.
pub(super) fn active_at_sql(alias: &str) -> String {
    format!("COALESCE({alias}.last_activity_at, {alias}.finished_at, {alias}.started_at, {alias}.created_at)")
}

/// Kept: another run of its tree stays (or is outside the row), and
/// `trash_run_tree` takes a conductor with all its workers.
pub(super) const KEPT_TREE: &str = "tree";

/// What cleaning `engine`'s row in `scope` does. A tree (a conductor and its
/// workers in History) goes whole or stays whole: it goes only when every
/// member is in the row and none is kept, so nothing outside the filter moves.
#[derive(Default)]
pub(super) struct Pick<'a> {
    /// The conductor (or lone session) of each tree that goes, in id order.
    pub roots: Vec<&'a str>,
    /// Every run that goes.
    pub going: HashSet<&'a str>,
    /// Why each run of the row that stays is kept.
    pub kept: Vec<&'a str>,
}

/// Whether a run is in `engine`'s row for `scope`.
pub(super) fn in_row(engine: &str, scope: &Scope, run_engine: &str, project_id: &str, active_at: Option<&str>) -> bool {
    run_engine == engine && scope.wants_project(project_id) && scope.window.contains_stamp(active_at)
}

pub(super) fn pick<'a>(engine: &str, sessions: &'a Sessions, scope: &Scope) -> Pick<'a> {
    let live: HashSet<&str> = sessions.runs.iter().map(|r| r.id.as_str()).collect();
    let mut trees: BTreeMap<&str, Vec<&SessionRun>> = BTreeMap::new();
    for run in &sessions.runs {
        let root = run.conductor_run_id.as_deref().filter(|c| *c != run.id && live.contains(c)).unwrap_or(&run.id);
        trees.entry(root).or_default().push(run);
    }
    let mut pick = Pick::default();
    for (root, members) in trees {
        let inside: Vec<&SessionRun> =
            members.iter().copied().filter(|r| in_row(engine, scope, &r.engine, &r.project_id, r.active_at.as_deref())).collect();
        if inside.is_empty() {
            continue;
        }
        if inside.len() == members.len() && members.iter().all(|r| r.kept_reason.is_none()) {
            pick.roots.push(root);
            pick.going.extend(members.iter().map(|r| r.id.as_str()));
        } else {
            pick.kept.extend(inside.iter().map(|r| r.kept_reason.as_deref().unwrap_or(KEPT_TREE)));
        }
    }
    pick
}

/// The row of `engine`'s sessions in `scope`.
pub(super) fn row(id: &'static str, engine: &str, sessions: &Sessions, scope: &Scope, stores: &Stores) -> Row {
    let mut row = Row::new(id);
    let Pick { going, kept, .. } = pick(engine, sessions, scope);
    for reason in kept {
        row.keep(reason);
    }
    // The side chats of every session that goes go too, so another session's
    // side chat is no user of a shared task file that stays.
    let sides = going.iter().filter_map(|id| sessions.sides.get(*id)).flatten().map(|s| s.id.as_str());
    let gone: HashSet<&str> = going.iter().copied().chain(sides).collect();
    let mut paths: BTreeSet<PathBuf> = BTreeSet::new();
    for run in sessions.runs.iter().filter(|r| going.contains(r.id.as_str())) {
        paths.extend(tree_purge_paths(run, sessions, stores, |u| gone.contains(u)));
    }
    for path in &paths {
        row.add(size_of(path));
    }
    row
}

/// What a purge of `run` removes, when the runs `goes` says yes to go with it:
/// its log and `<id>/` folder, pastes, transcripts, and the task file no run
/// staying still uses.
pub(super) fn purge_paths(run: &SessionRun, sessions: &Sessions, stores: &Stores, goes: impl Fn(&str) -> bool) -> BTreeSet<PathBuf> {
    let mut paths: BTreeSet<PathBuf> = run_files(&run.project_path, &run.id, None).into_iter().collect();
    paths.insert(stores.app_data.join("pastes").join(&run.id));
    if !run.fork_waiting {
        paths.extend(transcripts(run, sessions, stores));
    }
    // A task file goes when no run outside this set still uses it.
    if let Some(input) = &run.input_path {
        if sessions.task_users.get(input).is_some_and(|users| users.iter().all(|u| goes(u))) {
            paths.insert(PathBuf::from(input));
        }
    }
    paths
}

/// [`purge_paths`] of `run` and of its side chats, which go with it.
pub(super) fn tree_purge_paths(run: &SessionRun, sessions: &Sessions, stores: &Stores, goes: impl Fn(&str) -> bool) -> BTreeSet<PathBuf> {
    let sides = sessions.sides.get(&run.id).map(Vec::as_slice).unwrap_or(&[]);
    // A side chat shares its session's task file: one that goes with it is no user that stays.
    let goes = |u: &str| goes(u) || sides.iter().any(|s| s.id == u);
    let mut paths = purge_paths(run, sessions, stores, &goes);
    for side in sides {
        paths.extend(purge_paths(side, sessions, stores, &goes));
    }
    paths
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
