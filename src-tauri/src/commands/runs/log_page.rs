use super::*;

#[derive(Debug, Serialize)]
pub struct RunLog {
    pub content: String,
}

/// Whether `engine`'s shared transcript store may be read (its mirror switch).
async fn mirror_on(db: &Db, engine: Option<&str>) -> bool {
    match engine {
        Some("claude") => crate::features::is_on(db, crate::commands::sessions::CLAUDE_MIRROR).await,
        Some("codex") => crate::features::is_on(db, crate::commands::codex_sessions::CODEX_MIRROR).await,
        _ => false,
    }
}

#[tauri::command]
pub async fn get_run_log(db: State<'_, Db>, run_id: String) -> Result<RunLog, String> {
    use sqlx::Row;
    let row = sqlx::query(
        "SELECT r.project_id, r.output_path, r.engine, r.session_id, r.transcript_path,
                p.name as project_name, p.path as project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(&run_id)
    .fetch_one(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    let project_id: String = row.get("project_id");
    let output_path: Option<String> = row.get("output_path");
    let engine: Option<String> = row.get("engine");
    let session_id: Option<String> = row.get("session_id");
    let transcript_path: Option<String> = row.get("transcript_path");
    let project_name: String = row.get("project_name");
    let project_path: String = row.get("project_path");

    // Conventional log file written by start_run / resume_run drain task.
    // Prefer this over output_path because output_path may still point to the
    // input markdown when an earlier UPDATE silently failed or hasn't run yet.
    let conv_path = crate::data_root::get().run_log(&project_path, &run_id);

    // Both engines persist conversations to a shared transcript store the CLI /
    // VS Code extension also write. Run the same upsert core the watcher uses so
    // that, if the session was continued outside Puppeteer, the log AND usage are
    // refreshed (and the synced-size marker advanced) before we read. The core
    // skips live runs and no-ops when nothing changed. Not while the engine's
    // mirror switch is off: the store is then not read at all.
    let mirrored = mirror_on(db.inner(), engine.as_deref()).await;
    match (engine.as_deref(), session_id.as_deref()) {
        (Some("claude"), Some(sid)) if mirrored => {
            let _ = crate::commands::sessions::upsert_claude_session(
                db.inner(),
                &project_id,
                &project_name,
                &project_path,
                None,
                sid,
                None,
                false,
            )
            .await;
        }
        (Some("codex"), Some(sid)) if mirrored => {
            // Prefer the cached rollout path; only walk the tree if it's gone.
            let file = match transcript_path.map(PathBuf::from).filter(|p| p.is_file()) {
                Some(file) => Some(file),
                None => crate::commands::codex_sessions::codex_session_file(db.inner(), sid).await,
            };
            if let Some(file) = file {
                let _ = crate::commands::codex_sessions::upsert_codex_session_file(
                    db.inner(),
                    &project_id,
                    &project_name,
                    &project_path,
                    None,
                    sid,
                    &file,
                    false,
                )
                .await;
            }
        }
        _ => {}
    }

    // tokio::fs: a log can be tens of MB, too much to read on an async worker
    // thread (RT-29).
    if let Ok(content) = tokio::fs::read_to_string(&conv_path).await {
        if !content.trim().is_empty() {
            return Ok(RunLog { content });
        }
    }

    let content = match output_path {
        Some(p) => tokio::fs::read_to_string(&p).await.unwrap_or_default(),
        None => String::new(),
    };
    Ok(RunLog { content })
}

#[derive(Debug, Serialize)]
pub struct RunLogPath {
    /// Absolute path of the log file backing the run, or `None` when no log file
    /// exists on disk yet (so the UI can disable the copy / view actions).
    pub path: Option<String>,
}

/// Resolve the absolute path of the log file backing a run/session, using the
/// same priority `get_run_log` reads its content from:
///   1. the conventional `.puppeteer/runs/<id>.log` written by start_run/resume_run,
///   2. the shared Claude/Codex transcript (`transcript_path`) for mirrored
///      sessions — falling back to the conventional session-store location when
///      the cached path is missing,
///   3. the recorded `output_path`.
/// Unlike `get_run_log` this returns the path (not the content) so the frontend
/// can copy it to the clipboard or open it in the file viewer.
#[tauri::command]
pub async fn get_run_log_path(db: State<'_, Db>, run_id: String) -> Result<RunLogPath, String> {
    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    Ok(RunLogPath {
        path: resolve_log_source(&row, &run_id)
            .map(|(_, p)| p.to_string_lossy().into_owned()),
    })
}

// ── Log revision + paged reads ───────────────────────────────────────────────
//
// `get_run_log` returns the ENTIRE log as one JSON string. Real logs reach ~29MB
// here, and the frontend re-requested one on every window focus — read, JSON
// encode, IPC, JSON decode, full re-parse, every time. The two commands below
// replace that: `get_run_log_revision` is a cheap fingerprint so an unchanged log
// is never re-read, and `get_run_log_page` reads a bounded window of records
// instead of the whole file.

/// Which of the three candidate files is actually backing a run right now.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LogSource {
    /// `.puppeteer/runs/<id>.log`, written by the run's own drain task.
    Conventional,
    /// Shared Claude/Codex transcript — also written by the CLI / IDE extension.
    Transcript,
    /// The `output_path` recorded on the run row.
    Output,
}

/// Cheap fingerprint of the file(s) backing a run's log.
///
/// Deliberately does NOT run the session upsert that `get_run_log` does: the
/// point is to answer "did anything change?" without paying for a sync. Instead
/// the SOURCE transcript is stat'd directly, so a session continued outside Puppeteer
/// (Claude CLI, the IDE extension) still shows up as a changed fingerprint and
/// the caller then goes through the full `get_run_log` path, upsert included.
/// Stat'ing only the conventional log would have missed exactly that case.
#[derive(Debug, Serialize)]
pub struct RunLogRevision {
    pub source: Option<LogSource>,
    pub path: Option<String>,
    pub size: u64,
    /// Nanoseconds since the epoch. Seconds resolution is not enough — a
    /// streaming run rewrites its log many times within one second.
    pub mtime_ns: i64,
    /// Set only for mirrored sessions: the upstream transcript's own stat, so a
    /// change made outside Puppeteer invalidates the fingerprint too.
    pub transcript_size: Option<u64>,
    pub transcript_mtime_ns: Option<i64>,
}

/// `(size, mtime_ns)` for a file, or `None` when it doesn't exist.
pub(crate) fn stat_file(path: &Path) -> Option<(u64, i64)> {
    let md = fs::metadata(path).ok()?;
    if !md.is_file() {
        return None;
    }
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    Some((md.len(), mtime))
}

pub(crate) async fn fetch_run_log_row(db: &Db, run_id: &str) -> Result<RunLogRow, String> {
    use sqlx::Row;
    let row = sqlx::query(
        "SELECT r.output_path, r.engine, r.session_id, r.transcript_path, p.path as project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    let engine: Option<String> = row.get("engine");
    let codex_roots = if engine.as_deref() == Some("codex") {
        crate::commands::codex_sessions::codex_sessions_roots(db).await
    } else {
        Vec::new()
    };
    Ok(RunLogRow {
        output_path: row.get("output_path"),
        engine,
        session_id: row.get("session_id"),
        transcript_path: row.get("transcript_path"),
        project_path: row.get("project_path"),
        codex_roots,
    })
}

/// Pick the file a read should come from, in the same priority order
/// `get_run_log` uses. Unlike the old `get_run_log_path`, emptiness is checked
/// with `metadata().len()` instead of reading the whole file in — that check
/// alone used to pull ~29MB off disk just to decide which path to use.
pub(crate) fn resolve_log_source(row: &RunLogRow, run_id: &str) -> Option<(LogSource, PathBuf)> {
    let conv = crate::data_root::get().run_log(&row.project_path, run_id);
    if fs::metadata(&conv).map(|m| m.is_file() && m.len() > 0).unwrap_or(false) {
        return Some((LogSource::Conventional, conv));
    }
    if let Some(t) = resolve_transcript(row) {
        return Some((LogSource::Transcript, t));
    }
    row.output_path
        .as_ref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .map(|p| (LogSource::Output, p))
}

pub(crate) fn build_revision(row: &RunLogRow, run_id: &str) -> RunLogRevision {
    let resolved = resolve_log_source(row, run_id);
    let (source, path, size, mtime_ns) = match &resolved {
        Some((src, p)) => {
            let (size, mtime) = stat_file(p).unwrap_or((0, 0));
            (Some(*src), Some(p.to_string_lossy().into_owned()), size, mtime)
        }
        None => (None, None, 0, 0),
    };
    // Always stat the upstream transcript, even when the conventional log won
    // the resolution: it is the file that can change behind our back.
    let (transcript_size, transcript_mtime_ns) = match resolve_transcript(row) {
        Some(t) => match stat_file(&t) {
            Some((s, m)) => (Some(s), Some(m)),
            None => (None, None),
        },
        None => (None, None),
    };
    RunLogRevision {
        source,
        path,
        size,
        mtime_ns,
        transcript_size,
        transcript_mtime_ns,
    }
}

#[tauri::command]
pub async fn get_run_log_revision(
    db: State<'_, Db>,
    run_id: String,
) -> Result<RunLogRevision, String> {
    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    Ok(build_revision(&row, &run_id))
}

/// One window of log records, newest-last.
#[derive(Debug, Serialize)]
pub struct RunLogPage {
    /// Complete lines, oldest first. Never a partial record.
    pub records: Vec<String>,
    /// Byte offset the first returned record starts at. Pass it back as `before`
    /// to fetch the window immediately older than this one.
    pub cursor: u64,
    /// True when there is older content before `cursor`.
    pub has_more: bool,
    /// The run's `system` init line, when the window doesn't already start at the
    /// top of the file. The parser needs it for the model id (which drives the
    /// context-window limit) — that line lives at the very start of the log and
    /// would otherwise be invisible to a tail window.
    pub preamble: Option<String>,
    pub revision: RunLogRevision,
}

/// Read a bounded window of a run's log instead of the whole file.
///
/// `before = None` means "the newest records". To page backwards, pass the
/// previous response's `cursor`.
///
/// Note this does NOT run the session upsert `get_run_log` does. Callers page
/// through a log they already decided to read; the decision of whether upstream
/// needs re-syncing belongs to the revision check.
#[tauri::command]
pub async fn get_run_log_page(
    db: State<'_, Db>,
    run_id: String,
    before: Option<u64>,
    limit: Option<usize>,
) -> Result<RunLogPage, String> {
    const DEFAULT_LIMIT: usize = 80;
    const MAX_LIMIT: usize = 500;
    const MAX_BYTES: u64 = 4 * 1024 * 1024;

    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    let revision = build_revision(&row, &run_id);
    let Some(path) = revision.path.as_ref().map(PathBuf::from) else {
        return Ok(RunLogPage {
            records: Vec::new(),
            cursor: 0,
            has_more: false,
            preamble: None,
            revision,
        });
    };

    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let before = before.unwrap_or(revision.size);
    let (records, cursor) = read_records_backwards(&path, before, limit, MAX_BYTES)
        .map_err(|e| format!("read log: {}", e))?;
    let has_more = cursor > 0;
    let preamble = if has_more { read_preamble(&path) } else { None };

    Ok(RunLogPage {
        records,
        cursor,
        has_more,
        preamble,
        revision,
    })
}

/// One window of log records reading FORWARD from `after` (a cursor from an
/// earlier read), newest last. Backs appending as the reader scrolls down past
/// the loaded window and the "jump to an old prompt" path, which loads a fresh
/// window starting at the prompt's byte offset instead of paging from the tail.
#[tauri::command]
pub async fn get_run_log_forward(
    db: State<'_, Db>,
    run_id: String,
    after: u64,
    limit: Option<usize>,
) -> Result<RunLogPage, String> {
    const DEFAULT_LIMIT: usize = 120;
    const MAX_LIMIT: usize = 500;
    const MAX_BYTES: u64 = 4 * 1024 * 1024;

    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    let revision = build_revision(&row, &run_id);
    let Some(path) = revision.path.as_ref().map(PathBuf::from) else {
        return Ok(RunLogPage {
            records: Vec::new(),
            cursor: after,
            has_more: false,
            preamble: None,
            revision,
        });
    };

    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let (records, cursor) = read_records_forward(&path, after, limit, MAX_BYTES)
        .map_err(|e| format!("read log: {}", e))?;
    // `cursor` is the offset past the last record; anything beyond it is older
    // content still on disk. The preamble (model id) is only needed by a tail
    // window that can't see the top of the file — a forward window above it will
    // already carry `system.init`, and a mid-file jump is seeded by the caller.
    let has_more = cursor < revision.size;

    Ok(RunLogPage {
        records,
        cursor,
        has_more,
        preamble: None,
        revision,
    })
}

#[cfg(test)]
mod mirror_tests {
    use super::*;

    #[tokio::test]
    async fn the_log_reads_a_shared_transcript_only_while_its_mirror_is_on() {
        let db = crate::slack_threads::tests::memory_db().await;
        assert!(mirror_on(&db, Some("claude")).await && mirror_on(&db, Some("codex")).await);
        assert!(!mirror_on(&db, None).await && !mirror_on(&db, Some("other")).await);
        crate::commands::settings::set_setting(&db, "feature.sessions.mirror_claude", "false").await.unwrap();
        assert!(!mirror_on(&db, Some("claude")).await);
        assert!(mirror_on(&db, Some("codex")).await);
        crate::commands::settings::set_setting(&db, "feature.sessions.mirror_codex", "false").await.unwrap();
        assert!(!mirror_on(&db, Some("codex")).await);
    }
}
