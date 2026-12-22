use super::*;

    pub(super) async fn append_log(buf: &Arc<TokioMutex<LogBuf>>, line: &str) {
        buf.lock().await.push_str(line);
    }

    // Surface a watchdog message as a log line in the run (live + log + remote).
    pub(super) async fn watchdog_line(
        app: &AppHandle,
        buf: &Arc<TokioMutex<LogBuf>>,
        bus: &Option<crate::remote::RemoteBus>,
        run_id: &str,
        level: &str,
        msg: &str,
    ) {
        let is_err = level == "error";
        append_log(buf, &format!("[log:{}] {}\n", level, msg)).await;
        if let Some(bus) = bus {
            bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
                run_id: run_id.to_string(),
                line: msg.to_string(),
                is_stderr: is_err,
            });
        }
        let _ = app.emit(
            &format!("run:output:{}", run_id),
            serde_json::json!({ "run_id": run_id, "line": msg, "is_stderr": is_err, "level": level }),
        );
    }

    // Carry out the liveness decisions: notices go to the UI as a banner with a
    // stop action (plus a log line) and to the remote bus (phone, push `stuck`);
    // reminders re-alert about an open prompt.
    pub(super) async fn apply_liveness(
        actions: Vec<LivenessAction>,
        app: &AppHandle,
        buf: &Arc<TokioMutex<LogBuf>>,
        bus: &Option<crate::remote::RemoteBus>,
        run_id: &str,
    ) {
        for action in actions {
            match action {
                LivenessAction::Notice(notice) => {
                    let msg = notice.message();
                    watchdog_line(app, buf, bus, run_id, "warn", &format!("⚠ {}", msg)).await;
                    if let Some(bus) = bus {
                        bus.publish(crate::remote::RemoteRunEvent::Attention {
                            run_id: run_id.to_string(),
                            key: notice.key(),
                            kind: Some(notice.kind().to_string()),
                            active: true,
                        });
                    }
                    let _ = app.emit(
                        &format!("run:attention:{}", run_id),
                        serde_json::json!({
                            "run_id": run_id, "key": notice.key(), "kind": notice.kind(),
                            "message": msg, "params": notice.params(), "active": true,
                        }),
                    );
                }
                LivenessAction::Clear { key } => {
                    if let Some(bus) = bus {
                        bus.publish(crate::remote::RemoteRunEvent::Attention {
                            run_id: run_id.to_string(),
                            key: key.clone(),
                            kind: None,
                            active: false,
                        });
                    }
                    let _ = app.emit(
                        &format!("run:attention:{}", run_id),
                        serde_json::json!({ "run_id": run_id, "key": key, "active": false }),
                    );
                }
                LivenessAction::RemindPermission { request_id } => {
                    let _ = app.emit(
                        &format!("run:permission_reminder:{}", run_id),
                        serde_json::json!({ "run_id": run_id, "request_id": request_id }),
                    );
                }
            }
        }
    }

#[allow(clippy::too_many_arguments)]
pub(super) async fn on_watchdog_tick(
    app: &AppHandle,
    run_id: &String,
    registry: &RunRegistry,
    generation: u64,
    log_buf: &Arc<TokioMutex<LogBuf>>,
    remote_bus: &Option<crate::remote::RemoteBus>,
    engine: &String,
    turn_active: bool,
    liveness: &mut Liveness,
    exit_deadline: &mut Option<tokio::time::Instant>,
) {
                let pending: Vec<(String, String)> = crate::runs::permission::pending_for(&run_id)
                    .into_iter()
                    .map(|p| (p.event.request_id, p.event.tool_name))
                    .collect();
                // Quiet notices are Claude only: codex emits nothing while a long
                // command runs.
                let actions = liveness.tick(
                    tokio::time::Instant::now(),
                    turn_active,
                    &pending,
                    engine == "claude",
                );
                apply_liveness(actions, &app, &log_buf, &remote_bus, &run_id).await;

                if exit_deadline.is_none() && super::drain_watch::session_over(&mut *registry.lock().await, &run_id, generation) {
                    // A parked process has no entry, yet its session goes on (`warm_idle`).
                    if !crate::runs::warm_idle::is_parked(generation) {
                        *exit_deadline = Some(tokio::time::Instant::now() + SIDECAR_EXIT_GRACE);
                    }
                }
}
