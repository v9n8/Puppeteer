//! Fork of a session synced from the CLI (`runs.mirrored = 1`, RT-55). Nothing
//! clears the mark (0060): a card the app continued holds the app's own turns
//! after the synced ones. Before the copy ([`ForkMode::Mirrored`]):
//!
//! - the card gets the watcher's normal sync, so the fork starts from the latest
//!   transcript;
//! - a Claude session the CLI continued in another one (`continued-in`) is
//!   refused, naming the run that holds the newer session when there is one;
//! - the copy ends at the last finished turn, as the CLI may be in the middle of
//!   one (the card's status tells only the app's turns);
//! - the user's chosen turn is found again by its place among the prompts, since
//!   the sync rebuilds the whole log;
//! - the Claude conversation goes along from the transcript entry before the
//!   first prompt the fork leaves out, and a Codex thread with the turns its
//!   rollout counts up to the copy's last prompt and end mark, as a synced log
//!   holds no engine record to find either in; the app's turns carry it in the
//!   log's own records (`fork_core`).
//!
//! A side chat of a synced card ([`side_fork_in`]) takes the same sync,
//! `continued-in` refusal and conversation start.
//!
//! Nothing here writes the CLI's transcript; the sync is the only writer of the
//! source log.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use super::fork::{ForkOutcome, ForkStart};
use super::fork_core::{fork_at, log_path, ForkMode};
use super::rewind::{is_prompt, open_log};
use super::RunRegistry;
use crate::commands::sessions::SyncOutcome;
use crate::db::Db;

pub const CONTINUED_ELSEWHERE: &str = "continued_elsewhere";

/// Why `fork_run` did not fork, as the frontend receives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ForkRefusal {
    /// Every refusal fork_run had before, unchanged.
    Code(String),
    /// The CLI went on in another session (Claude `continued-in`).
    ContinuedElsewhere(ContinuedElsewhere),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContinuedElsewhere {
    /// Always [`CONTINUED_ELSEWHERE`].
    pub code: &'static str,
    /// The session the CLI went on in (`continuedInSessionId`).
    pub session_id: String,
    /// The run of the same project that holds that session, if any.
    pub run_id: Option<String>,
}

impl From<String> for ForkRefusal {
    fn from(code: String) -> Self {
        Self::Code(code)
    }
}

impl ForkRefusal {
    /// The refusal as a bare code, for callers that answer with one (side chats).
    pub(crate) fn code(&self) -> &str {
        match self {
            Self::Code(c) => c.as_str(),
            Self::ContinuedElsewhere(c) => c.code,
        }
    }
}

fn fork_point_unknown() -> ForkRefusal {
    ForkRefusal::Code("fork_point_unknown".to_string())
}

#[derive(sqlx::FromRow)]
struct Card {
    mirrored: i64,
    engine: String,
    session_id: Option<String>,
    transcript_path: Option<String>,
    deleted_at: Option<String>,
    project_id: String,
    project_name: String,
    project_path: String,
}

impl Card {
    /// A card synced from the CLI that the synced path handles (not in the Trash, Claude or Codex).
    fn synced(&self) -> bool {
        self.mirrored != 0 && self.deleted_at.is_none() && matches!(self.engine.as_str(), "claude" | "codex")
    }
}

/// The card `run_id` with its project; None when there is no such run.
async fn card(db: &Db, run_id: &str) -> Result<Option<Card>, String> {
    sqlx::query_as(
        "SELECT r.mirrored, r.engine, r.session_id, r.transcript_path, r.deleted_at, r.project_id,
                p.name AS project_name, p.path AS project_path
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())
}

/// fork_run's core: a synced source takes the synced path, any other `fork::fork` as today.
pub(crate) async fn fork_any(db: &Db, registry: &RunRegistry, run_id: &str, at_offset: Option<u64>) -> Result<ForkOutcome, ForkRefusal> {
    fork_any_in(db, registry, run_id, at_offset, None).await
}

/// [`fork_any`], syncing a Claude card from the transcript stores `claude_dirs`
/// (None: the app's, `sessions::claude_sessions_dirs`).
pub(crate) async fn fork_any_in(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    at_offset: Option<u64>,
    claude_dirs: Option<Vec<PathBuf>>,
) -> Result<ForkOutcome, ForkRefusal> {
    match card(db, run_id).await? {
        Some(card) if card.synced() => fork_synced(db, registry, run_id, at_offset, card, claude_dirs).await,
        // Any other card, and the refusals of a synced one (Trash, engine), as before.
        _ => Ok(super::fork::fork(db, registry, run_id, at_offset).await?),
    }
}

