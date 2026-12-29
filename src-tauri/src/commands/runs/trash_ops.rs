use super::*;

/// Delete a run and, for a session, every worker it spawned (runs whose
/// `conductor_run_id` is this run) and its side chats — each exactly like a
/// normal run delete (DB row, log, transcript, links). All-or-nothing up front:
/// refuses, deleting nothing, while the run or any of its workers and side
/// chats is still active. When `conductor` is given, the deleted runs'
/// in-memory sessions and bearer tokens are revoked too.
pub(crate) async fn delete_run_tree(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    conductor: Option<&crate::conductor::ConductorState>,
    run_id: &str,
) -> Result<DeleteOutcome, String> {
    let worker_ids = ensure_tree_idle(db, registry, run_id).await?;
    delete_runs(db, registry, conductor, &worker_ids, run_id).await
}

/// Purge a run in the Trash: [`delete_run_tree`], but only with the workers in
/// the Trash too, and with its side chats (all of them). A worker restored on
/// its own is live, so it is not deleted (nor checked for being idle): it is
/// detached and stays as a plain session.
pub(crate) async fn purge_run_tree(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    conductor: Option<&crate::conductor::ConductorState>,
    run_id: &str,
) -> Result<DeleteOutcome, String> {
    let worker_ids = ensure_idle(db, registry, run_id, PURGED_CHILDREN).await?;
    let outcome = delete_runs(db, registry, conductor, &worker_ids, run_id).await?;
    detach_workers(db, run_id).await?;
    Ok(outcome)
}

/// Purge every run of a project in the Trash, each like [`purge_run_tree`]
/// does (log, transcripts, input file, links, tombstone, conductor row). All
/// or nothing up front: refused while one of them is active. A worker of
/// another project spawned by one of them is detached.
pub(crate) async fn purge_project_runs(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    conductor: Option<&crate::conductor::ConductorState>,
    project_id: &str,
) -> Result<DeleteOutcome, String> {
    let runs: Vec<(String, String)> =
        sqlx::query_as("SELECT id, status FROM runs WHERE project_id = ? ORDER BY id")
            .bind(project_id)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    let active = {
        let reg = registry.lock().await;
        runs.iter().any(|(id, status)| status == "running" || reg.contains_key(id))
    };
    if active {
        return Err("A session of this project is still running — stop it before deleting".to_string());
    }
    let mut outcome = DeleteOutcome::default();
    for (id, _) in &runs {
        outcome.leftover_files.extend(delete_single_run(db, registry, id).await?);
        if let Some(c) = conductor {
            c.unregister_session(id);
        }
        detach_workers(db, id).await?;
        outcome.deleted_ids.push(id.clone());
    }
    outcome.deleted = outcome.deleted_ids.len() as u32;
    Ok(outcome)
}

/// Delete `worker_ids`, then `run_id`, each with [`delete_single_run`].
async fn delete_runs(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    conductor: Option<&crate::conductor::ConductorState>,
    worker_ids: &[String],
    run_id: &str,
) -> Result<DeleteOutcome, String> {
    let mut outcome = DeleteOutcome::default();
    for worker_id in worker_ids {
        outcome.leftover_files.extend(delete_single_run(db, registry, worker_id).await?);
        if let Some(c) = conductor {
            c.unregister_session(worker_id);
        }
        outcome.deleted_ids.push(worker_id.clone());
    }
    outcome.leftover_files.extend(delete_single_run(db, registry, run_id).await?);
    if let Some(c) = conductor {
        c.unregister_session(run_id);
    }
    outcome.deleted_ids.push(run_id.to_string());
    outcome.deleted = outcome.deleted_ids.len() as u32;
    Ok(outcome)
}

