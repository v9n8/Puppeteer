//! One card per Claude continuation chain (RT-58).
//!
//! The Claude CLI can carry session A on in a new file B: it ends A with a
//! `continued-in` record (`crate::runs::transcript_continuation`) and writes only B
//! from then on, starting with copies of A's last records. Every automatic Claude
//! sync (watcher, project-open reconcile, opening a log) asks [`follow`] first, so
//! the run of A follows B whichever the app sees first:
//!
//! - A's record first: the run appends A to its chain (`transcript_chain`) and moves
//!   to B once B's file is on disk; when B already has a card of its own, that card
//!   is merged into A's (`session_merge`). Repeated to the end of a longer chain.
//! - B first: a `requestSessionId` of another session inside B is only a hint; the
//!   run of that session follows B when its file holds the record naming B. No
//!   record, no merge: B is imported as before. Confirmed from a session the user
//!   purged (tombstoned): B is tombstoned too, never a card.
//! - A session that is an earlier file of a run's chain never becomes a card again.
//!
//! The end state is the same in every order, and a second pass changes nothing.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde_json::Value;
use sqlx::SqlitePool;

use super::session_merge::{self, MergeReport};
use super::sessions::{parse_transcript, pick_claude_transcript, upsert_session_run_core, SyncOutcome};
use super::transcript_chain;
use crate::commands::runs::{is_plain_session_id, run_in_trash};
use crate::runs::transcript_continuation::continued_in_file;

/// More moves than any real chain has: a guard against a loop the checks missed.
const MAX_STEPS: usize = 16;

/// A walk that moves a run holds it for writing: one walk at a time (the watcher and a
/// reconcile can see the same move together), and none while another sync runs. Every
/// other Claude sync holds it for reading until it ends ([`Followed`]): the watcher syncs
/// each changed file in its own task, and a merge must not delete card B while B's own
/// sync is still writing its log and usage rows (they would outlive the card).
static WALKS: LazyLock<tokio::sync::RwLock<()>> = LazyLock::new(|| tokio::sync::RwLock::new(()));

/// The read side of [`WALKS`], for a sync that calls `upsert_session_run_core` itself
/// (a Re-sync, `run_resync`) instead of going through [`follow`].
pub(crate) async fn sync_guard() -> tokio::sync::RwLockReadGuard<'static, ()> {
    WALKS.read().await
}

/// A merge in progress, for a test of a sync that must wait for it.
#[cfg(test)]
pub(crate) async fn hold_walks() -> tokio::sync::RwLockWriteGuard<'static, ()> {
    WALKS.write().await
}

/// The write side of [`WALKS`], for a purge (`runs::trash_ops`): no Claude sync runs
/// between a run's delete and the tombstones of its sessions (RT-59).
pub(crate) async fn purge_guard() -> tokio::sync::RwLockWriteGuard<'static, ()> {
    WALKS.write().await
}

/// Answers read from a file, by (file, kind) with the file's length: transcripts only
/// grow, so a file of the same length is not read again (a reconcile asks for every run).
static SEEN: LazyLock<Mutex<HashMap<(PathBuf, Read), (u64, Option<String>)>>> = LazyLock::new(Default::default);

/// Pairs kept apart (trashed, other project) already logged, so each is logged once.
static SKIPS_LOGGED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Entries a memo keeps before it starts over (one per transcript; bounded for a long run).
const MEMO_CAP: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Read {
    /// [`continued_in_file`]: the session the file was continued in.
    Next,
    /// [`predecessor_hint`]: the session the file says it was continued from.
    Hint,
}

/// What [`follow`] decided.
pub(crate) struct Followed {
    /// The sync was handled here: the caller returns this.
    pub done: Option<SyncOutcome>,
    /// Otherwise held while the caller syncs as usual (see [`WALKS`]).
    _walks: Option<tokio::sync::RwLockReadGuard<'static, ()>>,
}

/// Where the sync runs: the project and the stores its sessions are looked up in.
struct Scope<'a> {
    db: &'a SqlitePool,
    project_id: &'a str,
    project_name: &'a str,
    project_path: &'a str,
    cwd: &'a str,
    dirs: &'a [PathBuf],
}

