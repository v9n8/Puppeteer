use super::*;

    // UX-14: show a session stopped at the quota block tier its reason live
    // (`quota_stop` already wrote it into that session's log).
    pub(super) fn quota_stop_notice(app: &AppHandle, bus: &Option<crate::remote::RemoteBus>, run_id: &str, msg: &str) {
        if let Some(bus) = bus {
            bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
                run_id: run_id.to_string(),
                line: msg.to_string(),
                is_stderr: false,
            });
        }
        let _ = app.emit(
            &format!("run:output:{}", run_id),
            serde_json::json!({ "run_id": run_id, "line": msg, "is_stderr": false, "level": "warn" }),
        );
    }

#[allow(clippy::too_many_arguments)]
pub(super) async fn on_result(
    app: &AppHandle,
    run_id: &String,
    db_pool: &sqlx::SqlitePool,
    registry: &RunRegistry,
    generation: u64,
    log_buf: &Arc<TokioMutex<LogBuf>>,
    remote_bus: &Option<crate::remote::RemoteBus>,
    project_id: &String,
    project_name: &String,
    engine: &String,
    quota_account_id: &Option<String>,
    last_model: &Option<String>,
    cli_version: &Option<String>,
    v: &Value,
    now: tokio::time::Instant,
    live_bg_tasks: usize,
    results_in_process: &mut usize,
    mut user_turn_ended_once: bool,
    turn_active: &mut bool,
    gate_marked: &mut bool,
    timing: &mut TurnTiming,
    queued_starts: &mut crate::runs::queued_turn::QueuedStarts,
    mut bg_last: &mut Option<crate::runs::bg_tasks::BgSnapshot>,
    live: &mut crate::runs::live_records::LiveRecords,
    mut log_file: &mut crate::runs::log_flusher::LogFlusher,
    steer_hold: &mut Option<tokio::time::Instant>,
    warm: &mut super::drain_warm::Warm,
) -> bool {
                                    crate::runs::precompact::on_turn_end(app, db_pool, run_id, engine, v).await;
                                    let usage_recorded = capture_usage(
                                        &db_pool, &run_id, &project_id, &project_name,
                                        &engine, last_model.as_deref(), cli_version.as_deref(),
                                        *results_in_process, v,
                                    )
                                    .await;
                                    *results_in_process += 1;
                                    if usage_recorded {
                                        let _ = app.emit(
                                            "budget_status_updated",
                                            serde_json::json!({ "run_id": run_id }),
                                        );
                                    }
                                    if engine == "claude" {
                                        crate::runs::auto_title::refresh_claude_later(app, db_pool, run_id);
                                    }
                                    // …but ONLY when this result truly ends the
                                    // session's work. Two cases must NOT close it,
                                    // or the permission channel dies mid-turn and
                                    // tools fail with "AbortError: Stream closed":
                                    //   1. a `result` the user never asked for (a
                                    //      resumed session's leftover background
                                    //      task) — see `result_ends_user_turn`;
                                    //   2. a `result` emitted while background tasks
                                    //      are still running — the CLI keeps the
                                    //      session alive and wakes it in-process
                                    //      when a task finishes.
                                    // The run stays "running" until the last task
                                    // drains; follow-ups then go to this same live
                                    // sidecar rather than a resume.
                                    *turn_active = false;
                                    *gate_marked = false;
                                    if result_ends_user_turn(v) {
                                        user_turn_ended_once = true;
                                        // Taken before a queued follow-up goes out
                                        // below and marks its own prompt.
                                        let prompt_at = registry
                                            .lock()
                                            .await
                                            .own_mut(&run_id, generation)
                                            .and_then(|h| h.turn_gate.prompt_at.take());
                                        let record = timing.finish(now.into_std(), prompt_at, &engine);
                                        tracing::info!(target: "puppeteer::turn_timing", run_id = %run_id, timing = %record);
                                        append_log(&log_buf, &format!("{}\n", record)).await;
                                    } else {
                                        timing.skip_turn();
                                    }
                                    // A Stop waited for this turn to end (AC-13):
                                    // close the session, start nothing queued.
                                    let stopping = registry
                                        .lock()
                                        .await
                                        .own_mut(&run_id, generation)
                                        .is_some_and(|h| h.turn_gate.stop_turn_ended());
                                    // A follow-up sent during this turn starts now,
                                    // as a turn of its own: keep the session open.
                                    // Not on a leftover task's `result` landing
                                    // before the user's turn ended: that turn is
                                    // still running.
                                    if user_turn_ended_once {
                                        if let Some(handles) = registry.lock().await.own_mut(&run_id, generation) {
                                            handles.turn_gate.turn_ended_at = Some(crate::conductor::turn_key::stamp());
                                        }
                                    }
                                    let next_turn = !stopping
                                        && user_turn_ended_once
                                        && queued_starts.start_queued_turn(&db_pool, &registry, &run_id, generation).await;
                                    let closing = stopping
                                        || (!next_turn && result_should_close_stdin(v, live_bg_tasks, user_turn_ended_once)
                                            && !super::codex_plan_mode::holds_open(&run_id, generation));
                                    // Held open only for a Codex plan review: say so in the
                                    // log, once per review, so a resume after the app closed
                                    // does not call the finished plan turn cut off. A review
                                    // pending while background tasks run gets no mark.
                                    if !closing && !next_turn && result_should_close_stdin(v, live_bg_tasks, user_turn_ended_once) {
                                        if let Some(line) = crate::runs::plan_review_mark::first_hold(run_id, generation, chrono::Utc::now()) {
                                            append_log(&log_buf, &line).await;
                                        }
                                    }
                                    // A Claude steer taken as the turn ended runs as a
                                    // turn of its own: keep the session open for it.
                                    let held = engine == "claude" && crate::runs::steer_turns::hold_at_result(registry, run_id, generation, closing).await;
                                    let closing = closing && !held;
                                    *steer_hold = held.then_some(now + crate::runs::steer_turns::STEER_TURN_GRACE);
                                    if closing {
                                        let mut reg = registry.lock().await;
                                        if let Some(handles) = reg.own_mut(&run_id, generation) {
                                            // Kept for a warm park when the turn qualifies (`drain_warm`).
                                            warm.close_or_hold(handles.stdin.take(), engine, v, stopping, generation);
                                        }
                                    } else if !next_turn
                                        && !held
                                        && crate::runs::account_switch::stop_if_switched(&db_pool, &registry, &run_id, generation).await
                                            == crate::runs::account_switch::SwitchOutcome::Restarted
                                    {
                                        // Switched to another account during the turn (RT-04):
                                        // the sidecar is stopped; the next message resumes.
                                    } else if let Some(cst) = super::drain_watch::conductor(&app, &registry, &run_id, generation).await {
                                        // A conductor's turn ended but its sidecar stays
                                        // alive (e.g. a backgrounded Bash), so `run:done`
                                        // won't fire. Signal the turn end on the wake
                                        // channel so a wake a worker deferred meanwhile is
                                        // delivered to the live sidecar instead of lost.
                                        // (When stdin closes, `run:done` covers it.)
                                        // A worker's turn ended the same way (BG-04): its
                                        // conductor is woken now, not at the exit. Which
                                        // event goes, and when none does:
                                        // `idle::turn_end`.
                                        let end = idle::turn_end(next_turn || held, user_turn_ended_once, cst.is_tracked_worker(&run_id), cst.session(&run_id).is_some());
                                        if end == idle::TurnEnd::WorkerIdle {
                                            // The nudge reads the worker's reply from its log file.
                                            live.flush(&app, &run_id, &log_buf, &mut log_file, false).await;
                                            cst.notify_worker_turn_ended(run_id.clone());
                                        } else if end == idle::TurnEnd::ConductorTurnEnded {
                                            cst.notify_conductor_turn_ended(run_id.clone());
                                        }
                                    }
                                    super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;
                                    // This turn's usage is now recorded. Re-check
                                    // the global budget; if it tipped over, tell
                                    // the UI to lock the composer so the next turn
                                    // (resume / follow-up) can't be started.
                                    if let Ok(status) =
                                        crate::commands::stats::guard_status(&db_pool, &engine, quota_account_id.as_deref()).await
                                    {
                                        if status.is_over {
                                            let _ = app.emit(
                                                &format!("run:budget_exceeded:{}", run_id),
                                                serde_json::json!({
                                                    "run_id": run_id,
                                                    "source": status.source,
                                                    "percent": status.percent,
                                                }),
                                            );
                                        }
                                        // Opt-in: also stop the sessions still running on
                                        // this quota. This one is spared when its session
                                        // is closing anyway: its turn has just ended.
                                        crate::runs::quota_stop::on_guard_status(
                                            &registry, &db_pool, &engine, quota_account_id.as_deref(), &status,
                                            closing.then_some(run_id.as_str()),
                                            |id, msg| quota_stop_notice(&app, &remote_bus, id, msg),
                                        )
                                        .await;
                                    }
    user_turn_ended_once
}