/// The workers left pointing at a deleted session become plain sessions: a run
/// with a `conductor_run_id` is hidden from History and its finished turns try
/// to wake that conductor.
async fn detach_workers(db: &sqlx::SqlitePool, run_id: &str) -> Result<(), String> {
    sqlx::query("UPDATE runs SET conductor_run_id = NULL WHERE conductor_run_id = ?")
        .bind(run_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Every run that goes with the session `?1`: the workers it spawned and every
/// side chat of it (any number, open or closed). A conductor's own row may point
/// at itself: not one of them.
const ALL_CHILDREN: &str = "SELECT id, status FROM runs \
     WHERE (conductor_run_id = ?1 OR side_of_run_id = ?1) AND id != ?1 ORDER BY id";

/// What a purge of the session `?1` deletes with it: its workers in the Trash
/// (trashed themselves, or with their project) and every side chat of it, in
/// the Trash or not — a side chat is never restored on its own, so none may
/// outlive its session.
const PURGED_CHILDREN: &str = "SELECT w.id, w.status FROM runs w JOIN projects p ON p.id = w.project_id \
     WHERE w.id != ?1 AND (w.side_of_run_id = ?1 \
       OR (w.conductor_run_id = ?1 AND (w.deleted_at IS NOT NULL OR p.deleted_at IS NOT NULL))) \
     ORDER BY w.id";

/// Refuse to delete a run (to the Trash or for good) while it, any worker it
/// spawned or any of its side chats is still active. All-or-nothing: the whole
/// tree is checked before anything is touched, so a refusal never leaves it
/// half deleted. Returns the worker and side chat ids.
async fn ensure_tree_idle(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
) -> Result<Vec<String>, String> {
    ensure_idle(db, registry, run_id, ALL_CHILDREN).await
}

/// [`ensure_tree_idle`] over the workers `workers` selects (`id, status`, bound
/// to the session as `?1`).
async fn ensure_idle(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    workers: &str,
) -> Result<Vec<String>, String> {
    let workers: Vec<(String, String)> = sqlx::query_as(workers)
        .bind(run_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

    // All-or-nothing: validate the session AND every worker (live handle or a
    // DB status still 'running', e.g. left stuck by a crash) before deleting
    // anything, so a refusal never leaves a half-deleted tree.
    let parent_status: Option<String> = sqlx::query_scalar("SELECT status FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let parent_status = parent_status.ok_or_else(|| "run not found".to_string())?;
    let (parent_live, worker_live) = {
        let reg = registry.lock().await;
        (
            reg.contains_key(run_id),
            workers.iter().any(|(w, _)| reg.contains_key(w)),
        )
    };
    if parent_live {
        return Err("Run is still active — cancel it before deleting".to_string());
    }
    if parent_status == "running" {
        return Err("Run is still running — cancel it before deleting".to_string());
    }
    if worker_live || workers.iter().any(|(_, status)| status == "running") {
        return Err(
            "A worker or side chat of this session is still running — cancel it before deleting".to_string(),
        );
    }
    Ok(workers.into_iter().map(|(id, _)| id).collect())
}

/// Move a run to the Trash together with every worker it spawned and every
/// side chat of it, all under one `deleted_at` (`now`), so a restore brings
/// back the same set. Only the rows are stamped: log, transcripts, links and
/// audit stay until a purge ([`delete_run_tree`]). Refused like a delete while
/// anything in the tree is active. The trashed runs leave the in-memory
/// conductor state, so their tokens stop working (a resume registers them
/// again). Returns the ids newly trashed: empty when the tree already is in
/// the Trash.
pub(crate) async fn trash_run_tree(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    conductor: Option<&crate::conductor::ConductorState>,
    run_id: &str,
    now: &str,
) -> Result<Vec<String>, String> {
    ensure_tree_idle(db, registry, run_id).await?;
    const TREE: &str = "(id = ?1 OR conductor_run_id = ?1 OR side_of_run_id = ?1) AND deleted_at IS NULL";
    let ids: Vec<String> = sqlx::query_scalar(&format!("SELECT id FROM runs WHERE {TREE}"))
        .bind(run_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    // The banner never lists a trashed run, so its "interrupted" mark could never be
    // dismissed and would keep the tree "in use" for storage cleanup forever.
    sqlx::query(&format!("UPDATE runs SET deleted_at = ?2, interrupted_pending = 0 WHERE {TREE}"))
        .bind(run_id)
        .bind(now)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    for id in &ids {
        crate::runs::warm_idle::discard(registry, id).await;
    }
    if let Some(c) = conductor {
        for id in &ids {
            c.unregister_session(id);
        }
    }
    Ok(ids)
}

/// What [`restore_run_inner`] brought back from the Trash.
#[derive(Debug, Serialize, PartialEq)]
pub struct RestoreOutcome {
    /// The run and the workers and side chats trashed together with it.
    pub run_ids: Vec<String>,
    /// The run's project was in the Trash too and is live again.
    pub project_restored: bool,
}

/// Bring a run back from the Trash with the workers and side chats trashed
/// together with it (same `deleted_at`; a worker trashed on its own earlier
/// stays there), and its project when that is in the Trash: a session is only
/// live inside a live project.
pub(crate) async fn restore_run_inner(db: &sqlx::SqlitePool, run_id: &str) -> Result<RestoreOutcome, String> {
    use sqlx::Row;
    let row = sqlx::query("SELECT project_id, deleted_at FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "run not found".to_string())?;
    let project_id: String = row.get("project_id");
    let deleted_at: Option<String> = row.get("deleted_at");
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let mut run_ids = Vec::new();
    if let Some(at) = deleted_at {
        const TREE: &str = "(id = ?1 OR ((conductor_run_id = ?1 OR side_of_run_id = ?1) AND deleted_at = ?2))";
        run_ids = sqlx::query_scalar(&format!("SELECT id FROM runs WHERE {TREE}"))
            .bind(run_id)
            .bind(&at)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query(&format!("UPDATE runs SET deleted_at = NULL WHERE {TREE}"))
            .bind(run_id)
            .bind(&at)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    let project_restored =
        sqlx::query("UPDATE projects SET deleted_at = NULL WHERE id = ? AND deleted_at IS NOT NULL")
            .bind(&project_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected()
            > 0;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(RestoreOutcome { run_ids, project_restored })
}

/// Whether a run is in the Trash: trashed itself, or inside a trashed project.
pub(crate) async fn run_in_trash(db: &sqlx::SqlitePool, run_id: &str) -> Result<bool, String> {
    sqlx::query_scalar::<_, bool>(
        "SELECT r.deleted_at IS NOT NULL OR p.deleted_at IS NOT NULL \
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "run not found".to_string())
}

/// Runs or projects went to / came back from the Trash: every window refetches
/// its lists, and a paired Controller gets fresh run and project lists (no-op
/// with Remote Control off).
pub(crate) fn notify_trash_changed(app: &AppHandle) {
    crate::commands::trash::emit_changed(app);
    if let Some(bus) = app.try_state::<crate::remote::RemoteBus>() {
        bus.publish(crate::remote::RemoteRunEvent::ListsChanged);
    }
}

/// Drop the Remote Control audit entries of deleted runs.
pub(crate) async fn prune_run_audit(db: &sqlx::SqlitePool, run_ids: &[String]) {
    for id in run_ids {
        if let Err(error) = crate::remote::audit::delete_for_run(db, id).await {
            tracing::warn!(event = "run_audit_prune_failed", run_id = %id, %error);
        }
    }
}

/// Result of [`delete_run_tree`].
#[derive(Debug, Default)]
pub(crate) struct DeleteOutcome {
    /// Runs deleted (the session plus its workers).
    pub deleted: u32,
    /// Their ids.
    pub deleted_ids: Vec<String>,
    /// Engine transcript paths that could not be removed from disk.
    pub leftover_files: Vec<String>,
}

/// [`delete_run_tree`] without in-memory token revocation (tests and callers
/// without app state).
#[cfg(test)]
pub(crate) async fn delete_run_inner(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
) -> Result<(), String> {
    delete_run_tree(db, registry, None, run_id).await.map(|_| ())
}

/// Core logic for deleting a single run. Removes the DB row and its linked rows,
/// the per-run log file, every engine transcript of the session (and of every
/// earlier session of its chain), and cached
/// input markdown when no sibling run still references it. Empty task folder is
/// removed. Usage rows are kept for statistics. Refuses to delete runs currently
/// in the registry. Returns the transcript paths that could not be removed.
async fn delete_single_run(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
) -> Result<Vec<String>, String> {
    use sqlx::Row;

    crate::runs::warm_idle::discard(registry, run_id).await;
    {
        let reg = registry.lock().await;
        if reg.contains_key(run_id) {
            return Err("Run is still active — cancel it before deleting".to_string());
        }
    }

    let row = sqlx::query(
        "SELECT r.status, r.input_path, r.project_id, r.session_id, r.engine, r.transcript_path, r.session_cwd, p.path as project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let status: String = row.get("status");
    if status == "running" {
        return Err("Run is still running — cancel it before deleting".to_string());
    }
    let input_path: Option<String> = row.get("input_path");
    let project_path: String = row.get("project_path");
    let project_id: String = row.get("project_id");
    let session_id: Option<String> = row.get("session_id");
    let engine: String = row.get("engine");
    let transcript_path: Option<String> = row.get("transcript_path");
    let session_cwd: Option<String> = row.get("session_cwd");
    // A fork not started yet copies this session at its first resume
    // (runs::fork): the transcript stays for it.
    let fork_waiting: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runs WHERE forked_from_run_id = ? AND session_id IS NULL)",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    // No Claude sync between the DELETE below and the tombstones: it would import
    // a session of the card as a new one.
    let walks = crate::commands::session_continuation::purge_guard().await;
    // A card the CLI continued in several files stands for all of them; read
    // before the DELETE below drops its chain.
    let cwd = session_cwd.as_deref().unwrap_or(&project_path);
    let chain = crate::commands::chain_purge::collect(
        db, run_id, &project_id, &engine, session_id.as_deref(), transcript_path.as_deref(), cwd,
    )
    .await?;

    // One transaction: a run never goes without its tombstones (a sync would import its
    // session again). Only `tx` inside it, never the pool.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM runs WHERE id = ?")
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    // Every top-level run owns a conductor session row (events cascade). Drop it
    // so a deleted run is not re-registered on every startup.
    sqlx::query("DELETE FROM conductor_sessions WHERE id = ?")
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    // Tombstone the session so the reconcile/watcher can't re-import it from the
    // still-present shared transcript on the next launch. Only session runs are
    // mirrored, so only they can come back — but recording any run with a
    // session_id is harmless and future-proof.
    if let Some(sid) = session_id.as_deref() {
        sqlx::query(
            "INSERT OR IGNORE INTO deleted_sessions (project_id, session_id, engine, deleted_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&project_id)
        .bind(sid)
        .bind(&engine)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }
    // Slack threads linked to this session (no FK to runs in this DB) and its note
    // links: in the transaction, so a failed clean-up keeps the run instead of
    // leaving links to a run that no longer exists.
    crate::slack_threads::run_links::delete_for_run(&mut *tx, run_id)
        .await
        .map_err(|e| e.to_string())?;
    crate::item_links::delete_for_run(&mut tx, run_id).await.map_err(|e| e.to_string())?;

    // Usage rows are an independent ledger: keep them, just flag that their
    // originating run no longer exists (so the UI can't link back to it).
    sqlx::query("UPDATE run_usage SET deleted_run = 1 WHERE run_id = ?")
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    chain.tombstone(&mut tx, &project_id).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    drop(walks);

    crate::runs::model_usage::clear_baseline(db, run_id).await;

    let root = crate::data_root::get();
    let _ = fs::remove_file(root.run_log(&project_path, run_id));
    let _ = fs::remove_dir_all(root.run_dir(&project_path, run_id));
    crate::commands::paste_as_file::remove_for_run(run_id);
    crate::runs::mcp_blocked::forget_skipped(run_id);
    codex_plan_mode::forget(run_id);

    // Also delete every engine transcript of the session — in every Claude /
    // Codex account store (a switched account holds its own copy) plus subagent data —
    // so the session can't be re-mirrored back into history and disappears from
    // the CLI/VS Code resume list too. The tombstone above still guards the
    // window in case a file can't be removed; those are reported to the caller.
    let mut leftover = Vec::new();
    if let Some(sid) = session_id.as_deref().filter(|_| !fork_waiting) {
        let claude_dirs = if engine == "claude" {
            crate::commands::sessions::claude_sessions_dirs(db, cwd).await
        } else {
            Vec::new()
        };
        let codex_roots = if engine == "codex" {
            crate::commands::codex_sessions::codex_sessions_roots(db).await
        } else {
            Vec::new()
        };
        // Threads forked from this one that are sessions of their own stay.
        let other_threads: std::collections::HashSet<String> = if engine == "codex" {
            sqlx::query_scalar("SELECT session_id FROM runs WHERE engine = 'codex' AND session_id IS NOT NULL")
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .collect()
        } else {
            Default::default()
        };
        let mut targets = engine_transcript_targets(
            &engine,
            sid,
            transcript_path.as_deref(),
            &claude_dirs,
            &codex_roots,
            &other_threads,
        );
        for (link, path) in chain.links() {
            targets.extend(engine_transcript_targets(&engine, link, path, &claude_dirs, &codex_roots, &other_threads));
        }
        leftover = remove_paths(&targets);
    }

    if let Some(path) = input_path.as_deref() {
        let still_referenced: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE input_path = ? OR output_path = ?")
                .bind(path)
                .bind(path)
                .fetch_one(db)
                .await
                .map_err(|e| e.to_string())?;
        if still_referenced == 0 {
            let file = Path::new(path);
            let _ = fs::remove_file(file);
            if let Some(parent) = file.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
    }

    Ok(leftover)
}

/// Session ids come from the CLI but are joined into paths that are removed
/// recursively, so anything other than a plain id is refused.
pub(crate) fn is_plain_session_id(sid: &str) -> bool {
    !sid.is_empty()
        && sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Everything on disk holding a session's engine transcript. Claude: the cached
/// `transcript_path`, plus `<sid>.jsonl` and the `<sid>/` folder (subagent
/// transcripts, tool results) in every account store in `claude_dirs`. Codex:
/// the cached path plus the thread's rollout and its subagent/fork rollouts in
/// every store in `codex_roots`, but not those of `other_threads` (a fork that
/// is a session of its own).
fn engine_transcript_targets(
    engine: &str,
    session_id: &str,
    transcript_path: Option<&str>,
    claude_dirs: &[PathBuf],
    codex_roots: &[PathBuf],
    other_threads: &std::collections::HashSet<String>,
) -> Vec<PathBuf> {
    let mut targets: Vec<PathBuf> = transcript_path.map(PathBuf::from).into_iter().collect();
    if !is_plain_session_id(session_id) {
        return targets;
    }
    match engine {
        "claude" => {
            for dir in claude_dirs {
                targets.push(dir.join(format!("{session_id}.jsonl")));
                targets.push(dir.join(session_id));
            }
        }
        "codex" => {
            for root in codex_roots {
                targets.extend(crate::commands::codex_sessions::codex_thread_files(
                    root,
                    session_id,
                    other_threads,
                ));
            }
        }
        _ => {}
    }
    targets.sort();
    targets.dedup();
    targets
}

/// Remove each path (file or directory tree) that exists, returning the ones
/// that could not be removed.
fn remove_paths(paths: &[PathBuf]) -> Vec<String> {
    let mut failed = Vec::new();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };
        let res = if meta.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        if res.is_err() {
            failed.push(path.to_string_lossy().into_owned());
        }
    }
    failed
}

/// Move a run (and its workers) to the Trash ([`trash_run_tree`]). Running
/// runs are refused — stop first. Returns the ids moved to the Trash.
#[tauri::command]
pub async fn trash_run(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
) -> Result<Vec<String>, String> {
    let conductor = app.try_state::<crate::conductor::ConductorState>();
    let now = chrono::Utc::now().to_rfc3339();
    let ids = trash_run_tree(
        db.inner(),
        registry.inner(),
        conductor.as_ref().map(|c| c.inner()),
        &run_id,
        &now,
    )
    .await?;
    if !ids.is_empty() {
        notify_trash_changed(&app);
    }
    Ok(ids)
}

/// Bring a run back from the Trash ([`restore_run_inner`]).
#[tauri::command]
pub async fn restore_run(app: AppHandle, db: State<'_, Db>, run_id: String) -> Result<RestoreOutcome, String> {
    let outcome = restore_run_inner(db.inner(), &run_id).await?;
    notify_trash_changed(&app);
    Ok(outcome)
}

/// Delete a run in the Trash for good, together with everything belonging to
/// it (see [`delete_single_run`]). A run outside the Trash is refused, so one
/// stray call cannot wipe a live session. Running runs are refused — cancel
/// first. Returns the transcript paths that could not be removed, so the UI can
/// warn about them.
#[tauri::command]
pub async fn purge_run(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
) -> Result<Vec<String>, String> {
    if !run_in_trash(db.inner(), &run_id).await? {
        return Err("Run is not in the Trash — move it there first".to_string());
    }
    let conductor = app.try_state::<crate::conductor::ConductorState>();
    let outcome = purge_run_tree(
        db.inner(),
        registry.inner(),
        conductor.as_ref().map(|c| c.inner()),
        &run_id,
    )
    .await?;
    prune_run_audit(db.inner(), &outcome.deleted_ids).await;
    crate::slack_threads::emit_all_changed(&app);
    crate::item_links::emit_changed(&app, None);
    crate::commands::trash::emit_changed(&app);
    Ok(outcome.leftover_files)
}

/// Move every run of a project to the Trash, under one shared `deleted_at`,
/// keeping running, pinned, protected and archived runs with their whole tree
/// (`run_keep`). The bulk keep rule's tests run through it.
#[cfg(test)]
pub(crate) async fn trash_all_runs_inner(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    conductor: Option<&crate::conductor::ConductorState>,
    project_id: &str,
) -> Result<u32, String> {
    let ids: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM runs r WHERE r.project_id = ? AND r.deleted_at IS NULL AND {} IS NULL",
        crate::commands::run_keep::keep_reason_sql("r")
    ))
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let now = chrono::Utc::now().to_rfc3339();
    let mut trashed = 0u32;
    for id in &ids {
        // A tree with an active worker is skipped, like the old bulk delete; a
        // worker already trashed with its session adds nothing.
        if let Ok(done) = trash_run_tree(db, registry, conductor, id, &now).await {
            trashed += done.len() as u32;
        }
    }
    Ok(trashed)
}

#[cfg(test)]
mod transcript_purge_tests {
    use super::{engine_transcript_targets, remove_paths};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn claude_purge_covers_every_account_and_subagent_folder() {
        let root = std::env::temp_dir().join(format!("puppeteer_purge_{}", std::process::id()));
        let global = root.join("global").join("projects").join("-proj");
        let account = root.join("acct").join("projects").join("-proj");
        for dir in [&global, &account] {
            fs::create_dir_all(dir.join("sid-1").join("subagents")).unwrap();
            fs::write(dir.join("sid-1.jsonl"), "{}").unwrap();
            fs::write(dir.join("sid-1").join("subagents").join("a.jsonl"), "{}").unwrap();
            fs::write(dir.join("other.jsonl"), "{}").unwrap();
        }

        let targets = engine_transcript_targets(
            "claude",
            "sid-1",
            None,
            &[global.clone(), account.clone()],
            &[],
            &Default::default(),
        );
        assert!(remove_paths(&targets).is_empty());
        for dir in [&global, &account] {
            assert!(!dir.join("sid-1.jsonl").exists());
            assert!(!dir.join("sid-1").exists());
            // Another session in the same store is untouched.
            assert!(dir.join("other.jsonl").exists());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unsafe_session_id_only_targets_cached_path() {
        let dirs = [PathBuf::from("/tmp/x")];
        let targets =
            engine_transcript_targets("claude", "../..", Some("/tmp/x/t.jsonl"), &dirs, &[], &Default::default());
        assert_eq!(targets, vec![PathBuf::from("/tmp/x/t.jsonl")]);
        assert!(engine_transcript_targets("claude", "", None, &dirs, &[], &Default::default()).is_empty());
    }
}

#[cfg(test)]
#[path = "trash_ops_tests.rs"]
mod trash_tests;
