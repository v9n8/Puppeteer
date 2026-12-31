use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn on_line(
    app: &AppHandle,
    run_id: &String,
    project_path: &String,
    db_pool: &sqlx::SqlitePool,
    registry: &RunRegistry,
    session_id_arc: &Arc<TokioMutex<Option<String>>>,
    log_buf: &Arc<TokioMutex<LogBuf>>,
    generation: u64,
    remote_bus: &Option<crate::remote::RemoteBus>,
    project_id: &String,
    project_name: &String,
    engine: &String,
    context_account: Option<&str>,
    codex_account_id: &Option<String>,
    quota_account_id: &Option<String>,
    plan_usage_key: &String,
    codex_plan_usage_key: &String,
    l: &String,
    parsed: &Option<Value>,
    kind: &str,
    now: tokio::time::Instant,
    last_model: &mut Option<String>,
    cli_version: &mut Option<String>,
    mut results_in_process: &mut usize,
    live_bg_tasks: &mut usize,
    user_turn_ended_once: &mut bool,
    drain_close_deadline: &mut Option<tokio::time::Instant>,
    mut turn_active: &mut bool,
    mut gate_marked: &mut bool,
    mut timing: &mut TurnTiming,
    mut queued_starts: &mut crate::runs::queued_turn::QueuedStarts,
    mut bg_last: &mut Option<crate::runs::bg_tasks::BgSnapshot>,
    mut live: &mut crate::runs::live_records::LiveRecords,
    mut log_file: &mut crate::runs::log_flusher::LogFlusher,
    session_tools: &mut crate::runs::session_tool_watch::SessionToolWatch,
    exit_deadline: &mut Option<tokio::time::Instant>,
    closed_code: &mut Option<i64>,
    closed_signal: &mut Option<String>,
    unresolved_error: &mut bool,
    stop_reason: &mut Option<crate::runs::unattended::LimitStop>,
    steer_hold: &mut Option<tokio::time::Instant>,
    deltas: &mut delta_coalesce::DeltaStream,
    warm: &mut super::drain_warm::Warm,
) {
                        // A held delta batch goes out before anything this line emits.
                        if !delta_coalesce::mergeable(parsed) {
                            deltas.flush();
                        }
                        match (parsed.as_ref(), kind) {
                            // ---- control: sidecar heartbeat (liveness only) -----
                            (Some(_), "_puppeteer_heartbeat") => {}
                            (Some(v), "_puppeteer_thread_title") => {
                                crate::runs::auto_title::on_codex_title(app, db_pool, run_id, v).await;
                            }
                            // ---- control: permission request withdrawn ----------
                            // The sidecar settled a request itself (the CLI cancelled
                            // the tool, or its input channel closed so no answer could
                            // ever arrive). Drop the prompt everywhere.
                            (Some(v), "_puppeteer_permission_cancelled") => {
                                let request_id = v.get("requestId").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                                let was_pending = crate::runs::permission::resolve_pending(&run_id, &request_id);
                                if !was_pending && engine.as_str() == "codex" {
                                    // Claimed by an answer the sidecar never saw (AU-54).
                                    crate::runs::codex_plan_approve::withdrawn(&run_id, &request_id);
                                    // No implementing turn comes for its Approve either (RV-09).
                                    if crate::runs::codex_plan_busy::withdrawn(&db_pool, &registry, &run_id, generation, &request_id, *gate_marked, queued_starts).await {
                                        super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                                    }
                                }
                                // A paired phone holds the prompt too (its Inbox
                                // lists every run's): withdraw it there as well.
                                if was_pending {
                                    if let Some(bus) = &remote_bus {
                                        bus.publish(crate::remote::RemoteRunEvent::PermissionResolved {
                                            run_id: run_id.clone(),
                                            request_id: request_id.clone(),
                                        });
                                    }
                                }
                                let _ = app.emit(
                                    &format!("run:permission_resolved:{}", run_id),
                                    serde_json::json!({ "request_id": request_id }),
                                );
                                if let Some(text) = v.get("text").and_then(|x| x.as_str()) {
                                    let level = v.get("level").and_then(|x| x.as_str()).unwrap_or("info");
                                    watchdog_line(&app, &log_buf, &remote_bus, &run_id, level, text).await;
                                }
                            }
                            // ---- control: permission request --------------------
                            (Some(v), "_puppeteer_permission_request") => {
                                let session_id = session_id_arc.lock().await.clone();
                                let evt = PermissionRequestEvent {
                                    run_id: run_id.clone(),
                                    request_id: v.get("requestId").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
                                    tool_name: v.get("tool_name").and_then(|x| x.as_str()).unwrap_or("tool").to_string(),
                                    tool_input: v.get("tool_input").cloned().unwrap_or(Value::Null),
                                    session_id,
                                    cwd: Some(project_path.clone()),
                                    title: v.get("title").and_then(|x| x.as_str()).map(str::to_string),
                                    description: v.get("description").and_then(|x| x.as_str()).map(str::to_string),
                                    display_name: v.get("display_name").and_then(|x| x.as_str()).map(str::to_string),
                                    once_only: crate::runs::permission::once_only_of(v),
                                    engine: (!engine.is_empty()).then(|| engine.clone()),
                                    model: crate::runs::permission::model_of(last_model.as_deref()),
                                    agent: crate::runs::permission::agent_of(&engine, v),
                                    protected_server: crate::runs::permission::protected_server_of(v),
                                    requested_at: Some(chrono::Utc::now()),
                                    side_of_run_id: crate::runs::side_of::main_of_side(db_pool, run_id).await,
                                    ..Default::default()
                                };
                                // Remember it until answered — BEFORE anything can see
                                // it: the emit below is lost if no webview listener is
                                // attached now (a re-attached one recovers it from
                                // this store), and an answer that races in from a phone
                                // must find it pending or it is refused.
                                crate::runs::permission::track_pending(evt.clone(), Some(generation));
                                // Remote tap: forward the permission_request with full
                                // context so a Controller can decide.
                                // Conductor workers use the SAME flow as any session:
                                // the request surfaces in the standard permission drawer
                                // (shown in the Conductor tab for worker runs), with the
                                // per-project "always allow/deny" list applying as usual.
                                if let Some(bus) = &remote_bus {
                                    bus.publish(crate::remote::RemoteRunEvent::PermissionRequest {
                                        run_id: run_id.clone(),
                                        request_id: evt.request_id.clone(),
                                        tool: evt.tool_name.clone(),
                                        input: evt.tool_input.clone(),
                                        cwd: evt.cwd.clone(),
                                        once_only: evt.once_only,
                                    });
                                }
                                let _ = app.emit(&format!("run:permission_request:{}", run_id), evt);
                            }
                            // ---- control: diagnostic log (codex tracing / notes) -
                            // Carries a level so the UI renders it calmly, not as a
                            // system error. Only `error` level counts as stderr.
                            (Some(v), "_puppeteer_log") => {
                                let text = v.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let text = super::drain_tail::redacted_stderr(&text);
                                let level = v.get("level").and_then(|x| x.as_str()).unwrap_or("info").to_string();
                                let is_err = level == "error";
                                append_log(&log_buf, &format!("[log:{}] {}\n", level, text)).await;
                                // A debug / trace diagnostic stays in the log file only: the
                                // Controller would show it as a chat row (labelled INFO).
                                if let Some(bus) = remote_bus.as_ref().filter(|_| !is_debug_level(&level)) {
                                    bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
                                        run_id: run_id.clone(),
                                        line: text.clone(),
                                        is_stderr: is_err,
                                    });
                                }
                                let _ = app.emit(
                                    &format!("run:output:{}", run_id),
                                    serde_json::json!({ "run_id": run_id, "line": text, "is_stderr": is_err, "level": level }),
                                );
                            }
                            // ---- control: sidecar stderr / errors ---------------
                            (Some(v), "_puppeteer_stderr") | (Some(v), "_puppeteer_error") => {
                                let text = v.get("text").or_else(|| v.get("error"))
                                    .and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let text = super::drain_tail::redacted_stderr(&text);
                                append_log(&log_buf, &format!("[stderr] {}\n", text)).await;
                                if let Some(bus) = &remote_bus {
                                    bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
                                        run_id: run_id.clone(),
                                        line: text.clone(),
                                        is_stderr: true,
                                    });
                                }
                                let _ = app.emit(
                                    &format!("run:output:{}", run_id),
                                    serde_json::json!({ "run_id": run_id, "line": text, "is_stderr": true, "level": "error" }),
                                );
                                // The run's account lost its login: mark it before the user retries.
                                if let Some(id) = crate::commands::codex_accounts::signed_out_account(engine, v, context_account) {
                                    crate::commands::codex_accounts::on_signed_out(app, db_pool, id).await;
                                }
                            }
                            // ---- control: structured /usage snapshot ------------
                            // Real claude.ai plan rate-limit utilization + reset
                            // windows from the live session. Persisted as the
                            // latest-known plan-usage state and broadcast so the
                            // budget badge / settings panel refresh.
                            (Some(v), "_puppeteer_usage") => {
                                if let Some(usage) = v.get("usage") {
                                    // Codex sidecar tags its snapshot `provider:"codex"`
                                    // and carries `rate_limits` directly; route it to
                                    // the separate Codex plan-usage state.
                                    let is_codex = usage.get("provider").and_then(|p| p.as_str()) == Some("codex");
                                    let persisted = if is_codex {
                                        if let Some(rl) = usage.get("rate_limits") {
                                            crate::commands::codex_sessions::persist_codex_plan_usage(&db_pool, &codex_plan_usage_key, rl).await
                                        } else {
                                            false
                                        }
                                    } else {
                                        let origin = crate::runs::plan_usage_order::Origin::now("run", Some(&run_id));
                                        persist_plan_usage(&db_pool, &plan_usage_key, usage, &origin).await
                                    };
                                    if persisted {
                                        // `provider` tells the usage rings which rows to re-read.
                                        let provider = is_codex.then_some("codex");
                                        let _ = app.emit("plan_usage_updated", serde_json::json!({ "run_id": run_id, "provider": provider }));
                                        // Fresh plan utilization → re-balance that engine's default account.
                                        crate::commands::account_balance::request_eval(&app, crate::commands::account_balance::plan_usage_engine(is_codex));
                                        let (quota_engine, quota_account) = if is_codex {
                                            ("codex", codex_account_id.as_deref())
                                        } else {
                                            (engine.as_str(), quota_account_id.as_deref())
                                        };
                                        crate::runs::quota_stop::on_plan_snapshot(
                                            &registry, &db_pool, quota_engine, quota_account,
                                            |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                        )
                                        .await;
                                    }
                                }
                            }
                            // ---- control: Codex thread now carries its framing ----
                            // (thread/start developer instructions, or a one-time
                            // <session-framing> seed on a resumed turn). Persisted so
                            // later resumes don't seed it again.
                            (Some(_), "_puppeteer_framing_seeded") => {
                                crate::conductor::commands::mark_framing_seeded(&db_pool, &run_id).await;
                            }
                            (Some(v), "_puppeteer_context_usage") => {
                                context_usage::deliver(v, engine, context_account, run_id, log_buf, remote_bus.as_ref(), |record| {
                                    super::live_records::emit_prompts(app, run_id);
                                    deltas.emit(record, now);
                                    if let Some(p) = context_usage::app_wide(engine, run_id, record) { let _ = app.emit(context_usage::APP_WIDE, p); }
                                }).await;
                            }
                            // ---- control: the engine took (logged) or refused a
                            // steer; its sender waits on it (`steer_outcome`).
                            (Some(v), t @ ("_puppeteer_steered" | "_puppeteer_steer_refused")) => {
                                let taken = t == "_puppeteer_steered";
                                // A `result` held for a steer's turn waits again from here.
                                if taken && engine == "claude" && crate::runs::steer_turns::on_taken(&registry, &run_id, generation).await {
                                    *steer_hold = Some(now + crate::runs::steer_turns::STEER_TURN_GRACE);
                                }
                                if let Some(id) = super::steer_outcome::on_report(&registry, &run_id, generation, &log_buf, taken, v).await {
                                    watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", crate::runs::steer_unwaited::DELIVERED_LATE).await;
                                    crate::runs::steer_unwaited::emit_late(&app, &run_id, &id);
                                }
                            }
                            // ---- control: an unattended turn hit its model-call limit
                            // (AC-23). The engine ended the turn itself; the run
                            // ends `failed` and is not resumed.
                            (Some(v), "_puppeteer_limit_reached") => {
                                let limit = v.get("limit").and_then(|x| x.as_u64()).unwrap_or_default();
                                let stop = crate::runs::unattended::LimitStop::turns(limit);
                                watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &stop.text).await;
                                *unresolved_error = true;
                                *stop_reason = Some(stop);
                            }
                            // ---- control: a prompt never became a turn ----------
                            // (Codex refused turn/start; the error came before it.)
                            // No `result` follows: the turn is settled here.
                            (Some(_), "_puppeteer_turn_failed") => {
                                let next = queued_starts.start_queued_turn(&db_pool, &registry, &run_id, generation);
                                if !super::turn_refused::settle(&registry, &run_id, generation, *live_bg_tasks, next).await {
                                    super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                                }
                            }
                            // ---- control: lifecycle (swallow) -------------------
                            (Some(_), "_puppeteer_ready") => timing.on_ready(now.into_std()),
                            (Some(_), "_puppeteer_done") => {}
                            // The ceiling hook's report: for the routing recorder only.
                            (Some(_), "_puppeteer_routing_clamp") => {}
                            // A Codex sub-agent thread's token usage: for the routing recorder only.
                            (Some(_), "_puppeteer_agent_usage") => {}
                            // A warm process' answer to a model / effort / mode switch.
                            (Some(v), crate::runs::warm_reconfigure::APPLIED | crate::runs::warm_reconfigure::REFUSED) => {
                                crate::runs::warm_reconfigure::on_reply(generation, kind, v)
                            }
                            // An MCP server Puppeteer does not manage was blocked.
                            (Some(v), "_puppeteer_mcp_blocked") => crate::runs::mcp_blocked::on_blocked(&app, &run_id, v),
                            (Some(v), "_puppeteer_mode_changed") => super::codex_plan_mode::on_mode_changed(&app, &run_id, v),
                            // Live Bash output: shown only, never logged or forwarded.
                            (Some(v), "_puppeteer_task_output") => crate::runs::task_output::on_output(&app, &run_id, v),
                            // The session is torn down for good (finished, or the
                            // engine died). Release stdin so the sidecar can exit,
                            // and make sure it does: a sidecar lingering here would
                            // keep the run "running" and silently swallow follow-ups.
                            (Some(v), "_puppeteer_closed") => {
                                *closed_code = v.get("code").and_then(|c| c.as_i64());
                                *closed_signal = v
                                    .get("signal")
                                    .and_then(|c| c.as_str())
                                    .map(str::to_string);
                                let mut reg = registry.lock().await;
                                if let Some(handles) = reg.own_mut(&run_id, generation) {
                                    handles.stdin.take();
                                }
                                drop(reg);
                                exit_deadline.get_or_insert(tokio::time::Instant::now() + SIDECAR_EXIT_GRACE);
                            }
                            // ---- raw stream-json SDK message --------------------
                            (Some(v), _) => {
                                // Partial-message deltas are UI-only: the complete
                                // `assistant` message that follows carries the same
                                // text, so persisting (or forwarding) every delta would
                                // only bloat the log and the remote stream. So would
                                // the thinking-size estimates (`noise_events`).
                                let is_delta = is_partial_delta(v) || super::noise_events::is_thinking_tokens(v);
                                if !is_delta {
                                    append_log(&log_buf, &format!("{}\n", l)).await;
                                }
                                capture_session_id(&session_id_arc, &db_pool, &run_id, v).await;
                                timing.on_event(now.into_std(), v);
                                crate::runs::limit_detect::observe(run_id, engine, v);
                                if let Some(id) = crate::commands::claude_accounts::signed_out::signed_out_account(engine, v, quota_account_id.as_deref()) {
                                    use crate::commands::claude_accounts::signed_out::{mark, AUTH_FAILED};
                                    mark(app, db_pool, id, AUTH_FAILED).await;
                                }
                                crate::runs::precompact::observe(run_id, engine, v);
                                crate::runs::warm_idle::engine_traffic(generation, v);
                                // Track the active model from the init event so it
                                // can be stamped onto the usage row at turn end.
                                if v.get("type").and_then(|x| x.as_str()) == Some("system")
                                    && v.get("subtype").and_then(|x| x.as_str()) == Some("init")
                                {
                                    if let Some(m) = v.get("model").and_then(|x| x.as_str()) {
                                        *last_model = Some(m.to_string());
                                    }
                                    *cli_version = v
                                        .get("claude_code_version")
                                        .and_then(|x| x.as_str())
                                        .map(str::to_string);
                                    *results_in_process = 0;
                                    // A conductor's turn is live: a worker finishing now
                                    // defers its wake until this turn's `result`.
                                    if let Some(cst) = super::drain_watch::conductor(&app, &registry, &run_id, generation).await {
                                        cst.turn_started(&run_id);
                                    }
                                    let origin = crate::runs::plan_usage_order::Origin::now("run_init", Some(&run_id));
                                    if persist_plan_init_rate_limits(&db_pool, &plan_usage_key, v, &origin).await {
                                        let _ = app.emit(
                                            "plan_usage_updated",
                                            serde_json::json!({ "run_id": run_id }),
                                        );
                                        crate::commands::claude_accounts::request_balance_eval(&app);
                                        crate::runs::quota_stop::on_plan_snapshot(
                                            &registry, &db_pool, &engine, quota_account_id.as_deref(),
                                            |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                        )
                                        .await;
                                    }
                                }
                                if v.get("type").and_then(|x| x.as_str()) == Some("rate_limit_event")
                                    && persist_plan_rate_limit_event(
                                        &db_pool, &plan_usage_key, v,
                                        &crate::runs::plan_usage_order::Origin::now("run_event", Some(&run_id)),
                                    )
                                    .await
                                {
                                    let _ = app.emit(
                                        "plan_usage_updated",
                                        serde_json::json!({ "run_id": run_id }),
                                    );
                                    crate::commands::claude_accounts::request_balance_eval(&app);
                                    crate::runs::quota_stop::on_plan_snapshot(
                                        &registry, &db_pool, &engine, quota_account_id.as_deref(),
                                        |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                    )
                                    .await;
                                }
                                // Keep the live background-task count current: its
                                // `tasks` array is the full set the CLI still has
                                // running, so we gate the turn-end stdin close on it.
                                // Passive `ambient` watchers are skipped: they would
                                // hold stdin open for the whole process life.
                                if v.get("type").and_then(|x| x.as_str()) == Some("system")
                                    && v.get("subtype").and_then(|x| x.as_str())
                                        == Some("background_tasks_changed")
                                {
                                    if let Some(tasks) = v.get("tasks") {
                                        *live_bg_tasks = count_blocking_bg_tasks(tasks);
                                        if let Some(handles) = registry.lock().await.own_mut(&run_id, generation) {
                                            let next = super::bg_tasks::blocking_tasks(tasks);
                                            handles.turn_gate.bg_tasks = super::bg_tasks::merge_started(&handles.turn_gate.bg_tasks, next, &chrono::Utc::now().to_rfc3339());
                                        }
                                    }
                                    // A `background_tasks_changed` that drains the last
                                    // task must EVENTUALLY close stdin (otherwise the
                                    // process never exits and the run is stuck "running"),
                                    // but it must NOT close it immediately: the CLI reacts
                                    // to a task finishing by WAKING the session in-process
                                    // for a fresh turn, and that drain event usually
                                    // arrives just BEFORE the wake turn starts. Closing on
                                    // it tears down the permission channel for the wake
                                    // turn, so every tool needing approval there fails with
                                    // "AbortError: Stream closed".
                                    //
                                    // So we DEFER: arm a short grace deadline instead of
                                    // closing. If a wake turn starts (any assistant/init/
                                    // stream activity) we disarm it below and let the wake
                                    // turn's own `result` close stdin via
                                    // `result_should_close_stdin`. If nothing comes (the
                                    // session is genuinely idle — the drain arrived after
                                    // the wake turn's result), the timer fires and closes.
                                    if drain_should_close_stdin(*live_bg_tasks, *user_turn_ended_once, *turn_active) {
                                        *drain_close_deadline =
                                            Some(tokio::time::Instant::now() + DRAIN_CLOSE_GRACE);
                                    } else {
                                        // Count went back up (a new task spawned) — cancel
                                        // any pending deferred close; the new work will
                                        // re-arm when it drains.
                                        *drain_close_deadline = None;
                                    }
                                    super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                                }
                                // Any wake-turn activity cancels a pending deferred
                                // drain-close: the turn is live, so its own `result` will
                                // close stdin once its tasks drain. Closing mid-turn here
                                // is exactly what caused "AbortError: Stream closed".
                                if is_wake_activity(v) {
                                    *drain_close_deadline = None;
                                }
                                // A Claude wake turn runs from its `system/init`, but its
                                // first content can come seconds later (thinking). Busy
                                // from here, so the snapshot stops saying the turn is done
                                // and a follow-up sent meanwhile waits in the gate for the
                                // wake turn's `result` instead of landing inside it.
                                if starts_wake_turn(engine, v, *user_turn_ended_once) {
                                    if let Some(handles) = registry
                                        .lock()
                                        .await
                                        .own_mut(&run_id, generation)
                                        .filter(|h| h.stdin.is_some() && !h.turn_gate.stopping)
                                    {
                                        handles.turn_gate.busy = true;
                                    }
                                    super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                                }
                                if is_main_turn_activity(v) {
                                    *turn_active = true;
                                    if !*gate_marked && is_main_turn_content(v) {
                                        *gate_marked = true;
                                        if let Some(handles) = registry.lock().await.own_mut(&run_id, generation) {
                                            handles.turn_gate.busy = true;
                                        }
                                        super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                                        if let Some(cst) = super::drain_watch::conductor(&app, &registry, &run_id, generation).await {
                                            // A worker's idle report no longer covers it (BG-04).
                                            if cst.is_tracked_worker(&run_id) {
                                                crate::conductor::turn_key::turn_began(&run_id);
                                            }
                                            cst.main_turn_began(&run_id);
                                        }
                                    }
                                }
                                // End the turn: closing stdin makes the sidecar's
                                // input stream close, the query finish, and the
                                // process exit so `run:done` can fire. Follow-ups
                                // continue via resume_run.
                                // The answer's finish time (`runs::turn_marks`), logged
                                // before `on_result` may start a queued prompt.
                                let end_mark = (v.get("type").and_then(|x| x.as_str()) == Some("result"))
                                    .then(|| crate::runs::turn_marks::turn_end(crate::runs::turn_marks::now_ms(), None));
                                if let Some(end_mark) = &end_mark {
                                    append_log(&log_buf, &format!("{}\n", end_mark)).await;
                                }
                                if v.get("type").and_then(|x| x.as_str()) == Some("result") {
                                    *user_turn_ended_once = drain_result::on_result(
                                        &app, &run_id, &db_pool, &registry, generation, &log_buf, &remote_bus,
                                        &project_id, &project_name, &engine, &quota_account_id, &last_model, &cli_version,
                                        v, now, *live_bg_tasks, &mut results_in_process, *user_turn_ended_once,
                                        &mut turn_active, &mut gate_marked, &mut timing, &mut queued_starts, &mut bg_last, &mut live, &mut log_file, steer_hold, warm,
                                    )
                                    .await;
                                }
                                if let Some(bus) = remote_bus.as_ref().filter(|_| !is_delta) {
                                    bus.publish_stream(|| crate::remote::RemoteRunEvent::Event {
                                        run_id: run_id.clone(),
                                        event: v.clone(),
                                    });
                                }
                                super::live_records::emit_prompts(&app, &run_id);
                                deltas.emit(v, now);
                                if let Some(p) = late_suggestion(engine, run_id, v) { let _ = app.emit(SUGGESTION_EVENT, p); }
                                if let Some(m) = &end_mark {
                                    deltas.emit(m, now);
                                }
                                if let Some(m) = super::step_marks::step_mark(v, chrono::Utc::now().timestamp_millis()) {
                                    append_log(&log_buf, &format!("{}\n", m)).await;
                                    let _ = app.emit(&format!("run:event:{}", run_id), m);
                                }
                                if session_tools.lists_changed(v) {
                                    if let Some(bus) = &remote_bus {
                                        bus.publish(crate::remote::RemoteRunEvent::ListsChanged);
                                    }
                                }
                                if session_tools.schedules_changed(v) {
                                    crate::schedules::commands::changed(app);
                                }
                                // After the `result` went out, so `run:done` never precedes it.
                                if warm.park_pending() {
                                    super::drain_warm::park(app, run_id, db_pool, registry, generation, log_buf, remote_bus, deltas, live, log_file, *unresolved_error, warm).await;
                                }
                            }
                            // ---- non-JSON line (rare) ---------------------------
                            (None, _) => {
                                append_log(&log_buf, &format!("{}\n", l)).await;
                                if let Some(bus) = &remote_bus {
                                    bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
                                        run_id: run_id.clone(),
                                        line: l.clone(),
                                        is_stderr: false,
                                    });
                                }
                                let _ = app.emit(
                                    &format!("run:output:{}", run_id),
                                    serde_json::json!({ "run_id": run_id, "line": l, "is_stderr": false }),
                                );
                            }
                        }
}

