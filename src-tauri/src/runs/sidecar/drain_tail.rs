use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn finish_drain(
    app: AppHandle,
    run_id: String,
    db_pool: sqlx::SqlitePool,
    registry: RunRegistry,
    generation: u64,
    log_buf: Arc<TokioMutex<LogBuf>>,
    log_path: PathBuf,
    remote_bus: Option<crate::remote::RemoteBus>,
    life: crate::runs::finishing::DrainLife,
    stdout_reader: tokio::io::Lines<BufReader<ChildStdout>>,
    mut stderr_reader: tokio::io::Lines<BufReader<ChildStderr>>,
    mut queued_starts: crate::runs::queued_turn::QueuedStarts,
    mut live: crate::runs::live_records::LiveRecords,
    mut log_file: crate::runs::log_flusher::LogFlusher,
    detached: bool,
    unresolved_error: bool,
    closed_code: Option<i64>,
    closed_signal: Option<String>,
    stop_reason: Option<String>,
) {
    // Drain any trailing stderr after stdout closed — bounded: a descendant may
    // hold stderr open long after the session ended. (Skipped when we already
    // stopped waiting on the pipes.)
    let (trailing, stderr_complete) = if detached {
        (Vec::new(), true)
    } else {
        drain_trailing_lines(&mut stderr_reader, SIDECAR_EXIT_GRACE).await
    };
    if !stderr_complete {
        let pgid = registry.lock().await.own(&run_id, generation).and_then(|h| h.pgid);
        watchdog_line(
            &app,
            &log_buf,
            &remote_bus,
            &run_id,
            "warn",
            &detach_notice(pgid),
        )
        .await;
    }
    // Stop reading for good: from here on nothing is emitted for this run except
    // its `run:done` below.
    drop(stdout_reader);
    drop(stderr_reader);
    for l in trailing {
        append_log(&log_buf, &format!("[stderr] {}\n", l)).await;
        if let Some(bus) = &remote_bus {
            bus.publish(crate::remote::RemoteRunEvent::Output {
                run_id: run_id.clone(),
                line: l.clone(),
                is_stderr: true,
            });
        }
        let _ = app.emit(
            &format!("run:output:{}", run_id),
            serde_json::json!({ "run_id": run_id, "line": l, "is_stderr": true }),
        );
    }

    // Follow-ups still waiting for a turn can never start now: say so. The
    // starts in flight finish first, so their log lines make the final persist.
    let lost = queued_starts.finish().await + super::drain_end::lost_follow_ups(&mut *registry.lock().await, &run_id, generation);
    if lost > 0 {
        let notice = super::queued_turn::queued_prompts_lost_notice(lost);
        watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", &notice).await;
    }

    // Final persist + live records, before `run:done`.
    live.flush(&app, &run_id, &log_buf, &mut log_file, true).await;

    // The sidecar is gone, so any request it was blocked on can never be answered.
    crate::runs::permission::clear_pending(&run_id, generation);

    // How the sidecar process ended. stdout EOF usually lands just before the
    // exit, so poll briefly — without holding the registry lock across the wait.
    let mut exit_status: Option<std::process::ExitStatus> = None;
    for _ in 0..60 {
        let polled = super::drain_end::poll_exit(&mut *registry.lock().await, &run_id, generation);
        if let Some(status) = polled {
            exit_status = status;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // The tail (`finishing`), not the registry lock, keeps a resume's
    // `run:activated` after this `run:done`.
    let facts = super::drain_end::ExitFacts { unresolved_error, closed_code, closed_signal: closed_signal.as_deref(), exit_status };
    let Some(end) = super::drain_end::settle(life, &registry, &db_pool, &run_id, generation, &facts, &log_path).await else {
        // A newer session owns the run: it writes, announces and ends it.
        return;
    };
    super::unread::mark_finished_unread(&app, &db_pool, &run_id).await;

    // Read from the DB, not memory: a quota stop's registry entry may already
    // be gone (`stop_local_sidecar`), while its `end_reason` was written first.
    let (role, end_reason): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT role, end_reason FROM runs WHERE id = ?")
            .bind(&run_id)
            .fetch_optional(&db_pool)
            .await
            .map_err(|e| tracing::warn!(event = "run_done_meta_failed", run_id = %run_id, error = %e))
            .ok()
            .flatten()
            .unwrap_or_default();
    crate::runs::limit_resume::on_run_end(&app, &db_pool, &run_id, end_reason.as_deref()).await;
    crate::runs::precompact::forget_observed(&run_id);
    if let Some(bus) = &remote_bus {
        bus.publish(crate::remote::RemoteRunEvent::Done {
            run_id: run_id.clone(),
            status: end.status.to_string(),
            worker: role.as_deref() == Some("worker"),
            end_reason: end_reason.clone(),
        });
    }
    let mut done = serde_json::json!({ "run_id": run_id, "status": end.status, "generation": generation });
    if let Some(reason) = stop_reason {
        done["reason"] = Value::String(reason);
    }
    if let Some(end_reason) = end_reason {
        done["end_reason"] = Value::String(end_reason);
    }
    let _ = app.emit(&format!("run:done:{}", run_id), done);
    drop(end);

    // Close the conductor control loop: hand this finished run's id to the
    // conductor wake consumer (a channel send, never a direct resume). If the run
    // is a worker, the consumer auto-resumes its idle conductor so it reads the
    // result and continues without the human having to prod it; if the run is
    // itself a conductor, the consumer frees its auto-wake slot. The channel hop
    // keeps this drain future independent of `resume_run` (which spawns another
    // drain), which would otherwise make the drain's auto-traits cyclic.
    if let Some(cst) = app.try_state::<crate::conductor::ConductorState>() {
        cst.notify_run_finished(run_id.clone());
    }

    // The turn's log is final: make it findable from other sessions.
    crate::commands::session_search::refresh_run(&db_pool, &run_id).await;
}