async fn fork_synced(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    at_offset: Option<u64>,
    card: Card,
    claude_dirs: Option<Vec<PathBuf>>,
) -> Result<ForkOutcome, ForkRefusal> {
    let log = log_path(&card.project_path, run_id);
    // Read before the sync rebuilds the log; a stale pick or a missing log is refused only after
    // the `continued-in` check, which names where the conversation went.
    let chosen = match at_offset {
        Some(offset) => Some(read_log(&log, move |f| prompt_ordinal(f, offset)).await),
        None => None,
    };
    if let Err(e) = sync(db, &card, claude_dirs).await {
        // The fork copies the log the card shows.
        tracing::warn!(event = "fork_mirrored_sync_failed", run_id = %run_id, error = %e);
    }
    if card.engine == "claude" {
        if let Some(refusal) = continued_elsewhere(db, run_id, &card.project_id).await? {
            tracing::info!(event = "fork_refused_continued_elsewhere", run_id = %run_id);
            return Err(refusal);
        }
    }
    let at_offset = match chosen {
        Some(chosen) => {
            let chosen = chosen?.ok_or_else(fork_point_unknown)?;
            Some(read_log(&log, move |f| prompt_offset(f, &chosen)).await?.ok_or_else(fork_point_unknown)?)
        }
        None => None,
    };
    Ok(fork_at(db, registry, run_id, at_offset, ForkMode::Mirrored).await?)
}

/// The copy behind a side chat of `run_id` ([`ForkMode::Side`]). A card synced
/// from the CLI is synced first, as for Fork, and a Claude one the CLI continued
/// in another session is refused ([`CONTINUED_ELSEWHERE`]); `fork_core` then
/// carries its conversation from the transcript or the rollout. `claude_dirs` as
/// in [`fork_any_in`].
/// Errors are bare codes, as every side chat refusal.
pub(crate) async fn side_fork_in(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    claude_dirs: Option<Vec<PathBuf>>,
) -> Result<ForkOutcome, String> {
    if let Some(card) = card(db, run_id).await?.filter(Card::synced) {
        if let Err(e) = sync(db, &card, claude_dirs).await {
            // The side chat copies the log the card shows.
            tracing::warn!(event = "side_chat_mirrored_sync_failed", run_id = %run_id, error = %e);
        }
        if card.engine == "claude" {
            let refused = continued_elsewhere(db, run_id, &card.project_id).await.map_err(|r| r.code().to_string())?;
            if let Some(refusal) = refused {
                tracing::info!(event = "side_chat_refused_continued_elsewhere", run_id = %run_id);
                return Err(refusal.code().to_string());
            }
        }
    }
    fork_at(db, registry, run_id, None, ForkMode::Side).await
}

/// The card's normal mirror sync, the one the transcript watcher runs.
async fn sync(db: &Db, card: &Card, claude_dirs: Option<Vec<PathBuf>>) -> Result<SyncOutcome, String> {
    use crate::commands::{codex_sessions, session_scope, sessions};
    let Some(session) = card.session_id.as_deref() else {
        return Ok(SyncOutcome::Skipped);
    };
    let (project, name, path) = (card.project_id.as_str(), card.project_name.as_str(), card.project_path.as_str());
    if card.engine == "codex" {
        let Some(file) = card.transcript_path.as_deref().map(Path::new).filter(|f| f.is_file()) else {
            return Ok(SyncOutcome::Skipped);
        };
        return codex_sessions::upsert_codex_session_file(db, project, name, path, None, session, file, false).await;
    }
    let cwd = session_scope::stored_cwd(db, project, session).await?.unwrap_or_else(|| path.to_string());
    let dirs = match claude_dirs {
        Some(dirs) => dirs,
        None => sessions::claude_sessions_dirs(db, &cwd).await,
    };
    sessions::upsert_claude_session_in(db, project, name, path, &cwd, session, &dirs, None, false).await
}