/// Main-thread turn content: what marks the run's turn begun, and what makes
/// an exit before the turn's `result` a cut turn (`drain_end::NO_RESULT`).
/// Not `system/init`: Codex sends it at start-up, before any turn.
fn is_main_turn_content(v: &Value) -> bool {
    is_main_turn_activity(v) && v.get("type").and_then(Value::as_str) != Some("system")
}

/// A Claude wake turn starting: `system/init` after the user's turn ended. Its first
/// content can take seconds (thinking), so the gate is busy from here (BG-05).
/// Not Codex: its `system/init` is a start-up line. Not before the user's turn
/// ended: that is the first turn's or a resume's start-up.
fn starts_wake_turn(engine: &str, v: &Value, user_turn_ended: bool) -> bool {
    engine == "claude"
        && user_turn_ended
        && v.get("type").and_then(Value::as_str) == Some("system")
        && v.get("subtype").and_then(Value::as_str) == Some("init")
}

/// Whether a `_puppeteer_log` level is a developer diagnostic, kept out of the
/// chat on every view (the desktop and log parser check `isDebugLogLevel`).
fn is_debug_level(level: &str) -> bool {
    level == "debug" || level == "trace"
}

/// App-wide copy of a Claude `prompt_suggestion`, sent about a second after
/// `result`. A warm park has announced `run:done` by then and the desktop dropped
/// the run's own listener; Remote keeps its one stream publish. Mirrors
/// `context_usage::APP_WIDE`.
const SUGGESTION_EVENT: &str = "run:suggestion";

