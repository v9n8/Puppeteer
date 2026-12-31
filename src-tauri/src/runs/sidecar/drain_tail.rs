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
    mut stderr_redactor: StderrRedactor,
    mut queued_starts: crate::runs::queued_turn::QueuedStarts,
    mut live: crate::runs::live_records::LiveRecords,
    mut log_file: crate::runs::log_flusher::LogFlusher,
    detached: bool,
    unresolved_error: bool,
    mid_turn: bool,
    closed_code: Option<i64>,
    closed_signal: Option<String>,
    stop_reason: Option<crate::runs::unattended::LimitStop>,
) {
    crate::runs::codex_turn_state::untrack(&run_id, generation);
    // The process has exited, so its transcript tail is on disk: mirrored.
    if let Some(changed) = crate::commands::transcript_baseline::release(&db_pool, &run_id, generation).await {
        crate::runs::log_changed::announce(&app, &run_id, &changed);
    }
    // A parked process' end was written and announced at its park.
    if crate::runs::warm_idle::take_quiet(generation) {
        drop(stdout_reader);
        drop(stderr_reader);
        crate::runs::permission::clear_pending(&run_id, generation);
        return;
    }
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
        let l = stderr_redactor.line(&l);
        append_log(&log_buf, &format!("[stderr] {}\n", l)).await;
        if let Some(bus) = &remote_bus {
            bus.publish_stream(|| crate::remote::RemoteRunEvent::Output {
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
    let facts = super::drain_end::ExitFacts {
        unresolved_error,
        mid_turn,
        closed_code,
        closed_signal: closed_signal.as_deref(),
        exit_status,
        limit_stop: stop_reason.as_ref().map(|s| s.end_reason),
    };
    let Some(end) = super::drain_end::settle(life, &registry, &db_pool, &run_id, generation, &facts, &log_path, remote_bus.as_ref()).await else {
        // A newer session owns the run: it writes, announces and ends it.
        return;
    };
    // Known only once settled (a Stop and the exit status decide it), so the
    // line gets its own flush, still before `run:done`.
    if end.end_reason == Some(super::drain_end::NO_RESULT) {
        watchdog_line(&app, &log_buf, &remote_bus, &run_id, "warn", super::drain_end::NO_RESULT_NOTICE).await;
        live.flush(&app, &run_id, &log_buf, &mut log_file, true).await;
    }
    announce_end(&app, &db_pool, &run_id, generation, &remote_bus, end.status, stop_reason.map(|s| s.text), Some(end)).await;
}

/// The run's end, told once: unread, Remote `Done`, `run:done`, the conductor,
/// session search. By the exit's tail, or by a warm park (`drain_warm`) whose
/// later exit tells nothing. `tail` is released right after `run:done`.
#[allow(clippy::too_many_arguments)]
pub(super) async fn announce_end(
    app: &AppHandle,
    db_pool: &sqlx::SqlitePool,
    run_id: &String,
    generation: u64,
    remote_bus: &Option<crate::remote::RemoteBus>,
    status: &'static str,
    stop_reason: Option<String>,
    tail: Option<super::drain_end::Settled>,
) {
    super::unread::mark_finished_unread(&app, &db_pool, &run_id).await;

    // Read from the DB, not memory: a quota stop's registry entry may already
    // be gone (`stop_local_sidecar`), while its `end_reason` was written first.
    let (role, end_reason, side_of): (Option<String>, Option<String>, Option<String>) =
        sqlx::query_as("SELECT role, end_reason, side_of_run_id FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db_pool)
            .await
            .map_err(|e| tracing::warn!(event = "run_done_meta_failed", run_id = %run_id, error = %e))
            .ok()
            .flatten()
            .unwrap_or_default();
    crate::runs::limit_resume::on_run_end(app, db_pool, run_id, end_reason.as_deref()).await;
    crate::pr_inbox::auto_done::note_turn_end(db_pool, run_id);
    crate::runs::precompact::forget_observed(&run_id);
    if let Some(bus) = remote_bus {
        bus.publish(crate::remote::RemoteRunEvent::Done {
            run_id: run_id.clone(),
            status: status.to_string(),
            worker: skips_finish_push(role.as_deref(), side_of.as_deref()),
            end_reason: end_reason.clone(),
        });
    }
    let mut done = serde_json::json!({ "run_id": run_id, "status": status, "generation": generation });
    if let Some(reason) = stop_reason {
        done["reason"] = Value::String(reason);
    }
    if let Some(end_reason) = end_reason {
        done["end_reason"] = Value::String(end_reason);
    }
    let _ = app.emit(&format!("run:done:{}", run_id), done);
    drop(tail);
    // A parked process may be taken from here: a resume waiting on it must
    // not wait for the search re-index below.
    crate::runs::warm_idle::announced(generation);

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
    crate::commands::session_search::refresh_run(db_pool, run_id).await;
}

/// A finished turn the phone push leaves out (Remote `Done.worker`), like the
/// desktop notification: a Conductor worker (only the conductor's own turn
/// counts) or a side chat (TU-09: it answers in its panel, and the phone's
/// session list hides it). Its permission prompts still push. A failed start
/// (`start_failed`) reads it too.
pub(crate) fn skips_finish_push(role: Option<&str>, side_of_run_id: Option<&str>) -> bool {
    role == Some("worker") || side_of_run_id.is_some()
}

/// Stderr text as the run log, the UI and the phone get it: the sidecar's own
/// stderr and the CLI stderr it relays (`_puppeteer_stderr`, `_puppeteer_log`)
/// can echo a key or a URL with a password.
pub(super) fn redacted_stderr(line: &str) -> String {
    crate::runs::transcript::redact(line)
}

/// Stderr arrives a line at a time, so a PEM private key spans lines and
/// `redact` alone would hide only its BEGIN line. One per stderr stream: the
/// live loop and the tail after stdout closed share it.
#[derive(Default)]
pub(super) struct StderrRedactor {
    in_key: bool,
}

impl StderrRedactor {
    pub(super) fn line(&mut self, line: &str) -> String {
        if self.in_key {
            // An END line can also open the next key (two key files printed back to back).
            self.in_key = !line.contains("-----END ") || opens_private_key(line);
            return "[redacted]".to_string();
        }
        self.in_key = opens_private_key(line);
        redacted_stderr(line)
    }
}

/// The line leaves a private-key block open: no END follows its last
/// private-key header (the header rule of `transcript::pem_block`:
/// `-----BEGIN …PRIVATE KEY…-----`, header under 80 bytes). Other headers
/// after it (a certificate) do not close it.
fn opens_private_key(line: &str) -> bool {
    line.rmatch_indices("-----BEGIN ")
        .find_map(|(i, _)| {
            let rest = &line[i + 11..];
            let h = rest.find("-----").filter(|&h| h < 69 && rest[..h].contains("PRIVATE KEY"))?;
            Some(!rest[h + 5..].contains("-----END "))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn stderr_lines_are_redacted() {
        assert_eq!(super::redacted_stderr("key sk-ant-api03-AbCdEf0123456789xyz end"), "key [redacted] end");
    }

    const BODY: [&str; 3] = ["MIIEvQIBADANBgkqhkiG9w0BAQEFAASC", "BKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj", "MgrWK7BCdw7XwUHGw0rF1Ri5dFv0Lqzb"];

    fn redact_all(lines: &[&str]) -> Vec<String> {
        let mut r = super::StderrRedactor::default();
        lines.iter().map(|l| r.line(l)).collect()
    }

    #[test]
    fn a_multi_line_private_key_is_hidden_whole() {
        let mut lines = vec!["before", "key: -----BEGIN PRIVATE KEY-----"];
        lines.extend(BODY);
        lines.extend(["-----END PRIVATE KEY-----", "after"]);
        let out = redact_all(&lines);
        assert_eq!(out.len(), lines.len());
        assert_eq!(out[0], "before");
        assert_eq!(out[1], "key: [redacted private key]");
        assert!(out[2..6].iter().all(|l| l == "[redacted]"), "{out:?}");
        assert_eq!(out[6], "after");
    }

    #[test]
    fn a_key_without_end_hides_the_rest_of_the_stream() {
        let out = redact_all(&["-----BEGIN RSA PRIVATE KEY-----", BODY[0], BODY[1], "plain text"]);
        assert_eq!(out[0], "[redacted private key]");
        assert!(out[1..].iter().all(|l| l == "[redacted]"), "{out:?}");
    }

    #[test]
    fn a_key_opened_on_the_end_line_of_the_last_stays_hidden() {
        // Two key files printed back to back, the first without a trailing newline.
        let joint = "-----END PRIVATE KEY----------BEGIN PRIVATE KEY-----";
        let out = redact_all(&["-----BEGIN PRIVATE KEY-----", BODY[0], joint, BODY[1], "-----END PRIVATE KEY-----", "after"]);
        assert!(out[1..5].iter().all(|l| l == "[redacted]"), "{out:?}");
        assert_eq!(out[5], "after");
    }

    #[test]
    fn an_open_key_followed_by_another_header_stays_hidden() {
        let out = redact_all(&["-----BEGIN PRIVATE KEY----- -----BEGIN CERTIFICATE-----", BODY[0], BODY[1], "-----END PRIVATE KEY-----", "after"]);
        assert_eq!(out[0], "[redacted private key]");
        assert!(out[1..4].iter().all(|l| l == "[redacted]"), "{out:?}");
        assert_eq!(out[4], "after");
    }

    #[test]
    fn plain_stderr_lines_are_unchanged() {
        let lines = [
            "warn: retrying in 2s",
            "one line -----BEGIN PRIVATE KEY----- abc -----END PRIVATE KEY----- done",
            "still plain",
            "-----BEGIN PUBLIC KEY-----",
            "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A",
            "-----BEGIN CERTIFICATE-----",
            "the end",
        ];
        let out = redact_all(&lines);
        let expected: Vec<String> = lines.iter().map(|l| super::redacted_stderr(l)).collect();
        assert_eq!(out, expected);
        assert_eq!(out[0], lines[0]);
        assert_eq!(out[1], "one line [redacted private key] done");
        assert_eq!(out[2..], lines[2..]);
    }

    /// Every stderr text redacts once, before the log, the phone and the UI see
    /// it: the sidecar's own stderr (while running, and the tail after exit) and
    /// the CLI stderr it relays as `_puppeteer_stderr` / `_puppeteer_log`.
    #[test]
    fn every_stderr_path_redacts_once() {
        let sidecar = include_str!("../sidecar.rs").replace("\r\n", "\n");
        assert_eq!(sidecar.matches("redacted_stderr(").count(), 0);
        assert_eq!(sidecar.matches("stderr_redactor.line(").count(), 1);
        assert!(sidecar.contains("if let Ok(Some(l)) = line {\n                    let l = stderr_redactor.line(&l);"));
        assert!(sidecar.contains("stdout_reader, stderr_reader, stderr_redactor, queued_starts,"), "the tail goes on in the same block");
        let src = include_str!("drain_tail.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub(super) async fn finish_drain(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        assert_eq!(body.matches("redacted_stderr(").count(), 2, "the helper and the redactor's call");
        assert!(body.contains("for l in trailing {\n        let l = stderr_redactor.line(&l);"));
        let line = include_str!("drain_line.rs").replace("\r\n", "\n");
        let relay = &line[..line.find("#[cfg(test)]").unwrap()];
        assert_eq!(relay.matches("redacted_stderr(").count(), 2);
        for arm in ["(Some(v), \"_puppeteer_log\") => {", "(Some(v), \"_puppeteer_stderr\") | (Some(v), \"_puppeteer_error\") => {"] {
            let body = &relay[relay.find(arm).expect(arm)..];
            let redact = body.find("let text = super::drain_tail::redacted_stderr(&text);").expect(arm);
            assert!(redact < body.find("append_log(").unwrap(), "{arm}");
        }
    }

    /// A cut turn's notice is written once, only when `settle` gave the run
    /// that reason (so never on a Stop), flushed before `run:done`; the flag
    /// comes from the drain's `gate_marked`.
    #[test]
    fn a_cut_turn_is_told_once_before_run_done() {
        let src = include_str!("drain_tail.rs");
        let body = &src[src.find("pub(super) async fn finish_drain(").unwrap()..src.find("/// The run's end, told once").unwrap()];
        assert_eq!(body.matches("NO_RESULT_NOTICE").count(), 1);
        let settle = body.find("drain_end::settle(").unwrap();
        let guard = body.find("if end.end_reason == Some(super::drain_end::NO_RESULT) {").expect("guarded by the reason");
        let notice = body.find("NO_RESULT_NOTICE").unwrap();
        let flush = notice + body[notice..].find("live.flush(").expect("flushed");
        let announce = body.find("announce_end(").unwrap();
        assert!(settle < guard && guard < notice && notice < flush && flush < announce);
        let facts = &body[body.find("ExitFacts {").unwrap()..];
        assert!(facts[..facts.find('}').unwrap()].contains("mid_turn"));
        let sidecar = include_str!("../sidecar.rs");
        let call = &sidecar[sidecar.find("drain_tail::finish_drain(").unwrap()..];
        assert!(call[..call.find(".await").unwrap()].contains("unresolved_error, gate_marked, closed_code"));
    }

    /// Why an unattended limit stopped the turn reaches the final write:
    /// both arms (time in the drain, model calls on either engine's
    /// `_puppeteer_limit_reached`) build a `LimitStop`, the tail hands its
    /// `end_reason` to `settle` and its text to `run:done`.
    #[test]
    fn a_limit_stop_reaches_the_final_write() {
        let sidecar = include_str!("../sidecar.rs");
        let arm = &sidecar[sidecar.find("_ = super::deadline::sleep_until(time_limit_at) => {").unwrap()..];
        let arm = &arm[..arm.find("stop_sidecar(").unwrap()];
        assert!(arm.contains("let stop = crate::runs::unattended::LimitStop::time(") && arm.contains("stop_reason = Some(stop);"));
        let line = include_str!("drain_line.rs");
        let arm = &line[line.find("(Some(v), \"_puppeteer_limit_reached\") => {").unwrap()..];
        let arm = &arm[..arm.find("(Some(_), \"_puppeteer_turn_failed\")").unwrap()];
        assert!(arm.contains("let stop = crate::runs::unattended::LimitStop::turns(limit);") && arm.contains("*stop_reason = Some(stop);"));
        let src = include_str!("drain_tail.rs");
        let body = &src[src.find("pub(super) async fn finish_drain(").unwrap()..src.find("/// The run's end, told once").unwrap()];
        let facts = &body[body.find("ExitFacts {").unwrap()..];
        assert!(facts[..facts.find('}').unwrap()].contains("limit_stop: stop_reason.as_ref().map(|s| s.end_reason),"));
        assert!(body.contains("stop_reason.map(|s| s.text), Some(end)).await;"));
    }

    #[test]
    fn workers_and_side_chats_skip_the_finish_push() {
        use super::skips_finish_push;
        assert!(skips_finish_push(Some("worker"), None));
        assert!(skips_finish_push(None, Some("main")));
        assert!(!skips_finish_push(None, None));
        assert!(!skips_finish_push(Some("conductor"), None));
    }

    /// A lease takes the parked process once its `run:done` is out, not after
    /// the conductor and the search re-index.
    #[test]
    fn a_park_is_announced_right_after_run_done() {
        let src = include_str!("drain_tail.rs");
        let body = &src[src.find("async fn announce_end(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        let done = body.find("app.emit(&format!(\"run:done:{}\", run_id), done)").unwrap();
        let announced = body.find("warm_idle::announced(generation)").expect("announced");
        assert!(done < announced && announced < body.find("notify_run_finished(").unwrap());
        assert!(!include_str!("drain_warm.rs").contains("warm_idle::announced("), "announced once, in announce_end");
    }

    /// Lane B's end hooks run once per run end: inside `announce_end`, which
    /// the exit and a warm park both call, never beside it.
    #[test]
    fn run_end_hooks_live_in_announce_end_only() {
        let src = include_str!("drain_tail.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        let announce = body.find("async fn announce_end(").unwrap();
        for hook in ["on_run_end(", "forget_observed("] {
            assert_eq!(body.matches(hook).count(), 1, "{hook}");
            assert!(body.find(hook).unwrap() > announce, "{hook}");
        }
    }

    /// Every drain end, a parked process' quiet one included, records the
    /// transcript baseline and lifts the hold.
    #[test]
    fn every_drain_end_releases_the_transcript_baseline() {
        let src = include_str!("drain_tail.rs");
        let body = &src[src.find("pub(super) async fn finish_drain(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        let release = body.find("transcript_baseline::release(").expect("the drain end releases");
        assert!(release < body.find("take_quiet(").unwrap());
    }

    /// Every drain end, a parked process' quiet one included, drops its Codex
    /// turn-state entry (a no-op for another generation or a Claude run).
    #[test]
    fn every_drain_end_forgets_its_codex_turn_state() {
        let src = include_str!("drain_tail.rs");
        let body = &src[src.find("pub(super) async fn finish_drain(").unwrap()..src.find("#[cfg(test)]").unwrap()];
        let untrack = body.find("crate::runs::codex_turn_state::untrack(&run_id, generation);").expect("the drain end untracks");
        assert!(untrack < body.find("take_quiet(").unwrap());
    }
}