/// The refusal for a card whose transcript the CLI continued in another session.
async fn continued_elsewhere(db: &Db, run_id: &str, project_id: &str) -> Result<Option<ForkRefusal>, ForkRefusal> {
    // Read after the sync, which may have moved the card to a later copy of the session.
    let path: Option<String> = sqlx::query_scalar("SELECT transcript_path FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let Some(path) = path else {
        return Ok(None);
    };
    let next = tokio::task::spawn_blocking(move || super::transcript_continuation::continued_in_file(Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?;
    let session_id = match next {
        Ok(Some(next)) => next,
        Ok(None) => return Ok(None),
        Err(e) => {
            // Unreadable: nothing shows the CLI went on elsewhere, and the fork cannot carry the conversation.
            tracing::warn!(event = "fork_mirrored_transcript_unreadable", run_id = %run_id, error = %e);
            return Ok(None);
        }
    };
    let holder: Option<String> = sqlx::query_scalar(
        "SELECT id FROM runs WHERE project_id = ? AND session_id = ? AND deleted_at IS NULL ORDER BY created_at LIMIT 1",
    )
    .bind(project_id)
    .bind(&session_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(Some(ForkRefusal::ContinuedElsewhere(ContinuedElsewhere { code: CONTINUED_ELSEWHERE, session_id, run_id: holder })))
}

/// `read` over the log at `path`, off the async runtime ('no_log' when it is missing).
async fn read_log<T: Send + 'static>(
    path: &Path,
    read: impl FnOnce(BufReader<File>) -> io::Result<T> + Send + 'static,
) -> Result<T, ForkRefusal> {
    let path = path.to_path_buf();
    let read = tokio::task::spawn_blocking(move || match open_log(&path, OpenOptions::new().read(true)) {
        Ok(f) => read(BufReader::new(f)).map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err("no_log".to_string()),
        Err(e) => Err(e.to_string()),
    });
    Ok(read.await.map_err(|e| e.to_string())??)
}

/// A prompt picked in a synced log, to find again once the sync rebuilt the
/// log: the transcript only grows and the rebuild is the same each time, so
/// the prompt keeps its place among the prompts. Its time and text check it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChosenPrompt {
    ordinal: usize,
    at: Option<i64>,
    text: String,
}

/// `visit(offset, record)` over the prompt records of `log` until it returns Some.
fn find_prompt<T>(log: impl BufRead, mut visit: impl FnMut(u64, &Value) -> Option<T>) -> io::Result<Option<T>> {
    each_record(log, |at, v| if is_prompt(v) { visit(at, v) } else { None })
}

/// `visit(offset, record)` over the JSON records of `log` until it returns Some.
fn each_record<T>(mut log: impl BufRead, mut visit: impl FnMut(u64, &Value) -> Option<T>) -> io::Result<Option<T>> {
    let (mut line, mut end) = (Vec::new(), 0u64);
    loop {
        line.clear();
        let n = log.read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let at = end;
        end += n as u64;
        if line.first() != Some(&b'{') {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if let Some(found) = visit(at, &v) {
            return Ok(Some(found));
        }
    }
}

fn prompt_time(v: &Value) -> Option<i64> {
    v.get("at").and_then(Value::as_i64)
}

/// A prompt's text, without its images (the rebuild may store those apart).
pub(super) fn prompt_text(v: &Value) -> String {
    match v.pointer("/message/content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// The prompt that starts at byte `offset` of `log`; None when no prompt starts there.
pub(crate) fn prompt_ordinal(log: impl BufRead, offset: u64) -> io::Result<Option<ChosenPrompt>> {
    let mut ordinal = 0;
    let found = find_prompt(log, |at, v| {
        if at > offset {
            return Some(None);
        }
        if at == offset {
            return Some(Some(ChosenPrompt { ordinal, at: prompt_time(v), text: prompt_text(v) }));
        }
        ordinal += 1;
        None
    })?;
    Ok(found.flatten())
}

/// Where `chosen` starts in `log`; None when the prompt at its place is another one.
pub(crate) fn prompt_offset(log: impl BufRead, chosen: &ChosenPrompt) -> io::Result<Option<u64>> {
    let mut ordinal = 0;
    let found = find_prompt(log, |at, v| {
        let hit = (ordinal == chosen.ordinal).then(|| (prompt_time(v) == chosen.at && prompt_text(v) == chosen.text).then_some(at));
        ordinal += 1;
        hit
    })?;
    Ok(found.flatten())
}

/// What decides where a synced log's last finished turn is, besides its end marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncedFrom {
    /// The transcript is no longer on disk: no CLI is writing it.
    Gone,
    /// A Claude transcript: an answer's `stop_reason` tells a turn ended.
    Claude,
    /// Any other engine's transcript.
    Other,
}

impl SyncedFrom {
    /// For a card of `engine` whose transcript is at `transcript`.
    pub(crate) fn of(engine: &str, transcript: Option<&str>) -> Self {
        let gone = transcript.is_some_and(|t| matches!(Path::new(t).try_exists(), Ok(false)));
        match (gone, engine) {
            (true, _) => Self::Gone,
            (false, "claude") => Self::Claude,
            (false, _) => Self::Other,
        }
    }
}

/// Where a fork of a synced log ends, for [`ForkMode::Mirrored`]: the turn whose
/// prompt starts at `through` (None: the whole log), and the end of the log's
/// complete lines. A synced log marks each finished turn, so the fork ends at
/// the last finished one, or at the chosen turn (`at_offset`) when that one is
/// finished. Without any mark (a CLI that writes none), a Claude log's last turn
/// is finished when its last answer stopped; another engine's log is taken as it
/// is. A log whose transcript is gone is taken as it is too, as any fork: no CLI
/// can still be in a turn. `not_started` when the only turn is still running.
pub(crate) fn fork_point(mut log: impl BufRead + Seek, at_offset: Option<u64>, from: SyncedFrom) -> Result<(Option<u64>, u64), String> {
    let (done, end) = super::side_chat::completed_through(&mut log).map_err(|e| e.to_string())?;
    let through = match (from, done, at_offset) {
        (SyncedFrom::Gone, _, chosen) => chosen,
        (_, Some(done), Some(chosen)) if chosen <= done => Some(chosen),
        (_, Some(done), _) => Some(done),
        (SyncedFrom::Other, None, chosen) => chosen,
        (SyncedFrom::Claude, None, chosen) => {
            log.rewind().map_err(|e| e.to_string())?;
            match open_turn((&mut log).take(end)).map_err(|e| e.to_string())? {
                None => chosen,
                Some((open, _)) if chosen.is_some_and(|c| c < open) => chosen,
                Some((_, Some(before))) => Some(before),
                Some((_, None)) => return Err("not_started".to_string()),
            }
        }
    };
    Ok((through, end))
}

/// Where the last turn of a Claude `log` starts when its last answer has not
/// stopped (no `stop_reason` `end_turn` / `stop_sequence`: the CLI may still be
/// in it), and where the turn before it starts. None when it stopped.
fn open_turn(log: impl BufRead) -> io::Result<Option<(u64, Option<u64>)>> {
    let (mut before, mut last, mut stopped) = (None, None, false);
    each_record(log, |at, v| {
        if is_prompt(v) {
            (before, last, stopped) = (last, Some(at), false);
        } else if v.get("type").and_then(Value::as_str) == Some("assistant") {
            stopped = matches!(v.pointer("/message/stop_reason").and_then(Value::as_str), Some("end_turn" | "stop_sequence"));
        }
        None::<()>
    })?;
    Ok(last.filter(|_| !stopped).map(|open| (open, before)))
}

/// The time (`at`) of the prompt record at byte `offset` of the log at `path`.
fn prompt_time_at(path: &Path, offset: u64) -> io::Result<Option<i64>> {
    let mut file = open_log(path, OpenOptions::new().read(true))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut line = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut line)?;
    Ok(serde_json::from_slice::<Value>(&line).ok().as_ref().and_then(prompt_time))
}

/// The time (`at`) of the last end mark the sync wrote into the log at `path`,
/// before byte `until` when given.
fn last_synced_end(path: &Path, until: Option<u64>) -> io::Result<Option<i64>> {
    let mut last = None;
    each_record(BufReader::new(open_log(path, OpenOptions::new().read(true))?), |at, v| {
        if until.is_some_and(|u| at >= u) {
            return Some(());
        }
        if let Some(at) = synced_end_at(v) {
            last = Some(at);
        }
        None
    })?;
    Ok(last)
}

/// The time (`at`) of `v` when it is an end mark the sync wrote (one with a duration).
fn synced_end_at(v: &Value) -> Option<i64> {
    (v.get("type").and_then(Value::as_str) == Some(super::turn_marks::TURN_END) && v.get("duration_ms").is_some())
        .then(|| v.get("at").and_then(Value::as_i64))
        .flatten()
}

/// The end of the main-thread `turn_duration` line of `transcript` stamped `at`:
/// the line a synced end mark was made from.
fn turn_end_line(transcript: &[u8], at: i64) -> Option<usize> {
    let mut end = 0;
    for line in transcript.split_inclusive(|b| *b == b'\n') {
        end += line.len();
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if v.get("subtype").and_then(Value::as_str) == Some("turn_duration")
            && v.get("isSidechain").and_then(Value::as_bool) != Some(true)
            && super::turn_marks::timestamp_ms(&v) == Some(at)
        {
            return Some(end);
        }
    }
    None
}

/// `read`'s value; None, logged unless the file is just missing, when it failed.
fn readable<T>(file: &'static str, read: io::Result<T>) -> Option<T> {
    match read {
        Ok(v) => Some(v),
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!(event = "fork_mirrored_start_unreadable", file, error = %e);
            }
            None
        }
    }
}