fn late_suggestion(engine: &str, run_id: &str, v: &Value) -> Option<Value> {
    (engine == "claude" && v.get("type").and_then(Value::as_str) == Some("prompt_suggestion"))
        .then(|| serde_json::json!({ "run_id": run_id, "event": v }))
}

#[cfg(test)]
mod tests {
    use super::{is_debug_level, is_main_turn_content, late_suggestion, starts_wake_turn};
    use serde_json::json;

    #[test]
    fn debug_and_trace_logs_are_not_published() {
        assert!(is_debug_level("debug"));
        assert!(is_debug_level("trace"));
        for level in ["info", "warn", "error", "notice"] {
            assert!(!is_debug_level(level), "{level}");
        }
    }

    #[test]
    fn log_arm_gates_only_the_bus_publish() {
        let src = include_str!("drain_line.rs").replace("\r\n", "\n");
        let start = src.find("(Some(v), \"_puppeteer_log\") => {").unwrap();
        let arm = &src[start..start + src[start..].find("// ---- control: sidecar stderr").unwrap()];
        let append = arm.find("append_log(&log_buf, &format!(\"[log:{}] {}\\n\", level, text))").unwrap();
        let publish = arm.find("remote_bus.as_ref().filter(|_| !is_debug_level(&level))").unwrap();
        let emit = arm.find("\"level\": level").unwrap();
        assert!(append < publish && publish < emit, "log file and run:output keep every level");
        assert_eq!(arm.matches("is_debug_level").count(), 1, "only the publish is gated");
    }

