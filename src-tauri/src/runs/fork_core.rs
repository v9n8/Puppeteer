//! The copy behind Fork (UX-28) and side chats (TU-09): a new run with the
//! source's settings and its log up to the fork point. `fork.rs` holds how the
//! log is cut and how the engine copies the conversation; this file makes the run.
//!
//! A side chat ([`ForkMode::Side`]) is asked beside its source, which goes on as
//! it was: no run claim (the source may be running a turn), its scheduled sends
//! stay, and the copy ends at the last finished turn, at a length pinned before
//! the copy so lines the source appends meanwhile stay out.
//!
//! A fork of a session synced from the CLI ([`ForkMode::Mirrored`], set up by
//! `fork_mirrored`) is a Fork that also ends at the last finished turn. Its
//! conversation comes from the engine's own file (Claude transcript, Codex
//! rollout) rather than the log, as a synced log holds no engine record to
//! carry it, unless the app continued the session: the log's own records carry
//! it then. A side chat of such a session takes the same cut and the same
//! conversation.

use std::io::{BufReader, Read};
use std::path::PathBuf;

use uuid::Uuid;

use super::fork::{analyze, pending_in, write_log, ForkOutcome};
use super::rewind::open_log;
use super::RunRegistry;
use crate::commands::github::RunRecord;
use crate::db::Db;

/// How the copy treats its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForkMode {
    /// Fork: the source is stopped and claimed while it is copied; the user goes on in the fork.
    Regular,
    /// Side chat: hidden, beside a source that goes on (`runs.side_of_run_id`).
    Side,
    /// Fork of a session synced from the CLI (`runs.mirrored`), just synced:
    /// the CLI may be in a turn the copy leaves out.
    Mirrored,
}

#[derive(sqlx::FromRow)]
struct Source {
    project_id: String,
    repo_id: Option<String>,
    #[sqlx(rename = "type")]
    run_type: String,
    ref_number: Option<i64>,
    status: String,
    engine: String,
    model: Option<String>,
    input_path: Option<String>,
    output_path: Option<String>,
    session_id: Option<String>,
    transcript_path: Option<String>,
    transcript_synced_size: Option<i64>,
    claude_account_id: Option<String>,
    codex_account_id: Option<String>,
    title: Option<String>,
    style: Option<String>,
    effort: Option<String>,
    system_instruction: Option<String>,
    framing_seeded: i64,
    claude_append: Option<String>,
    role: Option<String>,
    conductor_run_id: Option<String>,
    deleted_at: Option<String>,
    side_of_run_id: Option<String>,
    mirrored: i64,
    forked_at: Option<String>,
    project_path: String,
}

pub(super) fn log_path(project: &str, run_id: &str) -> PathBuf {
    crate::data_root::get().run_log(project, run_id)
}