/// How a fork of the synced Claude log at `log` carries the conversation:
/// `cut` is where the copy ends (the first prompt left out; None = all of it),
/// `transcript` the session's file, of which the sync measured `synced` bytes.
/// No session to carry (default) when the entry cannot be told.
pub(crate) fn claude_start(log: &Path, cut: Option<u64>, session: Option<&str>, transcript: Option<&str>, synced: Option<i64>) -> ForkStart {
    let (Some(session), Some(transcript)) = (session, transcript) else {
        return ForkStart::default();
    };
    let before = match cut.map(|at| readable("log", prompt_time_at(log, at))) {
        None => None,
        Some(Some(Some(at))) => Some(at),
        Some(_) => return ForkStart::default(),
    };
    // A transcript gone or unreadable: the fork starts a new session, as for any gone session.
    let Some(bytes) = readable("transcript", std::fs::read(transcript)) else {
        return ForkStart::default();
    };
    let resumed = |uuid: String| ForkStart { session_id: Some(session.to_string()), resume_at: Some(uuid), ..Default::default() };
    if let Some(uuid) = before.and_then(|at| claude_resume_at(&bytes, Some(at))) {
        return resumed(uuid);
    }
    // The log's last end mark before the cut names the transcript line its last
    // kept turn ended at. A whole copy ends there, as the CLI may have written past
    // the log since; without a mark, at the size the sync measured, which is taken
    // before the sync reads the file, so the file may hold more. A cut ends there
    // when the prompt left out gave no entry above: one the app sent is on no
    // transcript line (its `at` is the app's clock). A cut's entry must still be
    // resumable in the whole file, as the resume checks it there: a compact after
    // the mark rules it out, as it did above.
    let marked = readable("log", last_synced_end(log, cut)).flatten().and_then(|at| turn_end_line(&bytes, at));
    let measured = || synced.and_then(|n| usize::try_from(n).ok()).filter(|_| cut.is_none());
    let limit = match marked.or_else(measured) {
        Some(limit) => limit.min(bytes.len()),
        None if cut.is_some() => return ForkStart::default(),
        None => bytes.len(),
    };
    claude_resume_at(&bytes[..limit], None)
        .filter(|uuid| cut.is_none() || super::fork::resumable_at(&bytes, uuid))
        .map_or_else(ForkStart::default, resumed)
}

