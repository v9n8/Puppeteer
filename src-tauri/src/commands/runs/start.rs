use super::*;
use crate::procs::HideConsole;

/// Core of [`start_run`] over owned clones so the Remote Control host agent
/// (`start_run`) can launch a run from a background task without a Tauri
/// `State`. `Db` (SqlitePool) and `RunRegistry` (Arc) are cheap to clone.
/// A paired device's mode is checked by the caller (`remote::permission_ceiling`).
pub(crate) async fn start_run_inner(
    app: AppHandle,
    db: Db,
    registry: RunRegistry,
    payload: StartRunPayload,
) -> Result<(), String> {
    use sqlx::Row;
    let command_at = std::time::Instant::now();
    let db = &db;
    let registry = &registry;
    let claim = crate::runs::claim::take(registry, &payload.run_id).await?;
    crate::runs::mirrored_guard::refuse(db, &payload.run_id).await?;
    // Under the claim and before any write: a started session keeps its engine,
    // and (below) its model is one its account discovered.
    let selection = super::session_selection::load(db, &payload.run_id).await?;
    super::session_selection::check_engine(&selection, payload.engine_override.as_deref())?;

    // Load run + project info
    let run_row = sqlx::query(
        "SELECT r.id, r.project_id, r.type, r.ref_number, r.input_path, r.output_path, r.engine, r.status, r.claude_account_id,
                r.codex_account_id, r.system_instruction, r.worktree_path, r.style, r.model, r.effort, r.role, p.path as project_path
         FROM runs r
         JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(&payload.run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let run_type: String = run_row.get("type");
    let project_id: String = run_row.get("project_id");
    let input_path: Option<String> = run_row.get("input_path");
    let output_path: Option<String> = run_row.get("output_path");
    let status: String = run_row.get("status");
    let project_path: String = run_row.get("project_path");
    let existing_claude_account_id: Option<String> = run_row.get("claude_account_id");
    let existing_codex_account_id: Option<String> = run_row.get("codex_account_id");
    let stored_instruction: Option<String> = run_row.get("system_instruction");
    let existing_style: Option<String> = run_row.get("style");
    let existing_model: Option<String> = run_row.get("model");
    let existing_effort: Option<String> = run_row.get("effort");
    let is_worker = run_row.get::<Option<String>, _>("role").as_deref() == Some("worker");
    // Before the worktree and the spawn: a coded error rather than a raw OS / git one.
    super::preflight::check_project_ready(db, &project_id).await?;
    // Where the agent works: a Conductor worker's own worktree, else the
    // project. Logs stay under the project either way.
    let cwd = crate::conductor::worktree::run_dir(
        &project_path,
        run_row.get("worktree_path"),
        &payload.run_id,
    )
    .await?;

    let is_session = run_type == "session";

    // Issue/PR runs need their cached input markdown; standalone sessions don't.
    // Prefer input_path, fall back to output_path only when still 'fetched'
    // (legacy rows pre-input_path migration).
    let input_path: Option<String> = if is_session {
        None
    } else {
        Some(
            input_path
                .or_else(|| {
                    if status == "fetched" {
                        output_path
                    } else {
                        None
                    }
                })
                .ok_or("No input file for this run — please re-fetch the issue/PR")?,
        )
    };

    // Load engine settings
    let settings_rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db)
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
    let mut extra_args = String::new();
    // Fixed prompts for the GitHub "Analyze issue" / "Review PR" actions. No longer
    // user-configurable; a per-run `custom_prompt` from the payload still overrides them.
    let analyze_prompt =
        "Please analyze this GitHub issue and create a detailed implementation plan.".to_string();
    let review_prompt =
        "Please review this pull request according to the configured skills.".to_string();
    let mut default_permission_mode = "default".to_string();
    let mut default_engine = "claude".to_string();
    let mut default_effort = String::new();

    for row in &settings_rows {
        let key: String = row.get("key");
        let value: String = row.get("value");
        match key.as_str() {
            "default_engine" => default_engine = crate::commands::settings::default_engine_value(Some(value.as_str())),
            "claude_path" => claude_path = value,
            "codex_path" => codex_path = value,
            "node_path" => node_path = value,
            "sidecar_path" => sidecar_path = value,
            "codex_sidecar_path" => codex_sidecar_path = value,
            "claude_model" => claude_model = value,
            "claude_fallback_model" => claude_fallback_model = Some(value),
            "codex_model" => codex_model = value,
            "extra_args" => extra_args = value,
            "default_permission_mode" => default_permission_mode = value,
            "default_effort" => default_effort = value,
            _ => {}
        }
    }

    // The project's defaults for new sessions (UX-19): each sits between what the
    // run already has and the global setting.
    let project_defaults = crate::commands::session_defaults::load(db, &project_id).await;

    // Resolve the engine: an explicit per-run override wins, else the run's OWN
    // persisted engine, else the project's default, else the global default.
    // Falling back to the run's engine (not a default) is critical: a
    // follow-up/restart that omits the engine — e.g. a remote `start_run` from
    // the controller, whose selector may be empty — must NOT silently switch
    // engines. Clobbering the engine here resets a Codex session to the default
    // engine and loses its conversation.
    let existing_engine: Option<String> = run_row.get("engine");
    let engine = resolve_engine(
        payload.engine_override.as_deref(),
        existing_engine.as_deref(),
        project_defaults.engine.as_deref(),
        default_engine,
    );
    super::session_selection::check_known_engine(&engine)?;

    // Refusals come first: the resolution below may create the profile directory
    // and, for an unpinned Codex start, run the auto-balancer.
    let pick = if engine == "codex" { existing_codex_account_id.as_deref() } else { existing_claude_account_id.as_deref() };
    let mut session_model = match is_worker {
        true => None,
        false => Some(super::session_selection::checked_model(db, &engine, &project_id, pick,
            payload.model_override.as_deref(), existing_model.as_deref()).await?),
    };

    // Resolve the Claude account. A run-level selection wins, else project-linked
    // → default → global. Snapshot the resolved id on the run so resume uses the
    // same profile unless the user explicitly changes the run account later.
    let claude_account = if engine == "claude" {
        crate::commands::claude_accounts::resolve_runtime_account(
            db,
            Some(&project_id),
            existing_claude_account_id.as_deref(),
        )
        .await?
    } else {
        None
    };
    // The Codex account, in the same order, snapshotted the same way. None =
    // no Codex account at all, so the global `~/.codex`. An unpinned start lets
    // the auto-balancer refresh the default first.
    let codex_account = if engine == "claude" {
        None
    } else {
        crate::commands::account_balance::codex_start_account(
            &app,
            db,
            &project_id,
            existing_codex_account_id.as_deref(),
        )
        .await?
    };
    let resolved_account = claude_account.as_ref().map(|a| a.id.as_str()).or(codex_account.as_ref().map(|a| a.id.as_str()));
    crate::runs::account_snapshot::check(payload.expected_account_id.as_deref(), resolved_account)?;
    // Not registered yet: the claim keeps a delete of the account off until it is.
    claim.set_accounts(claude_account.as_ref().map(|a| a.id.as_str()), codex_account.as_ref().map(|a| a.id.as_str()));
    // The balancer may have moved an unpinned start: the model must be on that account too.
    if let Some(model) = session_model.take() {
        session_model = Some(super::session_selection::model(db, &engine, &project_id, resolved_account, Some(&model), None).await?);
    }
    super::skill_proposals::set(db, &payload).await?;
    // Global budget guardrail: refuse to start a new run when over budget
    // (real plan utilization for this engine's resolved account, or the
    // self-imposed token fallback), unless the user explicitly overrode it.
    crate::commands::stats::enforce_budget(
        db,
        &engine,
        resolved_account,
        payload.override_budget,
    )
    .await?;
    // Refused like the budget, before the run is marked running: the composer asks first.
    let trust = crate::runs::project_trust::for_start(db, &crate::secret_paths::SecretPaths::for_app(&app), &project_id,
        Path::new(&cwd), &engine, !(payload.unattended || is_worker), payload.project_settings_choice.as_deref()).await?;

    let permission_mode = resolve_permission_mode(
        payload.permission_mode_override.as_deref(),
        project_defaults.permission_mode.as_deref(),
        &default_permission_mode,
    );
    crate::runs::auto_send::note_launch(&payload.run_id, &permission_mode);

    // Every top-level run launches as a conductor (any engine, any run type);
    // workers get `None`. Resolved here — not only by `start_conductor` — so
    // every start path (desktop, Remote Control, rerun) is covered.
    let conductor_launch = match app.try_state::<crate::conductor::ConductorState>() {
        Some(cst) => {
            let launch =
                crate::conductor::commands::ensure_conductor_launch(db, cst.inner(), &payload.run_id)
                    .await?;
            if launch.is_some() {
                crate::conductor::launch_mode::remember(db, cst.inner(), &payload.run_id, &permission_mode).await;
            }
            launch
        }
        None => None,
    };
    let conductor_token: Option<String> = payload
        .conductor_token
        .clone()
        .or_else(|| conductor_launch.as_ref().map(|c| c.token.clone()));
    // Role instruction (the caller's, else the one persisted for a worker) + the
    // session framing. Both engines get it: Claude as an appended system prompt,
    // Codex as thread developer instructions (which seeds the new thread).
    let instruction = payload
        .append_system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(stored_instruction);
    let policy = crate::runs::routing::policy::bind_for_start(db, &payload.run_id, &engine, is_worker).await;
    let extra_system_prompt: Option<String> = crate::runs::routing::policy::with_policy(
        crate::conductor::run_framing(instruction.as_deref(), conductor_launch.as_ref()), policy.as_deref());
    // A conductor outside bypass mode still runs its own orchestration tools
    // without a modal; only real work stays permission-gated.
    let auto_allow_conductor_tools =
        conductor_token.is_some() && permission_mode != "bypassPermissions";

    // Resolve the model: per-run override wins, else the run's own, else the
    // project's, else the per-engine default setting. An empty result means "let
    // the engine pick its default".
    let engine_default_model = if engine == "codex" {
        codex_model
    } else {
        claude_model
    };
    let model = session_model.or_else(|| resolve_model_for_engine(
        &engine,
        payload.model_override.clone(),
        fallback_model(
            &engine,
            existing_model.as_deref(),
            project_defaults.model_for(&engine),
            engine_default_model,
        ),
    ));
    let (model, model_moved) = crate::runs::routing::runtime_guard::for_worker(db, &payload.run_id, &project_id, &engine, is_worker, model, existing_model.as_deref()).await;
    crate::model_policy::ensure_allowed(db, &project_id, &engine, model.as_deref(), existing_model.as_deref(), payload.model_override.as_deref()).await?;
    let effort = resolve_effort(
        payload.effort_override,
        fallback_effort(existing_effort.as_deref(), project_defaults.effort.as_deref(), &default_effort),
    );
    let effort = crate::runs::routing::runtime_guard::effort_after(model_moved.as_ref(), effort);
    let (effort, effort_clamped) = crate::runs::effort_levels::clamp_for_run(db, &payload.run_id, &engine, model.as_deref(), effort).await;
    // Response style: per-run pick > the run's own > defaults (response_styles).
    let style = crate::commands::response_styles::resolve_run_style(
        db,
        &project_id,
        payload.style_override.as_deref(),
        existing_style.as_deref(),
    )
    .await;
    let style_block = crate::commands::response_styles::resolved_block(style.as_ref());

    let custom_prompt = payload
        .prompt_override
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    let prompt = if is_session {
        // A session's prompt is purely the user's first message.
        custom_prompt
            .ok_or(crate::conductor::commands::SESSION_PROMPT_REQUIRED)?
            .to_string()
    } else if run_type == "analyze_issue" {
        let base = custom_prompt.unwrap_or(analyze_prompt.as_str());
        format!(
            "{}\n\nThe issue details are in: {}",
            base,
            input_path.as_deref().unwrap_or("")
        )
    } else {
        let base = custom_prompt.unwrap_or(review_prompt.as_str());
        format!(
            "{}\n\nThe PR details are in: {}",
            base,
            input_path.as_deref().unwrap_or("")
        )
    };

    // For a session, derive a sidebar title from the first message (once).
    if is_session {
        let title = super::sessions::truncate(&prompt, super::sessions::TITLE_MAX_CHARS);
        let _ = sqlx::query("UPDATE runs SET title = ?, title_auto = 1 WHERE id = ? AND title IS NULL")
            .bind(title.as_str())
            .bind(&payload.run_id)
            .execute(db)
            .await;
    }

    // Per-run scratch dir (also where the log lands).
    let runs_dir = crate::data_root::get().runs_dir(&project_path);
    fs::create_dir_all(&runs_dir).map_err(|e| e.to_string())?;
    let log_path = runs_dir.join(format!("{}.log", payload.run_id));

    // Before marking it running: a missing binary leaves the run as it was.
    let codex = if engine == "claude" {
        None
    } else {
        Some(crate::runs::codex_bin::resolve_codex(&codex_path).await?)
    };
    let claude_bin = if engine == "claude" {
        crate::runs::claude_bin::sdk_override(&claude_path, Path::new(&cwd))?
    } else {
        None
    };
    let unattended = crate::runs::unattended::for_run(db, payload.unattended).await;
    let time_limit = unattended.and_then(|l| l.time_limit());

    // Update run status to running. Persist the resolved model so the History
    // list and composer can show which model the session actually runs on
    // (NULL means the engine's own default was used).
    let started_at = chrono::Utc::now().to_rfc3339();
    let draft = (is_session && !is_worker && !selection.started).then_some(
        crate::runs::start_failed::DraftSelection {
            engine: existing_engine,
            model: existing_model,
            claude_account_id: existing_claude_account_id,
            codex_account_id: existing_codex_account_id,
        },
    );
    // Stopped before the mark: the Stop's `cancelled` stands, nothing spawns.
    if claim.cancelled() {
        return Ok(());
    }
    let marked = super::start_mark::mark_running(
        db, &payload.run_id, &engine, model.as_deref(), effort.as_deref(),
        style.as_ref().map(|s| s.key.as_str()), &started_at, resolved_account,
    ).await;
    crate::runs::claim::won(marked)?;
    let _armed = crate::runs::start_failed::arm(&app, db, registry, &payload.run_id, draft, claim);
    // Q5: a first message to an archived session (or any start) brings it back.
    crate::commands::run_archive::unarchive_on_activity(db, &payload.run_id).await;

    // Build extra args vec
    let extra: Vec<String> = extra_args
        .split_whitespace()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();

    let run_id = payload.run_id.clone();
    let db_pool = db.clone();
    let registry_arc = registry.clone();
    let session_id = Arc::new(TokioMutex::new(None::<String>));
    let log_buf = Arc::new(TokioMutex::new(LogBuf::new()));
    for note in &payload.log_notes { log_buf.lock().await.push_str(note); }
    if let Some(moved) = &model_moved { log_buf.lock().await.push_str(&moved.note()); }
    if let Some(clamped) = &effort_clamped { log_buf.lock().await.push_str(&clamped.note()); }

    if engine == "claude" {
        // ---- Claude: drive the Agent-SDK sidecar (keeps subscription auth) ----
        let git_bash = crate::runs::git_bash::preflight_here()?;
        let (node_bin, sidecar_script) = resolve_sidecar(&app, &node_path, &sidecar_path)?;
        let mut cmd = Command::new(&node_bin);
        cmd.hide_console();
        cmd.current_dir(&cwd).arg(&sidecar_script);
        crate::runs::resume_env::apply(&mut cmd, None);
        augment_command_path(&mut cmd);
        apply_mcp_tool_timeout(&mut cmd);
        // Per-run credential broker + gh/glab shim. Prepends the shim dir to
        // PATH and sets PUPPETEER_BROKER_SOCK/PUPPETEER_PROJECT_ID. Fail-closed: no token
        // is ever placed on the sidecar env. Held in RunHandles for Drop cleanup.
        let (broker_run, ssh_access) = wire_broker(
            &app,
            db,
            &mut cmd,
            &payload.run_id,
            &project_id,
            &cwd,
            &permission_mode,
            crate::runs::server_protection::ProtectedServers::for_engine(&engine),
        )
        .await?;
        if let Some(n) = ssh_access.as_ref().and_then(|g| g.notice()) {
            log_buf.lock().await.push_str(n);
        }
        // Honor a custom claude binary if the user configured one; default uses
        // the SDK's bundled CLI (both read the same Keychain login).
        if let Some(path) = &claude_bin {
            cmd.env("PUPPETEER_CLAUDE_PATH", path);
        }
        crate::runs::git_bash::apply(&mut cmd, &git_bash);
        cmd.env(
            "PUPPETEER_USAGE_CAPTURE_MODE",
            claude_usage_capture_mode(db, claude_account.as_ref().map(|a| a.id.as_str())).await,
        );
        cmd.env("PUPPETEER_USAGE_POLL_MS", "60000");
        // Stream text/thinking deltas so the chat renders as the model writes.
        cmd.env("PUPPETEER_PARTIAL_MESSAGES", "1");
        if let Some(m) = &model {
            cmd.env("PUPPETEER_MODEL", m);
        }
        let claude_fallback_model = crate::runs::claude_fallback::allowed(db, &project_id, claude_fallback_model).await;
        apply_claude_fallback_model(&mut cmd, claude_fallback_model.as_deref());
        if let Some(note) = crate::runs::subagent_env::apply(db, &project_id, &mut cmd).await {
            log_buf.lock().await.push_str(&note);
        }
        if let Some(note) = crate::runs::compact_window::apply(db, &mut cmd).await {
            log_buf.lock().await.push_str(&note);
        }
        crate::runs::todo_tools::apply(&mut cmd);
        crate::runs::current_state::apply(&mut cmd, &cwd).await;
        if let Some(e) = &effort {
            cmd.env("PUPPETEER_EFFORT", e);
        }
        if let Some(limits) = &unattended {
            limits.apply_env(&mut cmd);
        }
        crate::runs::verify_on_stop::apply(db, &mut cmd, is_worker, unattended.is_some(), false).await;
        crate::runs::user_hooks::apply(db, &mut cmd).await;
        // The built-in MCP server's gate comes from this same read (assemble_run_mcp below).
        let protected_gate = crate::runs::server_protection::apply(db, &project_id, &mut cmd).await;
        trust.apply(&mut cmd);
        crate::runs::host_session_env::scrub(&mut cmd);
        // Isolate this run to its resolved Claude account profile (clears inherited
        // auth env overrides). No-op when no managed account applies (legacy global).
        apply_claude_config_dir(&mut cmd, claude_account.as_ref().map(|a| a.config_dir.as_str()));
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        detach_sidecar_process_group(&mut cmd);
        cmd.kill_on_drop(true);
        // Before the spawn: a file edited after this is seen at the next resume,
        // never missed (`warm_context`).
        let warm_eligible = crate::runs::precompact::is_interactive(is_worker.then_some("worker"), payload.unattended);
        let account_dir = claude_account.as_ref().map(|a| a.config_dir.as_str());
        let warm_context = crate::runs::warm_context::context_for_key(db, warm_eligible, &cwd, account_dir).await;

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn sidecar ({}): {}", node_bin, e))?;
        crate::runs::process_tree::adopt(child.id());
        let spawned_at = std::time::Instant::now();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        // The sidecar's input writer exists from the start: no write to the pipe
        // ever happens on this task (a large first prompt or a sidecar stuck at
        // startup must not block start_run before the run is even registered).
        let input = child
            .stdin
            .take()
            .map(|w| SidecarInput::spawn(w, input_stall_hook(&app, &payload.run_id)));

        // Build the first turn (queued below, once the run is registered).
        let mut first_line: Option<String> = None;
        let mut mcp_server_count = None;
        let mut warm_mcp = 0;
        if input.is_some() {
            // Describe the project's pre-wired git account(s) to Claude
            // via an appended system prompt. `None` when nothing is linked → no
            // field is added and the run behaves exactly as before. Never
            // contains a token — label/username/host metadata only.
            let account_context =
                crate::runs::broker::token::build_account_context(
                &db_pool,
                &project_id,
                Some(&payload.run_id),
                crate::runs::server_protection::ProtectedServers::Include,
            )
            .await;
            let mut options = serde_json::json!({
                "cwd": cwd,
                "permissionMode": sdk_permission_mode(&permission_mode),
                "model": model,
            });
            // The sidecar drops a level the model cannot take.
            if let Some(e) = &effort {
                options["effort"] = serde_json::Value::String(e.clone());
            }
            // One append, recorded for this session's resumes: the git-account
            // context, the Conductor's framing, the standing blocks
            // (runs::standing_prompt) and the response style, in that order.
            if let Some(append) = crate::runs::claude_prompt::compose_and_record(
                &db_pool,
                &payload.run_id,
                account_context.as_deref(),
                extra_system_prompt.as_deref(),
                style_block.as_deref(),
            )
            .await
            {
                options["appendSystemPrompt"] = serde_json::Value::String(append);
            }
            if auto_allow_conductor_tools {
                options["allowedTools"] =
                    serde_json::json!([crate::conductor::CONDUCTOR_TOOLS_ALLOW]);
            }
            // Inject the project's enabled MCP servers for the ACTUAL run engine
            // (QĐ-2). Claude gets the full 3-transport map via options.mcpServers;
            // MCP tools still flow through the existing canUseTool permission path.
            let (mcp, _skipped) = assemble_run_mcp(
                &app,
                &db_pool,
                "claude",
                &node_bin,
                &project_id,
                &project_path,
                &payload.run_id,
                conductor_token.is_some(),
                &permission_mode,
                claude_account.as_ref().map(|a| a.id.as_str()),
                Some(&protected_gate),
            )
            .await?;
            mcp_server_count = Some(server_count(&mcp));
            warm_mcp = crate::runs::warm_idle::hash_json(&mcp);
            if !mcp.is_null() {
                options["mcpServers"] = mcp;
            }
            let first = serde_json::json!({
                "type": "prompt",
                "text": prompt,
                "images": images_payload(&payload.images),
                "options": options,
            });
            first_line = Some(format!("{}\n", first));
        }

        let generation = crate::runs::generation::next();
        // How it was spawned, for a warm reuse at the next resume (`warm_idle`).
        crate::runs::warm_idle::record_spawn(generation, crate::runs::warm_idle::WarmKey {
            eligible: warm_eligible,
            claude_account: claude_account.as_ref().map(|a| a.id.clone()),
            model: model.clone(),
            effort: effort.clone(),
            sdk_mode: sdk_permission_mode(&permission_mode).to_string(),
            cwd: cwd.clone(),
            mcp: warm_mcp,
            spawn_env: crate::runs::warm_idle::spawn_env_of(&cmd),
            context: warm_context,
            reseed: false,
        });
        let handles = RunHandles {
            proc: crate::procs::track(
                crate::procs::ProcSpec::new(crate::procs::ProcKind::Run, "Session")
                    .run(&payload.run_id, &project_id),
                child.id(),
            ),
            pgid: child.id(),
            child,
            stdin: input.clone(),
            session_id: session_id.clone(),
            log_buf: log_buf.clone(),
            broker_run: Some(broker_run),
            ssh_access,
            claude_account_id: claude_account.as_ref().map(|a| a.id.clone()),
            codex_account_id: None,
            turn_gate: TurnGate { busy: first_line.is_some(), ..Default::default() },
            generation,
        };
        if !crate::runs::launch_cancel::register(registry, db, &payload.run_id, handles).await? {
            return Ok(());
        }

        tokio::spawn(drain_sidecar(
            app,
            run_id,
            cwd,
            stdout,
            stderr,
            db_pool,
            registry_arc,
            session_id,
            log_buf.clone(),
            log_path,
            false,
            SpawnMarks { command_at, spawned_at, mcp_server_count, resumed: false },
            time_limit,
            generation,
        ));
        // Registered and drained: now hand the first turn to the writer, once
        // the turn number for Rewind is recorded. The log records the prompt (the
        // SDK doesn't echo it) under that turn.
        let turn = crate::runs::turns::before_turn(db, &payload.run_id).await;
        let prompt_line = prompt_log_line(&prompt, &payload.images, turn);
        log_buf.lock().await.push_str(&prompt_line);
        // Like a follow-up (`send_prompt`): the echo hands the window's entry its time and turn.
        crate::runs::live_records::push_prompt(&payload.run_id, &prompt_line);
        if first_line.is_some() {
            mark_prompt_sent(registry, &payload.run_id).await;
        }
        queue_first_prompt(input.as_ref(), first_line);
        return Ok(());
    }

    // ---- Codex: drive the `codex app-server` sidecar (subscription auth) ----
    // Same NDJSON `_puppeteer_*` protocol as the Claude sidecar, so drain_sidecar,
    // the stream renderer, and the permission modal all work unchanged. (Replaces
    // the old one-shot `codex exec` path, which had no streaming/approval/multi-turn.)
    let _ = &extra; // codex tuning is now via sandbox/approval env, not exec args
    let Some(codex) = codex else {
        return Err("Codex binary was not resolved".to_string());
    };
    let (node_bin, sidecar_script) = resolve_codex_sidecar(&app, &node_path, &codex_sidecar_path)?;
    let mut cmd = Command::new(&node_bin);
    cmd.hide_console();
    cmd.current_dir(&cwd).arg(&sidecar_script);
    crate::runs::resume_env::apply(&mut cmd, None);
    augment_command_path(&mut cmd);
    apply_mcp_tool_timeout(&mut cmd);
    let (broker_run, ssh_access) = wire_broker(
        &app,
        db,
        &mut cmd,
        &payload.run_id,
        &project_id,
        &cwd,
        &permission_mode,
        crate::runs::server_protection::ProtectedServers::for_engine(&engine),
    )
    .await?;
    if let Some(n) = ssh_access.as_ref().and_then(|g| g.notice()) {
        log_buf.lock().await.push_str(n);
    }
    codex.apply_env(&mut cmd);
    apply_codex_home(&mut cmd, codex_account.as_ref().map(|a| a.home_dir.as_str()));
    codex_plan_mode::spawn_env(&mut cmd, &app, db, &payload.run_id, &permission_mode, false).await;
    // The session ends when the drain closes its input, not at the end of
    // each turn: a follow-up sent meanwhile starts after it (`TurnGate`).
    cmd.env("PUPPETEER_CODEX_KEEP_OPEN", "1");
    if let Some(m) = &model {
        cmd.env("PUPPETEER_CODEX_MODEL", m);
    }
    if let Some(e) = &effort {
        cmd.env("PUPPETEER_CODEX_EFFORT", e);
    }
    if let Some(limits) = &unattended {
        limits.apply_env(&mut cmd);
    }
    if let Some(note) = crate::runs::codex_turn_env::apply(db, &mut cmd, &project_id, is_worker, unattended.is_some()).await {
        log_buf.lock().await.push_str(&note);
    }
    // Inject the project's enabled MCP servers for Codex (QĐ-2: actual engine).
    // Codex supports stdio + streamable HTTP; legacy SSE servers land in `skipped`.
    let (codex_mcp, mcp_skipped) = assemble_run_mcp(
        &app,
        &db_pool,
        "codex",
        &node_bin,
        &project_id,
        &project_path,
        &payload.run_id,
        conductor_token.is_some(),
        &permission_mode,
        claude_account.as_ref().map(|a| a.id.as_str()),
        None,
    )
    .await?;
    if !codex_mcp.is_null() {
        cmd.env("PUPPETEER_CODEX_MCP", codex_mcp.to_string());
    }
    // Account, framing, standing blocks, style → the thread's developer instructions.
    for (k, v) in crate::runs::prompt_blocks::codex_env(db, &project_id, &payload.run_id, true, extra_system_prompt.as_deref(), style_block.as_deref()).await {
        cmd.env(k, v);
    }
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn codex sidecar ({}): {}", node_bin, e))?;
    crate::runs::process_tree::adopt(child.id());
    let spawned_at = std::time::Instant::now();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    // Input writer from the start; nothing writes the pipe on this task (see
    // the Claude path above).
    let input = child
        .stdin
        .take()
        .map(|w| SidecarInput::spawn(w, input_stall_hook(&app, &payload.run_id)));

    // Build the first turn (queued below, once the run is registered).
    let mut first_line: Option<String> = None;
    if input.is_some() {
        let first = serde_json::json!({
            "type": "prompt",
            "text": prompt,
            "images": images_payload(&payload.images),
            "state": crate::runs::current_state::now(&cwd).await,
        });
        first_line = Some(format!("{}\n", first));
    }

    // Registered and drained (below): the first turn goes to the writer once
    // the turn number for Rewind is recorded. The log records the prompt (the
    // sidecar doesn't echo it) under that turn.
    let record_first_prompt = |prompt_line: &str| {
        let mut buf = prompt_line.to_string();
        buf.push_str(&codex.log_lines());

        // Codex app-server does not support legacy SSE. When such servers are dropped,
        // surface a one-line note in the run log so the user knows what/why.
        let unsupported: Vec<&str> = mcp_skipped
            .iter()
            .filter(|s| s.reason == crate::runs::mcp_blocked::SKIP_ENGINE_UNSUPPORTED)
            .map(|s| s.server.as_str())
            .collect();
        if !unsupported.is_empty() {
            let text = format!(
                "Bỏ qua {} MCP server SSE vì Codex chỉ hỗ trợ stdio/streamable HTTP: {}",
                unsupported.len(),
                unsupported.join(", ")
            );
            // `note`: not a prompt the engine got (Rewind counts those).
            let note = serde_json::json!({
                "type": "user",
                "message": { "role": "user", "content": text },
                "note": true,
            });
            buf.push_str(&note.to_string());
            buf.push('\n');
        }
        buf
    };

    let generation = crate::runs::generation::next();
    crate::runs::codex_turn_state::track(&payload.run_id, generation, &cwd);
    let handles = RunHandles {
        proc: crate::procs::track(
            crate::procs::ProcSpec::new(crate::procs::ProcKind::Run, "Session")
                .run(&payload.run_id, &project_id),
            child.id(),
        ),
        pgid: child.id(),
        child,
        stdin: input.clone(),
        session_id: session_id.clone(),
        log_buf: log_buf.clone(),
        broker_run: Some(broker_run),
        ssh_access,
        claude_account_id: claude_account.as_ref().map(|a| a.id.clone()),
        codex_account_id: codex_account.as_ref().map(|a| a.id.clone()),
        turn_gate: TurnGate { busy: first_line.is_some(), ..Default::default() },
        generation,
    };
    if !crate::runs::launch_cancel::register(registry, db, &payload.run_id, handles).await? {
        return Ok(());
    }

    tokio::spawn(drain_sidecar(
        app,
        run_id,
        cwd,
        stdout,
        stderr,
        db_pool,
        registry_arc,
        session_id,
        log_buf.clone(),
        log_path,
        false,
        SpawnMarks { command_at, spawned_at, mcp_server_count: Some(server_count(&codex_mcp)), resumed: false },
        time_limit,
        generation,
    ));
    let turn = crate::runs::turns::before_turn(db, &payload.run_id).await;
    let prompt_line = prompt_log_line(&prompt, &payload.images, turn);
    log_buf.lock().await.push_str(&record_first_prompt(&prompt_line));
    // Like a follow-up (`send_prompt`): the echo hands the window's entry its time and turn.
    crate::runs::live_records::push_prompt(&payload.run_id, &prompt_line);
    if first_line.is_some() {
        mark_prompt_sent(registry, &payload.run_id).await;
    }
    queue_first_prompt(input.as_ref(), first_line);
    Ok(())
}
