//! Rewind (`sessions.rewind`): take a stopped session's conversation back to
//! just before one of its prompts. It never creates, writes or deletes a
//! workspace file: only the run log (and the rows that point into it) change.
//!
//! Each prompt Puppeteer writes into the run log carries the `turn`
//! it was taken under, so a turn is found by its own log line, never by
//! counting. Taking the conversation back means cutting the log at that line
//! and telling the engine, at its next resume, where to pick up:
//!
//! - Claude: resume with `resumeSessionAt` = the last entry of the kept part
//!   (an `assistant` / `user` record's `uuid` in the log). The next prompt is
//!   chained there in the same session, and later resumes follow that branch.
//! - Codex: `thread/rollback` the number of turns cut, right after
//!   `thread/resume`. Rolled back for good.
//!
//! Neither engine can be told now (the run is stopped), so the cut is written
//! after the cut log as a `_puppeteer_rewind` record. It is pending until the
//! engine next starts on the session (a `system`/`init` record follows it):
//! only then is it consumed, so a resume that fails keeps it. A cut before the
//! session's first kept prompt starts a new session instead. When the log
//! holds turns of another engine session after the cut (the transcript was
//! lost and a new session started), or the engine cannot be told, the
//! conversation cannot follow: the rewind is refused and nothing changes.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use super::fork::ForkStart;
use super::rewind_fork::ForkFacts;
use super::turns::FEATURE;
use super::RunRegistry;
use crate::db::Db;

pub const MARKER: &str = "_puppeteer_rewind";

/// Where the engine picks up after a rewind (the `_puppeteer_rewind` record).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineCut {
    /// The session the cut applies to.
    pub session_id: Option<String>,
    /// Nothing of the session is kept: start a new one.
    pub fresh: bool,
    /// Claude: the last kept transcript entry.
    pub resume_at: Option<String>,
    /// Codex: turns to drop from the end of the thread.
    pub drop_turns: u32,
}

#[derive(Debug, PartialEq, Eq)]
struct LogCut {
    /// Byte offset of the turn's prompt line: the log is cut there.
    offset: u64,
    conversation: Result<EngineCut, &'static str>,
    /// Quote sets (`runs::quotes`) of the prompts the cut drops.
    quote_sets: Vec<String>,
    fork: ForkFacts,
    /// A cut in a fork's copied part forks its source again (`runs::rewind_fork`).
    refork: Option<ForkStart>,
}

pub(super) fn kind(v: &Value) -> Option<&str> {
    v.get("type").and_then(Value::as_str)
}

pub(super) fn init_session(v: &Value) -> Option<Option<String>> {
    (kind(v) == Some("system") && v.get("subtype").and_then(Value::as_str) == Some("init"))
        .then(|| v.get("session_id").and_then(Value::as_str).map(str::to_string))
}

/// A prompt Puppeteer handed the engine: a `user` record it wrote (no `uuid`,
/// unlike the engine's own records) that is neither a tool result nor one of
/// its own notes, nor a steer (added to a running turn, so no turn of its own).
pub(super) fn is_prompt(v: &Value) -> bool {
    if kind(v) != Some("user") || v.get("uuid").is_some() || v.get("note").is_some() || v.get("steer").is_some() {
        return false;
    }
    match v.pointer("/message/content") {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Array(blocks)) => {
            !blocks.is_empty() && blocks.iter().all(|b| b.get("type").and_then(Value::as_str) != Some("tool_result"))
        }
        _ => false,
    }
}

/// A transcript entry of the main conversation (not a subagent's), which a
/// Claude resume can be cut after.
pub(super) fn chain_entry(v: &Value) -> Option<(&str, Option<&str>)> {
    if !matches!(kind(v), Some("assistant") | Some("user")) {
        return None;
    }
    if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
        return None;
    }
    let uuid = v.get("uuid").and_then(Value::as_str)?;
    Some((uuid, v.get("session_id").and_then(Value::as_str)))
}