/// Handle the sync of Claude session `session_id` when it is part of a continuation:
/// `done` set when it did (the caller returns it), else the caller syncs as usual while
/// it keeps the returned value.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn follow(
    db: &SqlitePool,
    project_id: &str,
    project_name: &str,
    project_path: &str,
    cwd: &str,
    session_id: &str,
    dirs: &[PathBuf],
    changed: Option<&Path>,
) -> Result<Followed, String> {
    let s = Scope { db, project_id, project_name, project_path, cwd, dirs };
    Ok(match follow_in(&s, session_id, changed).await? {
        // The run's log was rebuilt from the file it moved to: its context window goes back in.
        Some(done) => Followed { done: Some(super::claude_window_reading::after_sync(db, Ok(done)).await?), _walks: None },
        // Taken after any walk of this sync ended: a walk holds the write side.
        None => Followed { done: None, _walks: Some(sync_guard().await) },
    })
}

async fn follow_in(s: &Scope<'_>, session_id: &str, changed: Option<&Path>) -> Result<Option<SyncOutcome>, String> {
    let (db, project_id) = (s.db, s.project_id);
    // An earlier file of a chain: the run reads it with the rest, never on its own,
    // even when the CLI appends bookkeeping lines to it after the move.
    let earlier: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM run_transcript_chain c JOIN runs r ON r.id = c.run_id \
         WHERE c.session_id = ? AND r.project_id = ? AND r.engine = 'claude')",
    )
    .bind(session_id)
    .bind(project_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    if earlier {
        return Ok(Some(SyncOutcome::Skipped));
    }
    let held: Option<String> =
        sqlx::query_scalar("SELECT id FROM runs WHERE project_id = ? AND session_id = ? AND engine = 'claude'")
            .bind(project_id)
            .bind(session_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
    if let Some(run_id) = held {
        return Ok(match walk(s, &run_id).await? {
            Walk::Moved(outcome) => Some(outcome),
            Walk::Busy | Walk::Stayed => None,
        });
    }
    let tombstoned: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deleted_sessions WHERE project_id = ? AND session_id = ?)")
            .bind(project_id)
            .bind(session_id)
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;
    if tombstoned {
        return Ok(None);
    }
    let run_id = match predecessor(s, session_id, changed).await? {
        None => return Ok(None),
        // Continued from a session the user deleted: it goes with it (RT-59).
        Some(Predecessor::Deleted(previous)) => {
            super::chain_purge::tombstone(db, project_id, session_id).await?;
            tracing::info!(event = "session_continuation_tombstoned", session_id, predecessor = %previous);
            return Ok(Some(SyncOutcome::Skipped));
        }
        Some(Predecessor::Run(run_id)) => run_id,
    };
    Ok(match walk(s, &run_id).await? {
        Walk::Moved(outcome) => Some(outcome),
        // The run of its predecessor takes it once that run is free: no card meanwhile.
        Walk::Busy => Some(SyncOutcome::Skipped),
        Walk::Stayed => None,
    })
}

/// The session that new session `session_id` was continued from.
enum Predecessor {
    /// A run of this project holds it.
    Run(String),
    /// No run holds it and it was deleted in this project.
    Deleted(String),
}

/// The session that new session `session_id` was continued from, when a run of this
/// project holds it or it was deleted: hinted by a `requestSessionId` in its file,
/// confirmed by that session's `continued-in` record naming `session_id`.
async fn predecessor(s: &Scope<'_>, session_id: &str, changed: Option<&Path>) -> Result<Option<Predecessor>, String> {
    let (dirs, sid, changed) = (s.dirs.to_vec(), session_id.to_string(), changed.map(Path::to_path_buf));
    let hint = tokio::task::spawn_blocking(move || {
        let file = pick_claude_transcript(&dirs, &sid, None, changed.as_deref())?;
        memo(&file, Read::Hint, |f| Ok(predecessor_hint(f, &sid)))
    })
    .await
    .ok()
    .flatten();
    let Some(previous) = hint else { return Ok(None) };
    let run: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT id, transcript_path FROM runs WHERE project_id = ? AND session_id = ? AND engine = 'claude'",
    )
    .bind(s.project_id)
    .bind(&previous)
    .fetch_optional(s.db)
    .await
    .map_err(|e| e.to_string())?;
    let (found, tracked) = match run {
        Some((run_id, tracked)) => (Predecessor::Run(run_id), tracked),
        // Its file may still be on disk (a purge leftover): the record there names `session_id`.
        None if super::chain_purge::is_tombstoned(s.db, s.project_id, &previous).await? => {
            (Predecessor::Deleted(previous.clone()), None)
        }
        None => return Ok(None),
    };
    let dirs = s.dirs.to_vec();
    let next = tokio::task::spawn_blocking(move || {
        let file = pick_claude_transcript(&dirs, &previous, tracked.as_deref().map(Path::new), None)?;
        next_session(&file)
    })
    .await
    .ok()
    .flatten();
    Ok((next.as_deref() == Some(session_id)).then_some(found))
}