/// The entry a fork of a synced Claude log resumes at: the last main-chain
/// `user` / `assistant` entry of `transcript` before the line of the first
/// prompt the fork leaves out — `before`, that prompt's `at`, which the sync
/// took from the line's own `timestamp` — or the last one of all (`before`
/// None). None when that line is not there or Claude cannot resume at the
/// entry (`fork::resumable_at`: before its last compact).
pub(crate) fn claude_resume_at(transcript: &[u8], before: Option<i64>) -> Option<String> {
    let mut last: Option<String> = None;
    let mut found = before.is_none();
    for line in transcript.split(|b| *b == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if before.is_some() && super::turn_marks::timestamp_ms(&v) == before {
            found = true;
            break;
        }
        let main = matches!(v.get("type").and_then(Value::as_str), Some("user" | "assistant"))
            && v.get("isSidechain").and_then(Value::as_bool) != Some(true);
        if let Some(uuid) = v.get("uuid").and_then(Value::as_str).filter(|_| main) {
            last = Some(uuid.to_string());
        }
    }
    let uuid = last.filter(|_| found)?;
    super::fork::resumable_at(transcript, &uuid).then_some(uuid)
}

/// How a fork of the synced Codex log at `log` carries the thread `thread`: the
/// copy keeps `len` bytes of the log (None: all of it), whose last prompt and
/// end mark are found again in the thread's `rollout` to count the turns it
/// keeps ([`codex_keep_turns`]). No thread to carry (default) when that count
/// is in doubt.
pub(crate) fn codex_start(log: &Path, len: Option<u64>, thread: Option<&str>, rollout: Option<&str>) -> ForkStart {
    let (Some(thread), Some(rollout)) = (thread, rollout) else {
        return ForkStart::default();
    };
    let kept = open_log(log, OpenOptions::new().read(true))
        .and_then(|f| last_prompt_and_end(BufReader::new(f.take(len.unwrap_or(u64::MAX)))));
    let Some((Some(prompt), end)) = readable("log", kept) else {
        return ForkStart::default();
    };
    // A rollout gone or unreadable: the fork starts a new thread, as for any gone session.
    let counted = File::open(rollout).and_then(|f| codex_keep_turns(BufReader::new(f), prompt, end));
    match readable("rollout", counted).flatten() {
        Some(keep) => ForkStart { session_id: Some(thread.to_string()), keep_turns: Some(keep), ..Default::default() },
        None => ForkStart::default(),
    }
}