/// Where to cut `log` (JSON records, one per line) to go back before `turn`,
/// and what the engine must do. None when no prompt line carries that turn.
fn analyze(log: impl BufRead, engine: &str, session: Option<&str>, turn: i64) -> std::io::Result<Option<LogCut>> {
    let mut offset = 0u64;
    let mut cut: Option<u64> = None;
    let mut init_before: Option<Option<String>> = None;
    let mut last_entry: Option<(String, Option<String>)> = None;
    let mut other_session_after = false;
    let mut prompts_after = 0u32;
    // A cut still pending at the end of the log (no engine start since): the
    // turns it drops are still in the engine and go with this cut too.
    let mut pending: Option<(u32, EngineCut)> = None;
    let mut quote_sets: Vec<String> = Vec::new();
    let mut fork = ForkFacts::default();

    for line in log.split(b'\n') {
        let line = line?;
        let at = offset;
        offset += line.len() as u64 + 1;
        if line.first() != Some(&b'{') {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if cut.is_none() {
            if is_prompt(&v) && v.get("turn").and_then(Value::as_i64) == Some(turn) {
                cut = Some(at);
                prompts_after = 1;
                quote_sets.extend(super::quotes::set_of(&v).map(str::to_string));
            } else if let Some(s) = init_session(&v) {
                init_before = Some(s);
            } else if let Some((uuid, sid)) = chain_entry(&v) {
                last_entry = Some((uuid.to_string(), sid.map(str::to_string)));
            }
            fork.see(at, &v, cut);
            continue;
        }
        fork.see(at, &v, cut);
        quote_sets.extend(super::quotes::set_of(&v).map(str::to_string));
        if let Some(s) = init_session(&v) {
            pending = None;
            if s.as_deref() != session {
                other_session_after = true;
            }
        } else if kind(&v) == Some(MARKER) {
            if let Ok(marker) = serde_json::from_value::<EngineCut>(v.clone()) {
                pending = Some((prompts_after, marker));
            }
        } else if is_prompt(&v) {
            prompts_after += 1;
        }
    }
    let Some(offset) = cut else {
        return Ok(None);
    };
    // Prompts after a pending cut never reached the engine: it had not started.
    let drop_turns = match &pending {
        Some((before_marker, marker)) => before_marker + marker.drop_turns,
        None => prompts_after,
    };
    let conversation = if !matches!(engine, "claude" | "codex") {
        Err("engine")
    } else if other_session_after {
        Err("session_changed")
    } else {
        let fresh = EngineCut { session_id: session.map(str::to_string), fresh: true, resume_at: None, drop_turns };
        let same = session.is_some() && init_before.as_ref().is_some_and(|s| s.as_deref() == session);
        if !same {
            Ok(fresh)
        } else if engine == "codex" {
            Ok(EngineCut { fresh: false, ..fresh })
        } else {
            match last_entry {
                Some((uuid, sid)) if sid.as_deref() == session => {
                    Ok(EngineCut { fresh: false, resume_at: Some(uuid), ..fresh })
                }
                _ => Ok(fresh),
            }
        }
    };
    Ok(Some(LogCut { offset, conversation, quote_sets, fork, refork: None }))
}

/// The cut a resume must apply: the last `_puppeteer_rewind` record when no
/// engine start follows it. `records` are the log's last records, oldest first.
pub fn pending(records: &[String]) -> Option<EngineCut> {
    for line in records.iter().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if init_session(&v).is_some() {
            return None;
        }
        if kind(&v) == Some(MARKER) {
            return serde_json::from_value(v).ok();
        }
    }
    None
}

/// Open the run log, never through a link: it lies in the project, where the
/// agent writes, so a link there could point the rewind at any file.
pub(super) fn open_log(path: &Path, options: &mut std::fs::OpenOptions) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

/// Cut the log at `offset` and record the pending engine cut after it.
fn cut_log(path: &Path, offset: u64, cut: &EngineCut, turn: i64) -> Result<(), String> {
    let mut record = serde_json::to_value(cut).map_err(|e| e.to_string())?;
    record["type"] = Value::from(MARKER);
    record["turn"] = Value::from(turn);
    record["at"] = Value::from(chrono::Utc::now().to_rfc3339());
    replace_tail(path, offset, &record)
}

