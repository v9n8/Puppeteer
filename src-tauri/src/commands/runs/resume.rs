use super::*;
use crate::procs::HideConsole;
use crate::runs::warm_idle::Adopt;
use tauri::Emitter;

/// [`resume_run`] with control over whether the resume counts as user activity.
/// The Conductor passes `stamp_activity = false` when it resumes a worker or
/// wakes itself, so agent-driven turns don't reorder History.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn resume_run_with(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    permission_mode_override: Option<String>,
    model_override: Option<String>,
    effort_override: Option<String>,
    style_override: Option<String>,
    override_budget: Option<bool>,
    stamp_activity: bool,
) -> Result<(), String> {
    use sqlx::Row;
    let command_at = std::time::Instant::now();
    // Before the claim, which would close it. Dropped on any error: closed.
    let warm = crate::runs::warm_idle::lease(&registry, &run_id).await;
    let claim = crate::runs::claim::take(&registry, &run_id).await?;
    crate::runs::mirrored_guard::refuse(db.inner(), &run_id).await?;

    let row = sqlx::query(
        "SELECT r.engine, r.status, r.session_id, r.transcript_path, r.project_id, r.claude_account_id, r.codex_account_id,
                r.worktree_path, r.session_cwd, r.style, r.model, r.effort, r.role, r.unattended, r.side_of_run_id, p.path as project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(&run_id)
    .fetch_one(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    let engine: String = row.get("engine");
    let status: String = row.get("status");
    let session_id: Option<String> = row.get("session_id");
    let transcript_path: Option<String> = row.get("transcript_path");
    let project_id: String = row.get("project_id");
    let claude_account_id: Option<String> = row.get("claude_account_id");
    let codex_account_id: Option<String> = row.get("codex_account_id");
    let project_path: String = row.get("project_path");
    let worktree_path: Option<String> = row.get("worktree_path");
    let session_cwd: Option<String> = row.get("session_cwd");
    let previous_style: Option<String> = row.get("style");
    let previous_model: Option<String> = row.get("model");
    let previous_effort: Option<String> = row.get("effort");
    let is_worker = row.get::<Option<String>, _>("role").as_deref() == Some("worker");
    let unattended = row.get::<i64, _>("unattended") != 0;
    let side_chat = row.get::<Option<String>, _>("side_of_run_id").is_some();
    // Before anything else is checked or written: a coded error rather than a raw OS one.
    super::preflight::check_project_ready(db.inner(), &project_id).await?;

    // Before any write or profile directory: the session's model must be one
    // its account discovered (the same account the resolution below picks).
    let pick = if engine == "codex" { codex_account_id.as_deref() } else { claude_account_id.as_deref() };
    // Its own model, no longer eligible, is replaced rather than refused (run-log note below).
    let (session_model, model_replaced) = match is_worker || (engine != "claude" && engine != "codex") {
        true => (None, None),
        false => {
            let (model, replaced) = super::session_selection::checked_resume_model(db.inner(), &engine, &project_id, pick,
                model_override.as_deref(), previous_model.as_deref()).await?;
            (Some(model), replaced)
        }
    };

    // Resume uses the run-level account, else (NULL = "Default" in the UI) the
    // project → default account — the same profile a fresh start would pick and
    // the one the UI names. Only with no managed account at all does it stay on
    // the global `~/.claude`. The transcript is mirrored into that profile below,
    // so switching profiles keeps the conversation. Errors if the assigned
    // account was deleted.
    let claude_account = if engine == "claude" {
        effective_run_claude_account(db.inner(), &project_id, claude_account_id.as_deref())
            .await?
    } else {
        None
    };
    // Codex resolves the same way (project → default when the run has no
    // pick); the rollout is mirrored into that home below. Errors if the
    // assigned account was deleted.
    let codex_account = if engine == "codex" {
        run_codex_account(db.inner(), Some(&project_id), codex_account_id.as_deref()).await?
    } else {
        None
    };
    // Not registered yet: the claim keeps a delete of the account off until it is.
    claim.set_accounts(claude_account.as_ref().map(|a| a.id.as_str()), codex_account.as_ref().map(|a| a.id.as_str()));

    // Same budget guardrail as start_run — resuming a finished run starts a new
    // turn and consumes tokens, so it must be gated too. Checked against the
    // account the resume will actually run under.
    crate::commands::stats::enforce_budget(
        db.inner(),
        &engine,
        claude_account
            .as_ref()
            .map(|a| a.id.as_str())
            .or(codex_account.as_ref().map(|a| a.id.as_str())),
        override_budget.unwrap_or(false),
    )
    .await?;

    if engine != "claude" && engine != "codex" {
        return Err("Only Claude and Codex runs can be resumed".to_string());
    }
    if status == "running" {
        crate::runs::stale_running::repair(db.inner(), &registry, &run_id, app.try_state::<crate::remote::RemoteBus>().as_deref()).await?;
    }
    // A fork (runs::fork) has no session of its own before its first resume:
    // this resume copies its source's, named by the log's pending fork record.
    let last_records = read_records_backwards(
        &crate::data_root::get().run_log(&project_path, &run_id),
        u64::MAX,
        200,
        4 << 20,
    )
    .map(|(records, _)| records)
    .unwrap_or_default();
    let fork = crate::runs::fork::pending(&last_records);
    let (session_id, transcript_path) = crate::runs::rewind_fork::resume_source(session_id, transcript_path, fork.as_ref());
    if session_id.is_none() && fork.is_none() {
        return Err("This run has no captured session id — cannot resume".to_string());
    }

    // A resumed top-level run is (or becomes) a conductor: re-inject its
    // `conductor` MCP server on BOTH engines. The framing is sent again too: on
    // Claude inside the session's recorded append (runs::claude_prompt), on
    // Codex as developer instructions plus, for a resumed thread, a one-time
    // seed. Workers get None.
    let cst = app.try_state::<crate::conductor::ConductorState>();
    let crate::conductor::commands::ResumeFraming {
        launch: conductor_launch,
        framing,
        seeded: framing_seeded,
    } = crate::conductor::commands::resume_framing(db.inner(), cst.as_ref().map(|c| c.inner()), &run_id)
        .await?;

    // Load engine settings (path, extra_args, default permission mode).
    let settings_rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db.inner())
        .await
        .map_err(|e| e.to_string())?;

    let mut claude_path = "claude".to_string();
    let mut codex_path = "codex".to_string();
    let mut node_path = "node".to_string();
    let mut sidecar_path = String::new();
    let mut codex_sidecar_path = String::new();
    let mut claude_model = String::new();
    let mut claude_fallback_model: Option<String> = None;
    let mut codex_model = String::new();
    let mut default_permission_mode = "default".to_string();
    let mut default_effort = String::new();
    for row in &settings_rows {
        let key: String = row.get("key");
        let value: String = row.get("value");
        match key.as_str() {
            "claude_path" => claude_path = value,
            "codex_path" => codex_path = value,
            "node_path" => node_path = value,
            "sidecar_path" => sidecar_path = value,
            "codex_sidecar_path" => codex_sidecar_path = value,
            "claude_model" => claude_model = value,
            "claude_fallback_model" => claude_fallback_model = Some(value),
            "codex_model" => codex_model = value,
            "default_permission_mode" => default_permission_mode = value,
            "default_effort" => default_effort = value,
            _ => {}
        }
    }

    // A resume keeps the run's own model and effort unless it picks others; the
    // project's defaults (UX-19), then the global ones, only fill what it lacks.
    let project_defaults = crate::commands::session_defaults::load(db.inner(), &project_id).await;
    let engine_default_model = if engine == "codex" {
        codex_model
    } else {
        claude_model
    };
    let model = session_model.or_else(|| resolve_model_for_engine(
        &engine,
        model_override.clone(),
        fallback_model(
            &engine,
            previous_model.as_deref(),
            project_defaults.model_for(&engine),
            engine_default_model,
        ),
    ));
    let (model, model_moved) = crate::runs::routing::runtime_guard::for_worker(db.inner(), &run_id, &project_id, &engine, is_worker, model, previous_model.as_deref()).await;
    crate::model_policy::ensure_allowed(db.inner(), &project_id, &engine, model.as_deref(), previous_model.as_deref(), model_override.as_deref()).await?;
    let effort = resolve_effort(
        effort_override,
        fallback_effort(previous_effort.as_deref(), project_defaults.effort.as_deref(), &default_effort),
    );
    let (effort, effort_clamped) = crate::runs::effort_levels::clamp_for_run(db.inner(), &run_id, &engine, model.as_deref(), effort).await;
    // The run keeps its style unless the resume picks another (response_styles).
    let style = crate::commands::response_styles::resolve_run_style(
        db.inner(),
        &project_id,
        style_override.as_deref(),
        previous_style.as_deref(),
    )
    .await;
    let style_block = crate::commands::response_styles::resolved_block(style.as_ref());

    let permission_mode = resolve_permission_mode(
        permission_mode_override.as_deref(),
        project_defaults.permission_mode.as_deref(),
        &default_permission_mode,
    );
    crate::runs::auto_send::note_launch(&run_id, &permission_mode);
    if let (Some(cst), Some(_)) = (&cst, &conductor_launch) {
        crate::conductor::launch_mode::remember(db.inner(), cst.inner(), &run_id, &permission_mode).await;
    }

    // A worker resumes in its worktree (restored if the startup sweep removed
    // it), a session started elsewhere in its own folder: Claude finds the
    // transcript by that folder.
    let cwd = crate::commands::session_scope::run_cwd(&project_path, worktree_path, session_cwd, &run_id).await?;
    let secret = crate::secret_paths::SecretPaths::for_app(&app);
    let (trust, trust_note) = crate::runs::project_trust::for_resume(db.inner(), &secret, &run_id, &project_id, std::path::Path::new(&cwd), &engine).await;
    let note_claim = crate::runs::project_trust::NoteClaim::new(&run_id, trust_note.is_some());
    let runs_dir = crate::data_root::get().runs_dir(&project_path);
    fs::create_dir_all(&runs_dir).map_err(|e| e.to_string())?;
    let log_path = runs_dir.join(format!("{}.log", run_id));

    // The CLI transcript behind `session_id` can be gone (e.g. the Stats screen's
    // storage cleanup wiped ~/.claude/projects or ~/.codex/sessions). Resuming a
    // missing session hard-fails in the CLI ("No conversation found"), so start a
    // fresh session in the same run instead; the earlier context is lost.
    // `path_too_long`: the CLI cut this path's folder name and the account has no such folder,
    // so nothing was copied.
    let (transcript_available, mirrored_transcript, path_too_long) = match session_id.as_deref() {
        None => (false, None, false),
        Some(sid) if engine == "codex" => {
            let rollout = mirror_codex_rollout_for_account(
                db.inner(),
                sid,
                transcript_path.as_deref(),
                codex_account.as_ref().map(|a| a.home_dir.as_str()),
            )
            .await?;
            (rollout.is_some(), rollout, false)
        }
        Some(sid) => {
            let mirror = mirror_claude_transcript(
                db.inner(),
                &cwd,
                sid,
                transcript_path.as_deref(),
                claude_account.as_ref().map(|a| a.config_dir.as_str()),
            )
            .await?;
            (mirror.path.is_some(), mirror.path, mirror.too_long)
        }
    };
    // A Rewind (runs::rewind) left the engine a cut to apply at this resume: go
    // on from an earlier point of the session, or start a new one. A fork's
    // record already accounts for any cut in the part it copied.
    // A fresh-start Rewind recorded after a pending fork still applies (RT-10).
    let mut rewind = crate::runs::rewind::pending(&last_records)
        .filter(|cut| fork.is_none() || (cut.fresh && crate::runs::fork::rewound_after(&last_records)))
        .filter(|cut| cut.fresh || (cut.session_id.is_some() && cut.session_id == session_id));
    // Claude cannot go on from an entry its transcript no longer has: start a
    // new session rather than fail every resume.
    if let Some(cut) = rewind.as_mut().filter(|cut| engine == "claude" && !cut.fresh) {
        let at = cut.resume_at.clone().unwrap_or_default();
        // The whole transcript is read and scanned on the blocking pool: a session of
        // tens of MB would otherwise stall the async worker. A failed task counts as
        // not found, as a failed read does.
        let found = match mirrored_transcript.clone() {
            Some(p) => tokio::task::spawn_blocking(move || {
                fs::read(&p).ok().is_some_and(|t| crate::runs::fork::resumable_at(&t, &at))
            })
            .await
            .unwrap_or(false),
            None => false,
        };
        cut.fresh = !found;
    }
    let rewound_to_start = rewind.as_ref().is_some_and(|cut| cut.fresh);
    // A fork copies the source session up to its last kept entry (Claude) or
    // turn count (Codex); without one the fork starts a new session, the source
    // is never resumed in place.
    // Read on the blocking pool for the same reason as the rewind check above.
    let fork_transcript = match mirrored_transcript.clone().filter(|_| fork.is_some() && transcript_available && engine == "claude") {
        Some(p) => tokio::task::spawn_blocking(move || fs::read(&p).ok()).await.unwrap_or(None),
        None => None,
    };
    let fork_env = fork
        .as_ref()
        .filter(|_| transcript_available)
        .and_then(|f| crate::runs::fork::resume_env(&engine, f, fork_transcript.as_deref()));
    let forking = fork_env.is_some();
    let resume_session = transcript_available && !rewound_to_start && (fork.is_none() || forking);
    // The resumed CLI appends to the copy inside the resolved profile; point the
    // run at it so transcript readers follow the live file, not the old one. A
    // fork goes on in a new file, which the engine names at its start.
    if let Some(path) = mirrored_transcript
        .as_ref()
        .filter(|_| fork.is_none())
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| transcript_path.as_deref() != Some(p.as_str()))
    {
        let _ = sqlx::query(
            "UPDATE runs SET transcript_path = ?, transcript_synced_size = NULL WHERE id = ?",
        )
        .bind(&path)
        .bind(&run_id)
        .execute(db.inner())
        .await;
    }

    // Before marking it running: a missing binary leaves the run as it was.
    let codex = if engine == "codex" {
        Some(crate::runs::codex_bin::resolve_codex(&codex_path).await?)
    } else {
        None
    };

    let claude_bin = if engine == "claude" {
        crate::runs::claude_bin::sdk_override(&claude_path, std::path::Path::new(&cwd))?
    } else {
        None
    };

    // Mark running; finished_at cleared so the UI reflects the active state.
    // Resuming is the clearest signal of "I'm working on this one again", so it
    // also stamps last_activity_at and floats the session to the top of History.
    // A fresh fallback session also drops the stale transcript pointer.
    // An agent-driven resume (stamp_activity = false) instead pins
    // last_activity_at to the run's current sort key — the old row values, since
    // SQLite evaluates SET expressions against them — so overwriting started_at /
    // finished_at here can't move it either.
    let started_at = chrono::Utc::now().to_rfc3339();
    let activity = if stamp_activity {
        "?"
    } else {
        "COALESCE(last_activity_at, finished_at, started_at, created_at, ?)"
    };
    let mark_running = if resume_session {
        format!(
            "UPDATE runs SET status = 'running', end_reason = NULL, interrupted_pending = 0, model = ?, effort = ?, style = ?, started_at = ?, finished_at = NULL, last_activity_at = {activity} WHERE id = ? AND status != 'running'"
        )
    } else {
        format!(
            "UPDATE runs SET status = 'running', end_reason = NULL, interrupted_pending = 0, model = ?, effort = ?, style = ?, started_at = ?, finished_at = NULL, last_activity_at = {activity}, \
             transcript_path = NULL, transcript_synced_size = NULL, framing_seeded = 0 WHERE id = ? AND status != 'running'"
        )
    };
    // Stopped before the mark: the Stop's `cancelled` stands, nothing spawns.
    if claim.cancelled() {
        return Ok(());
    }
    let marked = sqlx::query(&mark_running)
        .bind(&model)
        .bind(&effort)
        .bind(style.as_ref().map(|s| s.key.as_str()))
        .bind(&started_at)
        .bind(&started_at)
        .bind(&run_id)
        .execute(db.inner())
        .await;
    crate::runs::claim::won(marked)?;
    let _armed = crate::runs::start_failed::arm(&app, &db, &registry, &run_id, None, claim);
    if stamp_activity {
        crate::commands::run_archive::unarchive_on_activity(db.inner(), &run_id).await;
    }

    // Same refusal as a start, before anything is spawned; the armed claim is released on `?`.
    let git_bash = if engine == "claude" { crate::runs::git_bash::preflight_here()? } else { None };
    let (node_bin, sidecar_script) = if engine == "codex" {
        resolve_codex_sidecar(&app, &node_path, &codex_sidecar_path)?
    } else {
        resolve_sidecar(&app, &node_path, &sidecar_path)?
    };
    // Claude's MCP map and append, read once: for the warm check and the spawn.
    let claude_mcp = if engine == "claude" {
        let (mcp, _skipped) = assemble_run_mcp(
            &app,
            db.inner(),
            "claude",
            &node_bin,
            &project_id,
            &project_path,
            &run_id,
            conductor_launch.is_some(),
            &permission_mode,
            claude_account.as_ref().map(|a| a.id.as_str()),
            // Read here, before the hook's list (`server_protection::apply` below):
            // a server turned on in between is asked for and refused, never let through.
            None,
        )
        .await?;
        Some(mcp)
    } else {
        None
    };
    let claude_env = if engine == "claude" {
        crate::runs::claude_prompt::resume_env(
            db.inner(),
            &run_id,
            &project_id,
            resume_session,
            framing.as_deref(),
            previous_style.as_deref(),
            style.as_ref(),
        )
        .await
    } else {
        Vec::new()
    };
    // QĐ-11: a session a schedule or Remote Control started is not kept warm,
    // whichever turn continues it.
    let eligible = crate::runs::precompact::is_interactive(is_worker.then_some("worker"), unattended);
    // Codex is never parked: no files to look at.
    let context = if engine == "claude" {
        let account_dir = claude_account.as_ref().map(|a| a.config_dir.as_str());
        crate::runs::warm_context::context_for_key(db.inner(), eligible, &cwd, account_dir).await
    } else {
        None
    };
    let warm_key = crate::runs::warm_idle::WarmKey {
        eligible,
        claude_account: claude_account.as_ref().map(|a| a.id.clone()),
        model: model.clone(),
        effort: effort.clone(),
        sdk_mode: sdk_permission_mode(&permission_mode).to_string(),
        cwd: cwd.clone(),
        mcp: claude_mcp.as_ref().map_or(0, crate::runs::warm_idle::hash_json),
        spawn_env: 0,
        context,
        reseed: claude_env.iter().any(|(k, _)| *k == crate::runs::claude_prompt::SEED_STYLE_ENV),
    };
    // After the warm key: the side chat's guidance rides each spawn's first
    // prompt and never forces a respawn (a parked side chat process holds it).
    let claude_env = crate::runs::side_chat_prompt::with_seed(claude_env, crate::runs::claude_prompt::SEED_STYLE_ENV, side_chat && engine == "claude");
    // Settled once, so the warm probe and the spawn hand over the same value.
    let claude_fallback_model = if engine == "claude" {
        crate::runs::claude_fallback::allowed(db.inner(), &project_id, claude_fallback_model).await
    } else {
        claude_fallback_model
    };
    // The warm process of the session's last turn takes this resume when it
    // was spawned the way this resume would spawn it (`warm_idle`). Decided
    // before the broker is wired: its guards are per run id, so wiring new
    // ones would cut the warm process off.
    if let Some(lease) = warm {
        let account = claude_account.as_ref().map(|a| a.id.as_str());
        let spawn_env = warm_spawn_env(db.inner(), &project_id, account, claude_fallback_model.as_deref(), claude_bin.as_deref(), trust, side_chat).await;
        let key = crate::runs::warm_idle::WarmKey { spawn_env, ..warm_key.clone() };
        let resumable = resume_session && fork.is_none() && rewind.is_none();
        match crate::runs::warm_idle::try_adopt(&registry, lease, &key, resumable).await {
            Adopt::Adopted(generation) => {
                tracing::info!(event = "warm_resume", run_id = %run_id, ms = command_at.elapsed().as_millis() as u64);
                let _ = app.emit(
                    "run:activated",
                    serde_json::json!({ "run_id": run_id, "project_id": project_id, "generation": generation }),
                );
                return Ok(());
            }
            Adopt::Cancelled => return crate::runs::launch_cancel::settle(db.inner(), &run_id).await,
            Adopt::Respawn => {}
        }
    }
    let mut cmd = Command::new(&node_bin);
    cmd.hide_console();
    cmd.current_dir(&cwd).arg(&sidecar_script);
    // The sidecar resumes this session/thread on its first prompt; never one
    // inherited from the app's own env.
    crate::runs::resume_env::apply(&mut cmd, session_id.as_deref().filter(|_| resume_session));
    if resume_session && session_id.is_some() {
        // A fork: the session is copied and the fork goes on in the copy.
        for (key, value) in fork_env.iter().flatten() {
            cmd.env(key, value);
        }
        match rewind.as_ref() {
            Some(cut) if engine == "codex" && cut.drop_turns > 0 => {
                cmd.env("PUPPETEER_ROLLBACK_TURNS", cut.drop_turns.to_string());
            }
            Some(crate::runs::rewind::EngineCut { resume_at: Some(at), .. }) if engine == "claude" => {
                cmd.env("PUPPETEER_RESUME_AT", at);
            }
            _ => {}
        }
    }
    augment_command_path(&mut cmd);
    apply_mcp_tool_timeout(&mut cmd);
    // Wire the broker + shims for both Claude and Codex resumes so resumed
    // sessions get the same per-project credential treatment as fresh runs.
    let (broker, ssh_access) = wire_broker(
        &app,
        db.inner(),
        &mut cmd,
        &run_id,
        &project_id,
        &cwd,
        &permission_mode,
        crate::runs::server_protection::ProtectedServers::for_engine(&engine),
    )
    .await?;
    let broker_run: Option<BrokerRunGuard> = Some(broker);
    let mcp_server_count;
    let mut subagent_note = None;
    let compact_note;
    if let Some(codex) = &codex {
        codex_plan_mode::spawn_env(&mut cmd, &app, db.inner(), &run_id, &permission_mode, true).await;
        cmd.env("PUPPETEER_CODEX_KEEP_OPEN", "1");
        codex.apply_env(&mut cmd);
        apply_codex_home(&mut cmd, codex_account.as_ref().map(|a| a.home_dir.as_str()));
        if let Some(m) = &model {
            cmd.env("PUPPETEER_CODEX_MODEL", m);
        }
        if let Some(e) = &effort {
            cmd.env("PUPPETEER_CODEX_EFFORT", e);
        }
        compact_note = crate::runs::codex_turn_env::apply(db.inner(), &mut cmd, &project_id, is_worker, false).await;
        // Re-inject the project's MCP servers on resume: a resumed run spawns a
        // FRESH sidecar/query whose first prompt arrives via send_user_message
        // WITHOUT options, so (unlike start_run) MCP would otherwise be lost.
        let (codex_mcp, _skipped) = assemble_run_mcp(
            &app,
            db.inner(),
            "codex",
            &node_bin,
            &project_id,
            &project_path,
            &run_id,
            conductor_launch.is_some(),
            &permission_mode,
            claude_account.as_ref().map(|a| a.id.as_str()),
            None,
        )
        .await?;
        mcp_server_count = server_count(&codex_mcp);
        if !codex_mcp.is_null() {
            cmd.env("PUPPETEER_CODEX_MCP", codex_mcp.to_string());
        }
        // Developer instructions on thread/resume / thread/fork too: codex puts
        // them in the context at a compact, which would drop them otherwise.
        for (k, v) in crate::runs::prompt_blocks::codex_env(db.inner(), &project_id, &run_id, !resume_session, framing.as_deref(), style_block.as_deref()).await {
            cmd.env(k, v);
        }
        // Until that compact, a resumed thread never started with this framing
        // (e.g. a legacy plain session) is seeded ONCE by prepending it to the
        // next turn's prompt. The sidecar reports `_puppeteer_framing_seeded`,
        // which sets runs.framing_seeded so later resumes don't repeat it.
        let resume_seed = if resume_session {
            if let Some(seed) = crate::conductor::codex_resume_seed(framing.as_deref(), framing_seeded) {
                cmd.env("PUPPETEER_CODEX_SEED_FRAMING", seed);
            }
            // Until that compact the thread keeps the style and app language it
            // already holds; only a changed one is seeded, the same way (prepended
            // to the next turn).
            let style_seed =
                crate::commands::response_styles::style_change_seed(previous_style.as_deref(), style.as_ref());
            let language_seed = crate::runs::language_prompt::resume_seed(db.inner(), &run_id).await;
            crate::runs::language_prompt::join_seeds(style_seed, language_seed)
        } else {
            None
        };
        // A side chat's guidance goes with every spawn, a fork or a fresh
        // thread too: developer instructions would reach a resumed thread
        // only at its next compact (runs::side_chat_prompt).
        if let Some(seed) = crate::runs::side_chat_prompt::join(resume_seed, side_chat) {
            cmd.env("PUPPETEER_CODEX_SEED_STYLE", seed);
        }
    } else {
        crate::runs::git_bash::apply(&mut cmd, &git_bash);
        cmd.env(
            "PUPPETEER_PERMISSION_MODE",
            sdk_permission_mode(&permission_mode),
        );
        apply_claude_path(&mut cmd, claude_bin.as_deref());
        cmd.env(
            "PUPPETEER_USAGE_CAPTURE_MODE",
            claude_usage_capture_mode(db.inner(), claude_account.as_ref().map(|a| a.id.as_str())).await,
        );
        cmd.env("PUPPETEER_USAGE_POLL_MS", "60000");
        cmd.env("PUPPETEER_PARTIAL_MESSAGES", "1");
        if let Some(m) = &model {
            cmd.env("PUPPETEER_MODEL", m);
        }
        apply_claude_fallback_model(&mut cmd, claude_fallback_model.as_deref());
        subagent_note = crate::runs::subagent_env::apply(db.inner(), &project_id, &mut cmd).await;
        compact_note = crate::runs::compact_window::apply(db.inner(), &mut cmd).await;
        crate::runs::todo_tools::apply(&mut cmd);
        crate::runs::current_state::apply(&mut cmd, &cwd).await;
        if let Some(e) = &effort {
            cmd.env("PUPPETEER_EFFORT", e);
        }
        // A resume is never unattended (AC-23 marks fresh starts only).
        crate::runs::verify_on_stop::apply(db.inner(), &mut cmd, is_worker, false, side_chat).await;
        crate::runs::user_hooks::apply(db.inner(), &mut cmd).await;
        crate::runs::server_protection::apply(db.inner(), &project_id, &mut cmd).await;
        trust.apply(&mut cmd);
        // Re-inject MCP on resume (see the Codex branch above). The sidecar reads
        // PUPPETEER_MCP_SERVERS as a fallback when the first prompt carries no options.
        // A resumed conductor keeps its `session_*` control tools: its session
        // (restored on startup for pre-restart sessions) is still registered.
        let mcp = claude_mcp.unwrap_or_default();
        mcp_server_count = server_count(&mcp);
        if !mcp.is_null() {
            cmd.env("PUPPETEER_MCP_SERVERS", mcp.to_string());
        }
        // A resumed first prompt carries no options: the sidecar takes the
        // append from env. It is the session's first-turn append, byte for byte,
        // so the system prompt is the same on every turn; a changed style is
        // seeded before the next message instead (runs::claude_prompt).
        for (key, value) in claude_env {
            cmd.env(key, value);
        }
        if conductor_launch.is_some() && sdk_permission_mode(&permission_mode) != "bypassPermissions" {
            cmd.env(
                "PUPPETEER_ALLOWED_TOOLS",
                serde_json::json!([crate::conductor::CONDUCTOR_TOOLS_ALLOW]).to_string(),
            );
        }
        crate::runs::host_session_env::scrub(&mut cmd);
        // Reuse the original run's Claude account profile (clears inherited auth
        // env overrides). No-op for legacy runs → keeps the global profile.
        apply_claude_config_dir(&mut cmd, claude_account.as_ref().map(|a| a.config_dir.as_str()));
    }
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn sidecar ({}): {}", node_bin, e))?;
    crate::runs::process_tree::adopt(child.id());
    let spawned_at = std::time::Instant::now();

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    // The first prompt of a resume arrives later via send_user_message (through
    // the writer); nothing writes the pipe here.
    let stdin_handle = child.stdin.take();

    // A fork's session id is new: the engine's init names it.
    let session_id_state = Arc::new(TokioMutex::new(session_id.clone().filter(|_| !forking)));
    let log_buf = Arc::new(TokioMutex::new(LogBuf::new()));

    // Seed the buffer with a resume marker so the persisted log notes the resume
    // boundary between the original conversation and the new turns. The actual
    // follow-up text arrives via send_user_message, which kicks off the turn.
    {
        let mut buf = log_buf.lock().await;
        let session_id = session_id.as_deref().unwrap_or_default();
        if forking {
            buf.push_str(&format!(
                "[stderr] --- forked session {} into a new session at {} ---\n",
                session_id, started_at
            ));
        } else if resume_session {
            buf.push_str(&format!(
                "[stderr] --- resumed session {} at {} ---\n",
                session_id, started_at
            ));
        } else if fork.is_some() {
            buf.push_str(&format!(
                "[stderr] --- the forked conversation cannot be continued; started a new session at {} (earlier context is not available to the agent) ---\n",
                started_at
            ));
        } else if rewound_to_start {
            buf.push_str(&format!(
                "[stderr] --- rewound to before the session's first turn; started a new session at {} ---\n",
                started_at
            ));
        } else if path_too_long {
            buf.push_str(&format!(
                "[stderr] --- this project's path is too long to copy the session to the selected account; started a new session at {} (earlier context is not available to the agent) ---\n",
                started_at
            ));
        } else {
            buf.push_str(&format!(
                "[stderr] --- transcript for session {} no longer exists; started a new session at {} (earlier context is not available to the agent) ---\n",
                session_id, started_at
            ));
        }
        if let Some(codex) = &codex {
            buf.push_str(&codex.log_lines());
        }
        buf.push_str(subagent_note.as_deref().unwrap_or_default());
        buf.push_str(compact_note.as_deref().unwrap_or_default());
        buf.push_str(ssh_access.as_ref().and_then(|g| g.notice()).unwrap_or_default());
        buf.push_str(&model_moved.as_ref().map(|m| m.note()).unwrap_or_default());
        buf.push_str(&model_replaced.as_ref().map(|r| r.note()).unwrap_or_default());
        buf.push_str(&effort_clamped.as_ref().map(|c| c.note()).unwrap_or_default());
        buf.push_str(trust_note.unwrap_or_default());
    }

    let generation = crate::runs::generation::next();
    if codex.is_some() {
        crate::runs::codex_turn_state::track(&run_id, generation, &cwd);
    } else {
        let spawn_env = crate::runs::warm_idle::spawn_env_of(&cmd);
        crate::runs::warm_idle::record_spawn(generation, crate::runs::warm_idle::WarmKey { spawn_env, reseed: false, ..warm_key });
    }
    let handles = RunHandles {
        proc: crate::procs::track(
            crate::procs::ProcSpec::new(crate::procs::ProcKind::Run, "Session")
                .run(&run_id, &project_id),
            child.id(),
        ),
        pgid: child.id(),
        child,
        stdin: stdin_handle
            .map(|w| SidecarInput::spawn(w, input_stall_hook(&app, &run_id))),
        session_id: session_id_state.clone(),
        log_buf: log_buf.clone(),
        broker_run,
        ssh_access,
        claude_account_id: claude_account.as_ref().map(|a| a.id.clone()),
        codex_account_id: codex_account.as_ref().map(|a| a.id.clone()),
        turn_gate: TurnGate::default(),
        generation,
    };
    if !crate::runs::launch_cancel::register(&registry, db.inner(), &run_id, handles).await? {
        return Ok(());
    }
    note_claim.keep();

    let db_pool = db.inner().clone();
    let registry_arc = registry.inner().clone();

    tokio::spawn(drain_sidecar(
        app,
        run_id.clone(),
        cwd,
        stdout,
        stderr,
        db_pool,
        registry_arc,
        session_id_state,
        log_buf,
        log_path,
        true,
        SpawnMarks { command_at, spawned_at, mcp_server_count: Some(mcp_server_count), resumed: true },
        // Unattended limits cover a fresh start only (`start_run_inner`).
        None,
        generation,
    ));

    Ok(())
}