/// The first `requestSessionId` naming another session in `file`, read from the start:
/// the copies of the old session's records come first. None at the first record of the
/// file's own session.
fn predecessor_hint(file: &Path, own: &str) -> Option<String> {
    let reader = BufReader::new(std::fs::File::open(file).ok()?);
    for line in reader.split(b'\n') {
        let line = line.ok()?;
        let Ok(text) = std::str::from_utf8(&line) else { continue };
        // Most lines have no such field: skip them without parsing.
        if !text.contains("\"requestSessionId\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(text) else { continue };
        match record.get("requestSessionId").and_then(Value::as_str) {
            Some(id) if id == own => return None,
            Some(id) if is_plain_session_id(id) => return Some(id.to_string()),
            _ => {}
        }
    }
    None
}

/// The session `file` was continued in, when it is a plain id (it becomes a file name).
fn next_session(file: &Path) -> Option<String> {
    memo(file, Read::Next, |f| Ok(continued_in_file(f)?.filter(|id| is_plain_session_id(id))))
}

/// `read(file)`, remembered while the file keeps its length ([`SEEN`]).
fn memo(file: &Path, kind: Read, read: impl FnOnce(&Path) -> std::io::Result<Option<String>>) -> Option<String> {
    let len = std::fs::metadata(file).ok()?.len();
    let key = (file.to_path_buf(), kind);
    let seen = || SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, answer)) = seen().get(&key) {
        if *at == len {
            return answer.clone();
        }
    }
    let answer = match read(file) {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(event = "session_continuation_unreadable", path = %file.display(), %error);
            return None;
        }
    };
    let mut seen = seen();
    if seen.len() >= MEMO_CAP {
        seen.clear();
    }
    seen.insert(key, (len, answer.clone()));
    answer
}

/// Whether this pair kept apart is logged for the first time.
fn first_skip(key: String) -> bool {
    let mut logged = SKIPS_LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    if logged.len() >= MEMO_CAP {
        logged.clear();
    }
    logged.insert(key)
}

enum Walk {
    /// The run moved to a later file; it was synced there.
    Moved(SyncOutcome),
    /// The run is running or held: left for a later pass.
    Busy,
    /// Nothing to follow (yet).
    Stayed,
}

/// A card merged into the walking run, for the work after the sync.
struct Merged {
    kept_session: String,
    dropped_run: String,
    dropped_session: String,
    report: MergeReport,
}

/// Move run `run_id` along its chain to the last file on disk, then sync it there.
async fn walk(s: &Scope<'_>, run_id: &str) -> Result<Walk, String> {
    // Most syncs have nothing to follow: answer them without waiting for a running walk.
    match step(s, run_id, false).await? {
        Step::Busy => return Ok(Walk::Busy),
        Step::Done => return Ok(Walk::Stayed),
        Step::Ready | Step::Moved(_) => {}
    }
    let _one = WALKS.write().await;
    let (mut moved, mut merged) = (false, Vec::new());
    for _ in 0..MAX_STEPS {
        match step(s, run_id, true).await {
            Ok(Step::Moved(merge)) => {
                moved = true;
                merged.extend(merge);
            }
            Ok(Step::Busy) if !moved => return Ok(Walk::Busy),
            Ok(_) => break,
            Err(error) => {
                tracing::warn!(event = "session_continuation_failed", run_id, %error);
                break;
            }
        }
    }
    if !moved {
        return Ok(Walk::Stayed);
    }
    finish(s, run_id, merged).await;
    Ok(Walk::Moved(SyncOutcome::Updated(run_id.to_string())))
}