/// Cut the log at `offset` and append `record` as its last line.
pub(super) fn replace_tail(path: &Path, offset: u64, record: &Value) -> Result<(), String> {
    use std::io::Write;
    let f = open_log(path, std::fs::OpenOptions::new().write(true)).map_err(|e| e.to_string())?;
    f.set_len(offset).map_err(|e| e.to_string())?;
    drop(f);
    let mut f = open_log(path, std::fs::OpenOptions::new().append(true)).map_err(|e| e.to_string())?;
    f.write_all(format!("{record}\n").as_bytes()).map_err(|e| e.to_string())
}

struct RunFacts {
    engine: String,
    session_id: Option<String>,
    log: PathBuf,
    project_id: String,
    /// A side chat's log is split at its copied length: never re-forked.
    side_chat: bool,
}

async fn run_facts(db: &Db, registry: &RunRegistry, run_id: &str) -> Result<RunFacts, String> {
    crate::features::require(db, FEATURE).await?;
    let (engine, status, session_id, project, project_id, side_chat): (String, String, Option<String>, String, String, bool) =
        sqlx::query_as(
            "SELECT r.engine, r.status, r.session_id, p.path, r.project_id, r.side_of_run_id IS NOT NULL
             FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
        )
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    if status == "running" || registry.lock().await.contains_key(run_id) {
        return Err("run_active".into());
    }
    let log = crate::data_root::get().run_log(&project, run_id);
    Ok(RunFacts { engine, session_id, log, project_id, side_chat })
}