/// The spawn env this resume would give a Claude sidecar
/// ([`warm_idle::SPAWN_ENV`](crate::runs::warm_idle::SPAWN_ENV)), read back
/// from a command that is never spawned, through the spawn's own helpers.
async fn warm_spawn_env(
    db: &Db,
    project_id: &str,
    account: Option<&str>,
    fallback: Option<&str>,
    claude_bin: Option<&std::path::Path>,
    trust: crate::runs::project_trust::Mode,
    side_chat: bool,
) -> u64 {
    let mut probe = Command::new("warm-probe");
    probe.hide_console();
    apply_claude_path(&mut probe, claude_bin);
    apply_claude_fallback_model(&mut probe, fallback);
    crate::runs::subagent_env::apply(db, project_id, &mut probe).await;
    crate::runs::compact_window::apply(db, &mut probe).await;
    probe.env("PUPPETEER_USAGE_CAPTURE_MODE", claude_usage_capture_mode(db, account).await);
    // A process that may be adopted is no worker's and not unattended, and a
    // side chat's asks for no suggestion, as its spawn does.
    crate::runs::verify_on_stop::apply(db, &mut probe, false, false, side_chat).await;
    crate::runs::user_hooks::apply(db, &mut probe).await;
    crate::runs::server_protection::apply(db, project_id, &mut probe).await;
    trust.apply(&mut probe);
    crate::runs::warm_idle::spawn_env_of(&probe)
}

// Apply the preflighted override consistently to both the warm key and process.
fn apply_claude_path(cmd: &mut Command, claude_bin: Option<&std::path::Path>) {
    if let Some(path) = claude_bin {
        cmd.env("PUPPETEER_CLAUDE_PATH", path);
    }
}