#[cfg(test)]
mod tests {
    /// Every `result` clears the turn's content flag: a run that streamed and
    /// then ended its turn would otherwise read as cut (`drain_end::NO_RESULT`).
    #[test]
    fn every_result_clears_the_cut_turn_flag() {
        let src = include_str!("drain_result.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub(super) async fn on_result(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        let body = &body[body.find(") -> bool {").unwrap() + ") -> bool {".len()..];
        let before = &body[..body.find("*gate_marked = false;").expect("reset on result")];
        assert!(!before.contains("return"), "no exit before the reset");
        assert_eq!(before.matches('{').count(), before.matches('}').count(), "not inside a branch");
    }

    /// A `result` the drain leaves open only for a Codex plan review writes the
    /// review's mark (`runs::plan_review_mark`), after the unchanged decision.
    #[test]
    fn the_drain_marks_a_session_held_for_a_plan_review() {
        let src = include_str!("drain_result.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub(super) async fn on_result(").expect("on_result")..src.find("#[cfg(test)]").expect("tests")];
        let decide = body.find("let closing = stopping\n").expect("the close decision");
        let held = body.find("&& !super::codex_plan_mode::holds_open(&run_id, generation));").expect("held for a review");
        let guard = body
            .find("if !closing && !next_turn && result_should_close_stdin(v, live_bg_tasks, user_turn_ended_once) {")
            .expect("the plan review branch");
        assert!(decide < held && held < guard, "after the decision");
        let block = &body[guard..];
        let block = &block[..block.find("\n                                    }\n").expect("end of the branch")];
        let mark = block.find("plan_review_mark::first_hold(").expect("marks once per review");
        assert!(mark < block.find("append_log(").expect("into the log"));
        assert!(guard < body.find("let held = engine == \"claude\"").expect("steer hold"), "before the steer hold rebinds `closing`");
    }

    /// The deferred drain-close (the last background task drained) does not
    /// withdraw a Codex plan review the `result` left waiting for its answer.
    #[test]
    fn the_deferred_drain_close_keeps_a_held_plan_review() {
        let src = include_str!("../sidecar.rs").replace("\r\n", "\n");
        assert!(src.contains(
            "if drain_should_close_stdin(live_bg_tasks, user_turn_ended_once, turn_active)\n                    && !super::codex_plan_mode::holds_open(&run_id, generation)\n                {"
        ));
    }
}