async fn log_cut(facts: &RunFacts, turn: i64) -> Result<Option<LogCut>, String> {
    let (path, engine, session, side_chat) =
        (facts.log.clone(), facts.engine.clone(), facts.session_id.clone(), facts.side_chat);
    tokio::task::spawn_blocking(move || {
        let file = match open_log(&path, std::fs::OpenOptions::new().read(true)) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut cut = analyze(BufReader::new(file), &engine, session.as_deref(), turn).map_err(|e| e.to_string())?;
        if let Some(c) = cut.as_mut().filter(|_| !side_chat) {
            c.refork = super::rewind_fork::start(&path, &engine, &c.fork, c.offset).map_err(|e| e.to_string())?;
        }
        Ok(cut)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Whether the conversation goes back too, and if not why: 'engine',
/// 'session_changed', or 'not_in_log' (the prompt's line was not found).
fn conversation_of(cut: &Option<LogCut>) -> (bool, Option<&'static str>) {
    match cut {
        Some(LogCut { refork: Some(_), .. }) | Some(LogCut { conversation: Ok(_), .. }) => (true, None),
        Some(LogCut { conversation: Err(why), .. }) => (false, Some(why)),
        None => (false, Some("not_in_log")),
    }
}

/// What the user confirmed: the whole analysed cut (where the engine resumes,
/// or why it cannot) and where the log is cut. A prompt appended since raises
/// `drop_turns`, a new session start turns it into `session_changed`. A
/// re-fork counts them itself: its start does not change with them.
fn fingerprint(cut: &Option<LogCut>) -> String {
    use sha2::Digest;
    if let Some(c @ LogCut { refork: Some(start), .. }) = cut {
        let start = serde_json::to_string(start).unwrap_or_default();
        let text = format!("{start}\n{}\n{}\n{}", c.fork.prompts_after, c.fork.inits_after, c.offset);
        return hex::encode(sha2::Sha256::digest(text));
    }
    let (conversation, offset) = match cut {
        Some(c) => (
            match &c.conversation {
                Ok(e) => serde_json::to_string(e).unwrap_or_default(),
                Err(why) => why.to_string(),
            },
            c.offset as i64,
        ),
        None => ("not_in_log".into(), -1),
    };
    hex::encode(sha2::Sha256::digest(format!("{conversation}\n{offset}")))
}

#[derive(Debug, Serialize)]
pub struct RewindPreview {
    pub turn: i64,
    pub conversation: bool,
    pub conversation_reason: Option<&'static str>,
    /// The agent starts a new session and does not remember the earlier messages.
    pub fresh: bool,
    /// Hand back to [`rewind_run`]: it refuses when the log changed since.
    pub fingerprint: String,
}

#[derive(Debug, Serialize)]
pub struct RewindOutcome {
    /// Always true: a rewind the conversation cannot follow is refused.
    pub conversation: bool,
}

#[tauri::command]
pub async fn preview_rewind(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    turn: i64,
) -> Result<RewindPreview, String> {
    preview(db.inner(), registry.inner(), &run_id, turn).await
}

/// [`preview_rewind`] over concrete refs. Reads the run log only.
pub(crate) async fn preview(db: &Db, registry: &RunRegistry, run_id: &str, turn: i64) -> Result<RewindPreview, String> {
    let facts = run_facts(db, registry, run_id).await?;
    let cut = log_cut(&facts, turn).await?;
    let (conversation, conversation_reason) = conversation_of(&cut);
    let fresh = conversation && cut.as_ref().is_some_and(|c| c.fork.loses_history(new_session(c)));
    Ok(RewindPreview { turn, conversation, conversation_reason, fresh, fingerprint: fingerprint(&cut) })
}

/// The next resume starts a new engine session.
fn new_session(c: &LogCut) -> bool {
    match (&c.refork, &c.conversation) {
        (Some(start), _) => start.session_id.is_none(),
        (None, Ok(e)) => e.fresh,
        (None, Err(_)) => false,
    }
}

/// Rewind as previewed: cut the log and leave the engine its cut for the next
/// resume. Refused when the conversation cannot go back.
#[tauri::command]
pub async fn rewind_run(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    turn: i64,
    fingerprint: String,
) -> Result<RewindOutcome, String> {
    rewind(db.inner(), registry.inner(), &run_id, turn, &fingerprint).await
}

/// [`rewind_run`] over concrete refs. The run stays claimed (`claim`) until the
/// log is read and cut: a resume cannot read a half-cut log.
pub(crate) async fn rewind(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    turn: i64,
    fingerprint: &str,
) -> Result<RewindOutcome, String> {
    let _claim = super::claim::take(registry, run_id).await.map_err(|_| "run_active")?;
    // A side chat copies this log without the claim: never cut it under the copy (TU-09).
    let _cut = super::log_reads::cut(run_id).await;
    let facts = run_facts(db, registry, run_id).await?;
    let cut = log_cut(&facts, turn).await?;
    if self::fingerprint(&cut) != fingerprint {
        return Err("log_changed".into());
    }
    let (can, why) = conversation_of(&cut);
    let Some(LogCut { offset, conversation, quote_sets, refork, .. }) = cut.filter(|_| can) else {
        return Err(format!("cannot_rewind: {}", why.unwrap_or("not_in_log")));
    };
    let path = facts.log.clone();
    let reforked = refork.is_some();
    // A new Claude session's running totals start at zero, so its first turn is not
    // differenced against the old ones. A cut in the same session keeps the baseline:
    // the CLI goes on from the session's last totals (seen in real logs). A re-fork
    // that carries the source goes on from totals the run cannot know, as a fork does.
    use super::model_usage::Baseline;
    let baseline = match refork {
        Some(start) => {
            let carried = start.session_id.is_some();
            let session = facts.session_id.as_deref();
            let cut = move || super::rewind_fork::cut_log(&path, offset, &start, turn);
            super::rewind_fork::refork(db, run_id, &facts.project_id, &facts.engine, session, cut).await?;
            Some(if carried { Baseline::unknown() } else { Baseline::fresh() })
        }
        None => {
            let engine_cut = conversation.map_err(|why| format!("cannot_rewind: {why}"))?;
            let new_session = engine_cut.fresh;
            tokio::task::spawn_blocking(move || cut_log(&path, offset, &engine_cut, turn))
                .await
                .map_err(|e| e.to_string())??;
            new_session.then(Baseline::fresh)
        }
    };
    // The user undid turns: nothing may continue them by itself. Only once the
    // log is cut, so a rewind that fails leaves them armed.
    crate::runs::auto_send::cancel_pending(db, run_id).await;
    if let Some(baseline) = baseline.filter(|_| facts.engine == "claude") {
        if let Err(e) = super::model_usage::reset_baseline(db, run_id, &baseline).await {
            tracing::warn!(event = "run_usage_baseline_reset_failed", run_id = %run_id, error = %e);
        }
    }
    crate::commands::session_search::refresh_run_later(db, run_id);
    // The cut is done: a failure here only leaves bookmarks the viewer no longer finds.
    if let Err(e) = super::bookmarks::drop_from(db, run_id, offset).await {
        tracing::warn!(event = "run_bookmarks_drop_failed", run_id = %run_id, error = %e);
    }
    // Likewise the quotes of the prompts cut away (an edited resend sends its own).
    if let Err(e) = super::quotes::drop_sets(db, run_id, &quote_sets).await {
        tracing::warn!(event = "run_quotes_drop_failed", run_id = %run_id, error = %e);
    }
    tracing::info!(event = "run_rewound", run_id = %run_id, turn, conversation = true, refork = reforked);
    Ok(RewindOutcome { conversation: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn prompt(text: &str, turn: Option<i64>) -> Value {
        let mut v = json!({ "type": "user", "message": { "role": "user", "content": text } });
        if let Some(t) = turn {
            v["turn"] = json!(t);
        }
        v
    }

    fn init(session: &str) -> Value {
        json!({ "type": "system", "subtype": "init", "session_id": session })
    }

    fn assistant(uuid: &str, session: &str) -> Value {
        json!({ "type": "assistant", "uuid": uuid, "session_id": session, "parent_tool_use_id": null,
                "message": { "content": [{ "type": "text", "text": "ok" }] } })
    }

    fn tool_result(uuid: Option<&str>, session: &str) -> Value {
        let mut v = json!({ "type": "user", "session_id": session, "parent_tool_use_id": null,
                            "message": { "content": [{ "type": "tool_result", "tool_use_id": "t", "content": "x" }] } });
        if let Some(u) = uuid {
            v["uuid"] = json!(u);
        }
        v
    }

    fn log(records: &[Value]) -> String {
        let mut out = String::from("[stderr] warming up\n");
        for r in records {
            out.push_str(&r.to_string());
            out.push('\n');
        }
        out
    }

    fn cut(text: &str, engine: &str, session: Option<&str>, turn: i64) -> Option<LogCut> {
        analyze(text.as_bytes(), engine, session, turn).unwrap()
    }

    fn engine(c: &Option<LogCut>) -> Result<EngineCut, &'static str> {
        c.as_ref().unwrap().conversation.clone()
    }

    /// Three Claude turns in one session, a subagent entry and a tool result in turn 2.
    fn claude_log() -> String {
        log(&[
            prompt("one", Some(1)),
            init("s1"),
            assistant("a1", "s1"),
            prompt("two", Some(2)),
            init("s1"),
            assistant("a2", "s1"),
            json!({ "type": "assistant", "uuid": "sub", "session_id": "s1", "parent_tool_use_id": "t" }),
            tool_result(Some("r2"), "s1"),
            json!({ "type": "result", "uuid": "res2", "session_id": "s1" }),
            prompt("three", Some(3)),
            assistant("a3", "s1"),
        ])
    }

    #[test]
    fn claude_resumes_after_the_last_kept_entry_and_the_log_is_cut_at_the_prompt() {
        let text = claude_log();
        let c = cut(&text, "claude", Some("s1"), 3);
        let offset = c.as_ref().unwrap().offset as usize;
        assert!(text[offset..].starts_with(&prompt("three", Some(3)).to_string()));
        assert_eq!(
            engine(&c),
            Ok(EngineCut { session_id: Some("s1".into()), fresh: false, resume_at: Some("r2".into()), drop_turns: 1 })
        );
        // Turn 2: the cut keeps turn 1, whose last entry is a1.
        assert_eq!(engine(&cut(&text, "claude", Some("s1"), 2)).unwrap().resume_at.as_deref(), Some("a1"));
        // Turn 1: nothing of the session is kept.
        let first = engine(&cut(&text, "claude", Some("s1"), 1)).unwrap();
        assert!(first.fresh);
        assert_eq!(first.drop_turns, 3);
        // A turn no prompt line carries.
        assert_eq!(cut(&text, "claude", Some("s1"), 9), None);
    }

    #[test]
    fn codex_drops_every_prompt_from_the_cut_wakes_included() {
        let text = log(&[
            prompt("one", Some(1)),
            init("th"),
            tool_result(None, "th"),
            json!({ "type": "result" }),
            init("th"),
            prompt("two", Some(2)),
            json!({ "type": "result" }),
            prompt("[session] A worker you spawned has finished", Some(3)),
            json!({ "type": "result" }),
            prompt("four", None),
            json!({ "type": "user", "message": { "role": "user", "content": "Skipped 1 SSE server" }, "note": true }),
        ]);
        let c = engine(&cut(&text, "codex", Some("th"), 2)).unwrap();
        assert_eq!((c.fresh, c.drop_turns, c.resume_at), (false, 3, None));
    }

    #[test]
    fn a_steer_is_no_turn_to_drop_or_cut_at() {
        let steer = json!({ "type": "user", "message": { "role": "user", "content": "use tabs" }, "steer": true });
        let text = log(&[
            init("th"),
            prompt("one", Some(1)),
            prompt("two", Some(2)),
            steer.clone(),
            json!({ "type": "result" }),
            prompt("three", Some(3)),
            steer,
        ]);
        // Codex took the steers through turn/steer: only turns 2 and 3 exist to drop.
        assert_eq!(engine(&cut(&text, "codex", Some("th"), 2)).unwrap().drop_turns, 2);
        assert_eq!(engine(&cut(&text, "codex", Some("th"), 3)).unwrap().drop_turns, 1);
    }

    #[test]
    fn another_session_after_the_cut_means_no_conversation_rewind_and_an_unknown_engine_too() {
        let text = log(&[
            prompt("one", Some(1)),
            init("old"),
            assistant("a1", "old"),
            prompt("two", Some(2)),
            init("new"),
            assistant("a2", "new"),
        ]);
        assert_eq!(engine(&cut(&text, "claude", Some("new"), 1)), Err("session_changed"));
        // The new session began with turn 2: going back before it starts afresh.
        assert!(engine(&cut(&text, "claude", Some("new"), 2)).unwrap().fresh);
        assert_eq!(engine(&cut(&claude_log(), "shell", Some("s1"), 2)), Err("engine"));
    }

    #[test]
    fn a_second_rewind_before_the_first_was_applied_keeps_its_dropped_turns() {
        let first = EngineCut { session_id: Some("th".into()), fresh: false, resume_at: None, drop_turns: 2 };
        let mut marker = serde_json::to_value(&first).unwrap();
        marker["type"] = json!(MARKER);
        let text = log(&[
            init("th"),
            prompt("one", Some(1)),
            prompt("two", Some(2)),
            marker.clone(),
            // Sent after the cut, but the engine never started: not in the thread.
            prompt("three", Some(5)),
        ]);
        assert_eq!(engine(&cut(&text, "codex", Some("th"), 2)).unwrap().drop_turns, 1 + 2);
        // Once the engine started after it, the marker is spent.
        let applied = log(&[init("th"), prompt("one", Some(1)), prompt("two", Some(2)), marker, init("th"), prompt("x", Some(5))]);
        assert_eq!(engine(&cut(&applied, "codex", Some("th"), 2)).unwrap().drop_turns, 2);
    }

    #[tokio::test]
    async fn the_quotes_of_the_cut_prompts_are_dropped_and_the_kept_ones_stay() {
        let quoted = |text: &str, turn: i64, set: &str| {
            let mut v = prompt(text, Some(turn));
            v["quote_set"] = json!(set);
            v
        };
        let text = log(&[
            quoted("one", 1, "set-1"),
            init("s1"),
            assistant("a1", "s1"),
            quoted("two", 2, "set-2"),
            assistant("a2", "s1"),
            // A quote set only counts on a user record.
            json!({ "type": "assistant", "quote_set": "set-x", "uuid": "a3", "session_id": "s1" }),
            quoted("three", 3, "set-3"),
        ]);
        let c = cut(&text, "claude", Some("s1"), 2).unwrap();
        assert_eq!(c.quote_sets, ["set-2", "set-3"]);
        assert_eq!(cut(&text, "claude", Some("s1"), 3).unwrap().quote_sets, ["set-3"]);

        let db = crate::runs::bookmarks::tests::db_with_run("r1").await;
        let q = |excerpt: &str| crate::runs::quotes::QuoteInput {
            kind: "text".into(),
            excerpt: excerpt.into(),
            ..Default::default()
        };
        for set in ["set-1", "set-2", "set-3"] {
            crate::runs::quotes::save(&db, "r1", set, vec![q("a"), q("b")]).await.unwrap();
        }
        assert_eq!(crate::runs::quotes::drop_sets(&db, "r1", &c.quote_sets).await.unwrap(), 4);
        let left: Vec<String> = crate::runs::quotes::of_run(&db, "r1")
            .await
            .unwrap()
            .into_iter()
            .map(|q| q.quote_set)
            .collect();
        assert_eq!(left, ["set-1", "set-1"]);
    }

    // A steer's quote set goes with the turn it joined: dropped with a cut
    // turn, kept before the cut. The steers add no turn to drop.
    #[tokio::test]
    async fn the_quotes_of_steers_follow_the_turn_they_joined() {
        let steer = |text: &str, set: &str| {
            json!({ "type": "user", "message": { "role": "user", "content": text }, "steer": true, "steer_id": set, "quote_set": set })
        };
        let two = prompt("two", Some(2));
        let text = log(&[
            init("th"),
            prompt("one", Some(1)),
            steer("a", "set-a"),
            json!({ "type": "result" }),
            two.clone(),
            steer("b", "set-b"),
            json!({ "type": "result" }),
            prompt("three", Some(3)),
            steer("c", "set-c"),
        ]);
        let c = cut(&text, "codex", Some("th"), 2).unwrap();
        assert!(text[c.offset as usize..].starts_with(&two.to_string()));
        assert_eq!(c.quote_sets, ["set-b", "set-c"]);
        assert_eq!(c.conversation.as_ref().unwrap().drop_turns, 2);

        let db = crate::runs::bookmarks::tests::db_with_run("r1").await;
        let q = crate::runs::quotes::QuoteInput { kind: "text".into(), excerpt: "x".into(), ..Default::default() };
        for set in ["set-a", "set-b", "set-c"] {
            crate::runs::quotes::save(&db, "r1", set, vec![q.clone()]).await.unwrap();
        }
        assert_eq!(crate::runs::quotes::drop_sets(&db, "r1", &c.quote_sets).await.unwrap(), 2);
        let left: Vec<String> = crate::runs::quotes::of_run(&db, "r1").await.unwrap().into_iter().map(|q| q.quote_set).collect();
        assert_eq!(left, ["set-a"]);
    }

    #[test]
    fn a_cut_is_pending_until_the_engine_starts_again() {
        let path = std::env::temp_dir().join(format!("puppeteer-rewind-{}.log", uuid::Uuid::new_v4()));
        std::fs::write(&path, claude_log()).unwrap();
        let c = cut(&claude_log(), "claude", Some("s1"), 2).unwrap();
        let engine_cut = c.conversation.unwrap();
        cut_log(&path, c.offset, &engine_cut, 2).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        assert_eq!(lines.len(), 5, "warm-up, prompt 1, init, a1, the marker: {text}");
        assert_eq!(pending(&lines), Some(engine_cut.clone()));

        let mut resumed = lines.clone();
        resumed.push("[stderr] --- resumed session s1 ---".into());
        assert_eq!(pending(&resumed), Some(engine_cut));
        resumed.push(init("s1").to_string());
        assert_eq!(pending(&resumed), None);
        assert_eq!(pending(&claude_log().lines().map(str::to_string).collect::<Vec<_>>()), None);
        let _ = std::fs::remove_file(path);
    }

    // The log sits in the project, where the agent writes: a link there must not
    // get the rewind to truncate (or read) a file elsewhere.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_linked_log_is_neither_read_nor_cut() {
        let dir = std::env::temp_dir().join(format!("puppeteer-rewind-link-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (target, log) = (dir.join("notes.txt"), dir.join("r1.log"));
        std::fs::write(&target, claude_log()).unwrap();
        std::os::unix::fs::symlink(&target, &log).unwrap();
        let facts = RunFacts {
            engine: "claude".into(),
            session_id: Some("s1".into()),
            log: log.clone(),
            project_id: "p1".into(),
            side_chat: false,
        };
        assert!(log_cut(&facts, 2).await.is_err());
        let c = cut(&claude_log(), "claude", Some("s1"), 2).unwrap();
        assert!(cut_log(&log, c.offset, &c.conversation.unwrap(), 2).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), claude_log());
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
#[path = "rewind_flow_tests.rs"]
mod flow_tests;

#[cfg(test)]
#[path = "rewind_fork_tests.rs"]
mod fork_tests;

#[cfg(test)]
#[path = "rewind_refork_tests.rs"]
mod refork_tests;