    /// Only the main thread's own messages begin a turn: not Codex's start-up
    /// `system/init`, not a background subagent streaming after the parent's
    /// `result`, not the side messages that follow a `result`.
    #[test]
    fn only_main_thread_content_begins_a_turn() {
        for v in [
            json!({ "type": "assistant" }),
            json!({ "type": "user", "parent_tool_use_id": null }),
            json!({ "type": "stream_event" }),
        ] {
            assert!(is_main_turn_content(&v), "{v}");
        }
        for v in [
            json!({ "type": "system", "subtype": "init" }),
            json!({ "type": "assistant", "parent_tool_use_id": "toolu_1" }),
            json!({ "type": "stream_event", "parent_tool_use_id": "toolu_1" }),
            json!({ "type": "result" }),
            json!({ "type": "prompt_suggestion" }),
            json!({ "type": "rate_limit_event" }),
        ] {
            assert!(!is_main_turn_content(&v), "{v}");
        }
    }

    /// A Claude `system/init` after the user's turn ended starts a wake turn;
    /// nothing else does: not Codex's start-up init, not the first turn's or a
    /// resume's init, not the task-change signal or other lines.
    #[test]
    fn only_a_claude_init_after_the_user_turn_starts_a_wake_turn() {
        let init = json!({ "type": "system", "subtype": "init" });
        assert!(starts_wake_turn("claude", &init, true));
        assert!(!starts_wake_turn("codex", &init, true), "codex");
        assert!(!starts_wake_turn("claude", &init, false), "before the user turn ended");
        for v in [
            json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] }),
            json!({ "type": "system", "subtype": "status", "status": "requesting" }),
            json!({ "type": "assistant" }),
            json!({ "type": "stream_event" }),
            json!({ "type": "result" }),
        ] {
            assert!(!starts_wake_turn("claude", &v, true), "{v}");
        }
    }

    /// The wake init marks the live, non-stopping gate busy and publishes the
    /// snapshot (so `turnDone` turns false at once), before the content mark.
    #[test]
    fn wake_init_marks_the_gate_busy_and_publishes() {
        let src = include_str!("drain_line.rs").replace("\r\n", "\n");
        let start = src.find("if starts_wake_turn(engine, v, *user_turn_ended_once) {").unwrap();
        let block = &src[start..start + src[start..].find("if is_main_turn_activity(v) {").unwrap()];
        let filter = block.find(".filter(|h| h.stdin.is_some() && !h.turn_gate.stopping)").unwrap();
        let busy = block.find("handles.turn_gate.busy = true;").unwrap();
        let publish = block.find("super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;").unwrap();
        assert!(filter < busy && busy < publish, "busy only on a live gate, then publish");
        assert!(src.find("if is_wake_activity(v) {").unwrap() < start, "after the drain-close disarm");
    }

    #[test]
    fn only_claude_suggestions_go_app_wide() {
        let v = json!({ "type": "prompt_suggestion", "suggestion": "x" });
        assert_eq!(late_suggestion("claude", "r", &v), Some(json!({ "run_id": "r", "event": v })));
        assert_eq!(late_suggestion("codex", "r", &v), None);
        assert_eq!(late_suggestion("claude", "r", &json!({ "type": "result" })), None);
    }
}
