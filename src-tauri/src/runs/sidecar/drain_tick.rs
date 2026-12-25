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
                // Input closed (after a `result`, a refused turn, a Stop's close)
                // but the process lives on: `session_over` never fires for it. A
                // turn still running after its input closed (`end_run_input`) is
                // not a hang.
                let closed_alive = !turn_active
                    && exit_deadline.is_none()
                    && registry.lock().await.own_mut(run_id, generation)
                        .is_some_and(|h| h.stdin.is_none() && matches!(h.child.try_wait(), Ok(None)));
                if exit_overdue(&mut liveness.exit_wait, closed_alive, tokio::time::Instant::now()) {
                    watchdog_line(app, log_buf, remote_bus, run_id, "warn", EXIT_WAIT_NOTICE).await;
                }
}

/// How long a sidecar may take to exit after its input closed before the run
/// says so. It is not stopped: as with every liveness notice, only the user can
/// tell a slow MCP shutdown from a hung one.
pub(super) const EXIT_WAIT_NOTICE_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
const EXIT_WAIT_NOTICE: &str = "⚠ The session's input was closed a minute ago, but its process has not exited yet (an MCP server or a tool it started may be hanging). The run stays open until it exits; Stop ends it.";

/// `wait`: when the input was first seen closed with the process alive, and
/// whether that was told. True exactly once, [`EXIT_WAIT_NOTICE_AFTER`] later;
/// cleared when that state ends (input back on a warm adopt, process gone).
pub(super) fn exit_overdue(wait: &mut Option<(tokio::time::Instant, bool)>, closed_alive: bool, now: tokio::time::Instant) -> bool {
    if !closed_alive {
        *wait = None;
        return false;
    }
    let (since, told) = wait.get_or_insert((now, false));
    if *told || now.duration_since(*since) < EXIT_WAIT_NOTICE_AFTER {
        return false;
    }
    *told = true;
    true
}

#[cfg(test)]
mod tests {
    use super::{exit_overdue, EXIT_WAIT_NOTICE_AFTER};
    use std::time::Duration;
    use tokio::time::Instant;

    #[test]
    fn a_closed_input_with_a_live_process_is_told_once_after_a_minute() {
        let t0 = Instant::now();
        let mut wait = None;
        assert!(!exit_overdue(&mut wait, false, t0));
        assert!(wait.is_none(), "an open input starts no wait");
        assert!(!exit_overdue(&mut wait, true, t0));
        assert!(!exit_overdue(&mut wait, true, t0 + EXIT_WAIT_NOTICE_AFTER - Duration::from_secs(1)));
        assert!(exit_overdue(&mut wait, true, t0 + EXIT_WAIT_NOTICE_AFTER));
        assert!(!exit_overdue(&mut wait, true, t0 + EXIT_WAIT_NOTICE_AFTER + Duration::from_secs(15)), "told once");

        // Input back (a warm adopt) or the process gone: the wait starts over.
        assert!(!exit_overdue(&mut wait, false, t0 + Duration::from_secs(80)));
        assert!(wait.is_none());
        let t1 = t0 + Duration::from_secs(90);
        assert!(!exit_overdue(&mut wait, true, t1));
        assert!(!exit_overdue(&mut wait, true, t0 + EXIT_WAIT_NOTICE_AFTER + Duration::from_secs(60)));
        assert!(exit_overdue(&mut wait, true, t1 + EXIT_WAIT_NOTICE_AFTER));
    }

    /// The tick needs a live drain, so its wiring is checked in the source: a
    /// turn still running after `end_run_input` closed the input never counts.
    #[test]
    fn a_running_turn_never_waits_for_the_exit() {
        let src = include_str!("drain_tick.rs").replace("\r\n", "\n");
        let tick = &src[src.find("pub(super) async fn on_watchdog_tick(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        assert!(tick.contains("let closed_alive = !turn_active\n                    && exit_deadline.is_none()\n"));
        assert!(tick.contains("if exit_overdue(&mut liveness.exit_wait, closed_alive, "));
    }
}