enum Step {
    /// The run can move (asked with `apply = false`).
    Ready,
    /// It moved one file on, merging the card that held that file, if any.
    Moved(Option<Merged>),
    Busy,
    /// Nothing to do now.
    Done,
}

/// A run that already holds `next`, or whose chain starts with it.
struct Holder {
    id: String,
    session_id: Option<String>,
    transcript_path: Option<String>,
}

/// One move of run `run_id` from its file to the one it was continued in; with `apply`
/// false only says whether it can.
async fn step(s: &Scope<'_>, run_id: &str, apply: bool) -> Result<Step, String> {
    let row: Option<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT status, session_id, transcript_path FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(s.db)
            .await
            .map_err(|e| e.to_string())?;
    let Some((status, Some(head), tracked)) = row else { return Ok(Step::Done) };
    // A live run (or its parked process) writes its own updates.
    if status == "running" || super::transcript_baseline::is_held(run_id) {
        return Ok(Step::Busy);
    }
    let (dirs, sid) = (s.dirs.to_vec(), head.clone());
    let probe = tokio::task::spawn_blocking(move || {
        let head_file = pick_claude_transcript(&dirs, &sid, tracked.as_deref().map(Path::new), None)?;
        let next = next_session(&head_file)?;
        let next_file = pick_claude_transcript(&dirs, &next, None, None);
        Some((head_file, next, next_file))
    })
    .await
    .ok()
    .flatten();
    let Some((head_file, next, next_file)) = probe else { return Ok(Step::Done) };
    if next == head {
        return Ok(Step::Done);
    }
    if transcript_chain::links(s.db, run_id).await?.iter().any(|l| l.session_id == next) {
        tracing::warn!(event = "session_continuation_cycle", run_id, session_id = %next);
        return Ok(Step::Done);
    }
    // B is not on disk yet (the CLI may still be creating it): a later pass moves the run.
    let Some(next_file) = next_file else { return Ok(Step::Done) };
    let Some(holder) = holder_of(s, run_id, &next).await? else { return Ok(Step::Done) };
    let (new_head, new_file) = match &holder {
        // That run's chain starts with `next`: the run takes over its newest file too.
        Some(Holder { session_id: Some(sid), transcript_path, .. }) if *sid != next => {
            let (dirs, sid, tracked) = (s.dirs.to_vec(), sid.clone(), transcript_path.clone());
            let file = tokio::task::spawn_blocking(move || {
                pick_claude_transcript(&dirs, &sid, tracked.as_deref().map(Path::new), None).map(|f| (sid, f))
            })
            .await
            .ok()
            .flatten();
            let Some(found) = file else { return Ok(Step::Done) };
            found
        }
        _ => (next.clone(), next_file),
    };
    if !apply {
        return Ok(Step::Ready);
    }
    if let Some(h) = &holder {
        // Before B's row goes, so a storage cleanup never finds its folders unowned; and
        // before the gate and the transaction, so the folder scan holds up no sync or
        // writer. A marker left when the merge does not happen is harmless: B's own name
        // still has its run.
        let (path, dropped, keep) = (s.project_path.to_owned(), h.id.clone(), run_id.to_owned());
        let mark = move || session_merge::hand_over_folders(&path, &dropped, &keep);
        if let Err(error) = tokio::task::spawn_blocking(mark).await {
            tracing::warn!(event = "session_merge_hand_over_failed", dropped_run = %h.id, %error);
        }
    }

    // Checked again under the sync's gate: a process may have parked or started since.
    let gate = super::transcript_baseline::gate().await;
    let held = |id: &str| super::transcript_baseline::is_held(id);
    if held(run_id) || holder.as_ref().is_some_and(|h| held(&h.id)) {
        return Ok(Step::Done);
    }
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN would fail at once (stale
    // snapshot, no busy wait) when another writer commits in between.
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let mut merge = None;
    let mut taken_links: Vec<(String, Option<String>)> = Vec::new();
    if let Some(h) = &holder {
        taken_links = sqlx::query_as("SELECT session_id, transcript_path FROM run_transcript_chain WHERE run_id = ? ORDER BY seq")
            .bind(&h.id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        // Before the run takes `next`: the unique (project, engine, session) index.
        let Some(report) = session_merge::merge_into(&mut *tx, run_id, &h.id).await? else {
            let _ = tx.rollback().await;
            tracing::info!(event = "session_continuation_skipped", run_id, holder = %h.id, reason = "holder_changed");
            return Ok(Step::Done);
        };
        merge = Some(report);
    }
    transcript_chain::append(&mut *tx, run_id, &head, head_file.to_str()).await?;
    for (sid, path) in &taken_links {
        transcript_chain::append(&mut *tx, run_id, sid, path.as_deref()).await?;
    }
    // A size of 0 makes the sync rebuild the log even when this pass stops before it. The
    // run's state is checked again in the transaction; a trashed run takes no card in.
    let moved = sqlx::query(
        "UPDATE runs SET session_id = ?, transcript_path = ?, transcript_synced_size = 0 \
         WHERE id = ? AND session_id = ? AND status <> 'running' AND (? = 0 OR deleted_at IS NULL)",
    )
    .bind(&new_head)
    .bind(new_file.to_string_lossy().as_ref())
    .bind(run_id)
    .bind(&head)
    .bind(holder.is_some())
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    if moved == 0 {
        // Another pass moved it first, or it started running.
        let _ = tx.rollback().await;
        return Ok(Step::Done);
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    drop(gate);
    tracing::info!(event = "session_continued", run_id, from_session = %head, to_session = %new_head);
    Ok(Step::Moved(holder.zip(merge).map(|(h, report)| Merged {
        kept_session: head,
        dropped_run: h.id,
        dropped_session: h.session_id.unwrap_or(next),
        report,
    })))
}

/// The run holding `next` other than `run_id`, `Some(None)` when there is none; `None`
/// when the move must wait or not happen (logged).
async fn holder_of(s: &Scope<'_>, run_id: &str, next: &str) -> Result<Option<Option<Holder>>, String> {
    let rows: Vec<(String, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id, project_id, status, session_id, transcript_path FROM runs \
         WHERE engine = 'claude' AND id <> ?1 AND (session_id = ?2 OR id IN ( \
           SELECT c.run_id FROM run_transcript_chain c WHERE c.session_id = ?2 \
             AND c.seq = (SELECT MIN(seq) FROM run_transcript_chain WHERE run_id = c.run_id)))",
    )
    .bind(run_id)
    .bind(next)
    .fetch_all(s.db)
    .await
    .map_err(|e| e.to_string())?;
    // `next` in the middle of another run's chain: two chains claim it, guessing would lose one.
    let claimed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM run_transcript_chain c WHERE c.session_id = ?2 AND c.run_id <> ?1 \
           AND c.seq > (SELECT MIN(seq) FROM run_transcript_chain WHERE run_id = c.run_id))",
    )
    .bind(run_id)
    .bind(next)
    .fetch_one(s.db)
    .await
    .map_err(|e| e.to_string())?;
    if claimed || rows.len() > 1 {
        tracing::warn!(event = "session_continuation_conflict", run_id, session_id = next, holders = rows.len());
        return Ok(None);
    }
    let Some((id, project_id, status, session_id, transcript_path)) = rows.into_iter().next() else {
        return Ok(Some(None));
    };
    let skip = |reason: &str| {
        // Every sync of the run asks again: say it once.
        if first_skip(format!("{run_id} {id} {reason}")) {
            tracing::info!(event = "session_continuation_skipped", run_id, holder = %id, session_id = next, reason);
        }
    };
    if project_id != s.project_id {
        skip("other_project");
        return Ok(None);
    }
    if status == "running" || super::transcript_baseline::is_held(&id) {
        return Ok(None);
    }
    // Never hide a live card under one the user trashed, nor bring a trashed one back.
    if run_in_trash(s.db, run_id).await? || run_in_trash(s.db, &id).await? {
        skip("trashed");
        return Ok(None);
    }
    Ok(Some(Some(Holder { id, session_id, transcript_path })))
}

/// After the moves: fold each merged card's log into the run's, sync the run from its new
/// head (the whole chain, usage re-tallied once, both logs' app-only lines carried), then
/// put the moved bookmarks on their records and remove the merged cards' logs.
async fn finish(s: &Scope<'_>, run_id: &str, merged: Vec<Merged>) {
    let root = crate::data_root::get();
    let log_path = root.run_log(s.project_path, run_id);
    let mut olds = Vec::with_capacity(merged.len());
    for m in &merged {
        olds.push(fold(&log_path, &root.run_log(s.project_path, &m.dropped_run), run_id).await);
    }
    let row: Result<Option<(Option<String>, Option<String>)>, _> =
        sqlx::query_as("SELECT session_id, transcript_path FROM runs WHERE id = ?").bind(run_id).fetch_optional(s.db).await;
    let synced = match row {
        Ok(Some((Some(head), Some(file)))) => {
            let (db, file) = (s.db, Path::new(&file));
            upsert_session_run_core(
                db, s.project_id, s.project_name, s.project_path, s.cwd, &head, "claude", file, parse_transcript, false,
                false,
            )
            .await
        }
        Ok(_) => Err("the run has no session file".to_string()),
        Err(e) => Err(e.to_string()),
    };
    if !matches!(synced, Ok(SyncOutcome::Updated(_))) {
        // Its synced size is 0, so the next sync rebuilds it, carrying from the folded log.
        tracing::warn!(event = "session_continuation_sync_pending", run_id, outcome = ?synced.as_ref().err());
    }
    let log = tokio::fs::read_to_string(&log_path).await.ok();
    for (m, old) in merged.iter().zip(olds) {
        // Without both logs a bookmark gets its offset from B's log back (the viewer then
        // matches it by its label).
        let (old_log, new_log) = match (&old, &log) {
            (Some(Some(old)), Some(log)) => (Some(old.as_str()), log.as_str()),
            _ => (None, ""),
        };
        let (reanchored, duplicates) = session_merge::reanchor(s.db, &m.report, old_log, new_log).await;
        // B's log goes once the run's holds it (its folders were handed over in `step`).
        let carried = old.is_some();
        if !carried {
            tracing::warn!(event = "session_merge_log_kept", kept_run = run_id, dropped_run = %m.dropped_run);
        }
        let (path, dropped) = (s.project_path.to_owned(), m.dropped_run.clone());
        let forget = move || session_merge::forget_files(&path, &dropped, carried);
        if let Err(error) = tokio::task::spawn_blocking(forget).await {
            tracing::warn!(event = "session_merge_forget_failed", dropped_run = %m.dropped_run, %error);
        }
        tracing::info!(
            event = "session_cards_merged",
            kept_run = run_id,
            dropped_run = %m.dropped_run,
            kept_session = %m.kept_session,
            dropped_session = %m.dropped_session,
            bookmarks_moved = m.report.bookmarks.len(),
            bookmarks_duplicate = duplicates,
            quotes_moved = m.report.quotes_moved,
            links_repointed = m.report.links_repointed,
            reanchored,
        );
    }
}

/// Fold card B's log (`old`) into the kept run's (`log`, [`session_merge::folded`]), with
/// B's images: a log line names its image by a path in its own run's folder
/// (`image_assets`). `Some(B's log, None when it has none)` once done; None when a log
/// could not be read or written: B's log then stays where it is, the kept run's untouched.
async fn fold(log: &Path, old: &Path, run_id: &str) -> Option<Option<String>> {
    let read = |path: &Path| {
        let path = path.to_path_buf();
        async move {
            match tokio::fs::read_to_string(&path).await {
                Ok(text) => Ok(Some(text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        }
    };
    let done = async {
        let Some(text) = read(old).await? else { return Ok(None) };
        let kept = read(log).await?.unwrap_or_default();
        // Logs run to megabytes: scanned off the async runtime (RT-29).
        let (from, to) = (old.to_path_buf(), log.to_path_buf());
        let (text, merged) = tokio::task::spawn_blocking(move || {
            crate::runs::image_assets::share_with_fork(&from, &to);
            let merged = session_merge::folded(&kept, &text);
            (text, merged)
        })
        .await
        .map_err(std::io::Error::other)?;
        super::log_carry::write_atomic(log, &merged).await?;
        Ok::<_, std::io::Error>(Some(text))
    };
    match done.await {
        Ok(old) => Some(old),
        Err(error) => {
            tracing::warn!(event = "session_merge_fold_failed", run_id, %error);
            None
        }
    }
}

#[cfg(test)]
#[path = "session_continuation_tests.rs"]
mod tests;