/// The time (`at`) of the last prompt of `log` (None when it has none, or no
/// time) and of its last end mark the sync wrote.
fn last_prompt_and_end(log: impl BufRead) -> io::Result<(Option<i64>, Option<i64>)> {
    let (mut prompt, mut end) = (None, None);
    each_record(log, |_, v| {
        if is_prompt(v) {
            prompt = prompt_time(v);
        } else if let Some(at) = synced_end_at(v) {
            end = Some(at);
        }
        None::<()>
    })?;
    Ok((prompt, end))
}

/// Rollout lines that can start, end or roll back a turn, or hold a user message.
const CODEX_TURN_EVENTS: [&str; 6] = ["task_started", "task_complete", "turn_aborted", "thread_rolled_back", "user_message", "UserMessage"];

/// The `event_msg` type of a Codex rollout record.
fn codex_event(v: &Value) -> Option<&str> {
    if v.get("type").and_then(Value::as_str) != Some("event_msg") {
        return None;
    }
    v.pointer("/payload/type").and_then(Value::as_str)
}

/// How many turns of the Codex `rollout` a fork keeps. A turn is counted at
/// each `task_started`, as `rollout_items::is_turn_start` does. Checked against
/// Codex CLI 0.179.0: its rollout writes a turn start as `task_started` and a
/// rollback as `thread_rolled_back`, and its app-server builds the thread's
/// turns from those events (`thread_history.rs`), keeping a steer in its turn.
/// How it handles a rollback or a user message outside a turn was not traced
/// line by line, hence the fallbacks. The fork keeps up to the turn of
/// the user message stamped `prompt` (the copy's last prompt, whose `at` the
/// sync took from that line) or, when later, of the `task_complete` stamped
/// `end` (the copy's last end mark: a turn without a prompt, as a compact,
/// stays too). None when the count is in doubt: a line not found or found in
/// two turns, a user message outside a started turn (a CLI that wrote no
/// `task_started`, whose turns the thread still holds), or a rollback.
fn codex_keep_turns(rollout: impl BufRead, prompt: i64, end: Option<i64>) -> io::Result<Option<u32>> {
    let (mut turn, mut open) = (0u32, false);
    let (mut asked, mut ended): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    for line in rollout.lines() {
        let line = line?;
        // Only these lines are parsed: a long rollout is mostly tool output.
        if !CODEX_TURN_EVENTS.iter().any(|k| line.contains(k)) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let at = super::turn_marks::timestamp_ms(&v);
        let user = match codex_event(&v) {
            Some("user_message") => true,
            Some("item_completed") => v.pointer("/payload/item/type").and_then(Value::as_str) == Some("UserMessage"),
            Some("task_started") => {
                (turn, open) = (turn + 1, true);
                false
            }
            Some("task_complete") => {
                if open && at.is_some() && at == end {
                    ended.push(turn);
                }
                open = false;
                false
            }
            Some("turn_aborted") => {
                open = false;
                false
            }
            Some("thread_rolled_back") => return Ok(None),
            _ => false,
        };
        if user {
            if !open {
                return Ok(None);
            }
            if at == Some(prompt) {
                asked.push(turn);
            }
        }
    }
    // A prompt the rollout holds twice in one turn (older CLIs write an event
    // and an item for it) is one turn.
    asked.dedup();
    ended.dedup();
    let keep = match (asked.as_slice(), ended.as_slice(), end) {
        ([p], [], None) => *p,
        ([p], [e], Some(_)) => (*p).max(*e),
        _ => return Ok(None),
    };
    Ok(Some(keep))
}

#[cfg(test)]
#[path = "fork_mirrored_tests.rs"]
mod tests;