/// Fork `run_id` after the turn whose prompt record starts at byte `at_offset`
/// of its log (the whole conversation when None; a side chat always ends at the
/// last finished turn). Errors: 'run_active', 'run_trashed', 'engine',
/// 'fork_worker', 'not_started', 'no_log', 'fork_point_unknown'; a side chat
/// also 'source_busy' (a Codex turn running, no finished turn yet, a Rewind
/// cutting the log) and 'side_of_side'.
pub(crate) async fn fork_at(
    db: &Db,
    registry: &RunRegistry,
    run_id: &str,
    at_offset: Option<u64>,
    mode: ForkMode,
) -> Result<ForkOutcome, String> {
    let side = mode == ForkMode::Side;
    // Held to the end: no resume rewrites the source log while it is copied.
    // A side chat holds a read guard instead, against a Rewind of the source.
    let _claim = match mode {
        ForkMode::Mirrored | ForkMode::Regular => Some(super::claim::take(registry, run_id).await.map_err(|_| "run_active")?),
        ForkMode::Side => None,
    };
    let _read = match mode {
        ForkMode::Mirrored | ForkMode::Regular => None,
        ForkMode::Side => Some(super::log_reads::read(run_id)?),
    };
    let src: Source = sqlx::query_as(
        "SELECT r.project_id, r.repo_id, r.type, r.ref_number, r.status, r.engine, r.model, r.input_path, r.output_path,
                r.session_id, r.transcript_path, r.transcript_synced_size, r.claude_account_id, r.codex_account_id, r.title, r.style, r.effort, r.system_instruction,
                r.framing_seeded, r.claude_append, r.role, r.conductor_run_id, r.deleted_at, r.side_of_run_id, r.mirrored, r.forked_at, p.path AS project_path
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    let running = src.status == "running";
    if running {
        match mode {
            ForkMode::Mirrored | ForkMode::Regular => return Err("run_active".into()),
            // Codex refuses `thread/fork` while the thread runs a turn: the panel waits for its end.
            ForkMode::Side if src.engine == "codex" => return Err("source_busy".into()),
            ForkMode::Side => {}
        }
    }
    if src.deleted_at.is_some() {
        return Err("run_trashed".into());
    }
    if !matches!(src.engine.as_str(), "claude" | "codex") {
        return Err("engine".into());
    }
    // A worker runs in its conductor's worktree, which goes with the conductor.
    if src.role.as_deref() == Some("worker") || src.conductor_run_id.as_deref().is_some_and(|c| !c.is_empty()) {
        return Err("fork_worker".into());
    }
    if src.status == "fetched" {
        return Err("not_started".into());
    }
    if side && src.side_of_run_id.is_some() {
        return Err("side_of_side".into());
    }
    // A log synced from the CLI (Fork of a synced card, or its side chat): it ends at its last
    // finished turn, and carries the conversation from the engine's file unless its own records do.
    let synced_log = mode == ForkMode::Mirrored || (side && src.mirrored != 0);

    let source_log = log_path(&src.project_path, run_id);
    let path = source_log.clone();
    let (engine, session, transcript) = (src.engine.clone(), src.session_id.clone(), src.transcript_path.clone());
    let synced = src.transcript_synced_size;
    // Only a run made by a fork holds fork records: others skip the owner read.
    let forked = src.forked_at.is_some();
    type LogCut = Result<(Option<super::fork::ForkCut>, Option<String>, Option<u64>), String>;
    let (cut, transcript, pinned) = tokio::task::spawn_blocking(move || -> LogCut {
        let open = || match open_log(&path, std::fs::OpenOptions::new().read(true)) {
            Ok(f) => Ok(f),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("no_log".to_string()),
            Err(e) => Err(e.to_string()),
        };
        // A side chat reads complete lines up to a length taken now, ending at
        // the last finished turn while a turn is open in them, whatever the
        // status read above says: a turn may have begun since.
        let (through, pinned) = match mode {
            ForkMode::Regular => (at_offset, None),
            ForkMode::Side if !synced_log => {
                let t = super::side_chat::log_turns(BufReader::new(open()?)).map_err(|e| e.to_string())?;
                match (running, t.done) {
                    (true, None) => return Err("source_busy".to_string()),
                    (_, Some(done)) if running || t.open => (Some(done), Some(t.end)),
                    _ => (None, Some(t.end)),
                }
            }
            ForkMode::Side | ForkMode::Mirrored => {
                let from = super::fork_mirrored::SyncedFrom::of(&engine, transcript.as_deref());
                let (through, end) = super::fork_mirrored::fork_point(BufReader::new(open()?), at_offset, from)?;
                (through, Some(end))
            }
        };
        let file = open()?;
        // A copied turn belongs to the session the first fork record after it
        // forked, at any depth of the chain; a synced log keeps its own path.
        let owner = if forked && !synced_log {
            let log = BufReader::new(open()?.take(pinned.unwrap_or(u64::MAX)));
            super::rewind_fork::kept_turn_owner(log, through).map_err(|e| e.to_string())?
        } else {
            None
        };
        // With no owner the turn is the run's own; a fork not started yet has no
        // session of its own: a fork of it copies the session that one will copy.
        let (session, transcript) = match (owner, session) {
            (Some(o), _) => (o.session_id, o.transcript_path),
            (None, Some(s)) => (Some(s), transcript),
            (None, None) => pending_in(&path).map_or((None, None), |f| (f.session_id, f.transcript_path)),
        };
        let log = BufReader::new(file.take(pinned.unwrap_or(u64::MAX)));
        let mut cut = analyze(log, &engine, session.as_deref(), through).map_err(|e| e.to_string())?;
        // A synced log holds no engine record to carry the conversation from: a Claude
        // one resumes from the transcript, a Codex one keeps the thread's turns its
        // rollout counts up to the copy's end. A synced card continued in the app keeps
        // its log, whose own records then carry the app's later turns: its fork or side
        // chat resumes from them, as any other.
        let from_transcript = cut.as_ref().is_some_and(|c| c.start.session_id.is_none());
        if let Some(c) = cut.as_mut().filter(|_| synced_log && from_transcript) {
            c.start = if engine == "claude" {
                super::fork_mirrored::claude_start(&path, c.len, session.as_deref(), transcript.as_deref(), synced)
            } else {
                super::fork_mirrored::codex_start(&path, c.len.or(pinned), session.as_deref(), transcript.as_deref())
            };
        }
        Ok((cut, transcript, pinned))
    })
    .await
    .map_err(|e| e.to_string())??;
    let cut = cut.ok_or("fork_point_unknown")?;
    let len = cut.len.or(pinned);
    let mut start = cut.start;
    if start.session_id.is_some() {
        start.transcript_path = transcript;
    }
    let conversation = start.session_id.is_some();

    let new_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let new_log = log_path(&src.project_path, &new_id);
    let written = {
        let (source_log, new_log, from) = (source_log, new_log.clone(), run_id.to_string());
        tokio::task::spawn_blocking(move || write_log(&source_log, &new_log, len, &start, &from))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
    };
    // A side chat starts unnamed: its tab titles it from its first prompt until the user names it.
    let title = (!side).then(|| src.title.as_deref().map(|t| format!("{t} (fork)"))).flatten();
    let side_of = side.then(|| (run_id, len.unwrap_or(0)));
    let saved = match written {
        Ok(()) => {
            save(db, &src, run_id, &new_id, &now, title.as_deref(), len, cut.last_turn, &cut.quote_sets, side_of, conversation).await
        }
        Err(e) => Err(e),
    };
    if let Err(e) = saved {
        let _ = std::fs::remove_file(&new_log);
        return Err(e);
    }
    super::codex_ran_mode::copy_to_fork(db, run_id, &new_id).await;
    // The user carries on in the fork: the source continuing too would run twice in one folder.
    // A side chat is asked beside the source, whose scheduled sends stay (TU-09).
    if mode != ForkMode::Side {
        crate::runs::auto_send::cancel_pending(db, run_id).await;
    }
    super::image_assets::share_with_fork(&log_path(&src.project_path, run_id), &new_log);
    tracing::info!(event = "run_forked", run_id = %run_id, fork = %new_id, at_offset = ?at_offset, conversation, side);
    Ok(ForkOutcome {
        run: RunRecord {
            id: new_id,
            project_id: src.project_id,
            repo_id: src.repo_id,
            run_type: src.run_type,
            ref_number: src.ref_number,
            status: "done".to_string(),
            engine: src.engine,
            model: src.model,
            input_path: src.input_path,
            output_path: src.output_path,
            session_id: None,
            claude_account_id: src.claude_account_id,
            codex_account_id: src.codex_account_id,
            started_at: Some(now.clone()),
            finished_at: Some(now.clone()),
            created_at: now.clone(),
            last_activity_at: Some(now),
            title,
            pinned: false,
            protected: false,
            role: None,
            conductor_run_id: None,
            style: src.style,
            effort: src.effort,
            forked_from_run_id: Some(run_id.to_string()),
            end_reason: None,
            flag_id: None,
            worktree_path: None, archived_at: None, unread_at: None, mirrored: false,
        },
        conversation,
    })
}

/// The fork's row, its MCP overrides, and the turns, bookmarks and quotes
/// of the kept turns (the log is copied byte for byte, so offsets, turns and
/// quote sets still match; the fork's next turn is numbered after the kept ones).
/// `side_of`: the main session and the copied length of a side chat.
/// `conversation`: the copy resumes the source's engine session (its usage baseline).
#[allow(clippy::too_many_arguments)]
async fn save(
    db: &Db,
    src: &Source,
    from: &str,
    id: &str,
    now: &str,
    title: Option<&str>,
    len: Option<u64>,
    last_turn: Option<i64>,
    quote_sets: &[String],
    side_of: Option<(&str, u64)>,
    conversation: bool,
) -> Result<(), String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, model, input_path, output_path,
                           claude_account_id, codex_account_id, title, style, effort, system_instruction, framing_seeded,
                           claude_append, started_at, finished_at, created_at, last_activity_at, forked_from_run_id, forked_at,
                           side_of_run_id, side_from)
         VALUES (?, ?, ?, ?, ?, 'done', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(&src.project_id)
    .bind(&src.repo_id)
    .bind(&src.run_type)
    .bind(src.ref_number)
    .bind(&src.engine)
    .bind(&src.model)
    .bind(&src.input_path)
    .bind(&src.output_path)
    .bind(&src.claude_account_id)
    .bind(&src.codex_account_id)
    .bind(title)
    .bind(&src.style)
    .bind(&src.effort)
    .bind(&src.system_instruction)
    .bind(src.framing_seeded)
    .bind(&src.claude_append)
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(from)
    .bind(now)
    .bind(side_of.map(|(main, _)| main))
    .bind(side_of.map(|(_, at)| at as i64))
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    sqlx::query(
        "INSERT INTO run_mcp_overrides (run_id, server_key, enabled, updated_at)
         SELECT ?, server_key, enabled, ? FROM run_mcp_overrides WHERE run_id = ?",
    )
    .bind(id)
    .bind(now)
    .bind(from)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if let Some(turn) = last_turn {
        sqlx::query(
            "INSERT INTO run_turns (run_id, turn, created_at, status)
             SELECT ?, turn, created_at, status FROM run_turns WHERE run_id = ? AND turn <= ?",
        )
        .bind(id)
        .bind(from)
        .bind(turn)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        // Whatever the source kept, the fork's next turn must come after the kept ones.
        sqlx::query(
            "INSERT OR IGNORE INTO run_turns (run_id, turn, created_at, status) VALUES (?, ?, ?, 'pruned')",
        )
        .bind(id)
        .bind(turn)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    let marks: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT log_offset, side, label, created_at FROM run_bookmarks WHERE run_id = ? AND log_offset < ?",
    )
    .bind(from)
    .bind(len.map_or(i64::MAX, |n| n as i64))
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    for (offset, side, label, created_at) in marks {
        sqlx::query("INSERT INTO run_bookmarks (id, run_id, log_offset, side, label, created_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(Uuid::new_v4().to_string())
            .bind(id)
            .bind(offset)
            .bind(side)
            .bind(label)
            .bind(created_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    super::quotes::copy_sets(&mut tx, from, id, quote_sets).await?;
    // A Claude copy's running totals go on from a figure the run cannot know (the
    // kept part's last result or the source's later totals; real logs could not
    // tell): its first turn is recorded from its own `usage`, never the source's history.
    if src.engine == "claude" {
        use super::model_usage::{save_baseline, Baseline};
        let baseline = if conversation { Baseline::unknown() } else { Baseline::fresh() };
        save_baseline(&mut tx, id, &baseline).await.map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "fork_chain_tests.rs"]
mod chain_tests;
