use super::*;

#[test]
fn plain_result_ends_the_user_turn() {
    let v = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 61, "origin": null,
    });
    assert!(result_ends_user_turn(&v));
    // Older CLIs omit the field entirely.
    let v = serde_json::json!({ "type": "result", "subtype": "success", "num_turns": 61 });
    assert!(result_ends_user_turn(&v));
}

#[test]
fn background_origin_result_does_not_end_the_user_turn() {
    // Shape seen on resume when a background shell outlived the last session.
    let v = serde_json::json!({
        "type": "result",
        "subtype": "success",
        "num_turns": 0,
        "duration_ms": 9,
        "origin": { "kind": "task-notification" },
    });
    assert!(!result_ends_user_turn(&v));
    // Any other system-initiated origin is treated the same way.
    let v = serde_json::json!({
        "type": "result", "subtype": "success", "origin": { "kind": "wakeup" },
    });
    assert!(!result_ends_user_turn(&v));
}

// The four `result` events from the run that surfaced this bug, keyed by
// (origin, live background tasks at that point) → whether stdin should close.
#[test]
fn close_gate_matches_the_real_run() {
    // Turn 2 (resume): spurious task-notification result BEFORE the user's
    // turn runs, no live tasks → must NOT close (user turn hasn't ended yet).
    let bg = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 0,
        "origin": { "kind": "task-notification" },
    });
    assert!(!result_should_close_stdin(&bg, 0, false));

    // Turn 3: real result but a docker build + 2 monitors still running →
    // the CLI will wake this session in-process, so keep stdin open.
    let with_tasks = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 14, "origin": null,
    });
    assert!(!result_should_close_stdin(&with_tasks, 3, false));

    // Turn 4: real result, all background tasks drained → close for real.
    let done = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 1, "origin": null,
    });
    assert!(result_should_close_stdin(&done, 0, false));
}

// Regression for run e075dd38: a user turn spawns background subagents, its
// own foreground `result` lands while they're still running (kept open), then
// the FINAL `result` that drains the last task is tagged
// `origin: task-notification`. Once the user turn has ended and no tasks
// remain, that task-notification result must close stdin — otherwise the
// process never exits and the run is stuck "running".
#[test]
fn task_notification_end_after_user_turn_closes() {
    // Foreground result while 2 subagents still run → keep open, but it marks
    // the user turn as ended.
    let fg = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 15, "origin": null,
    });
    assert!(result_ends_user_turn(&fg));
    assert!(!result_should_close_stdin(&fg, 2, false));

    // Final wake-up result once the last task drained → close for real.
    let wake = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 1,
        "origin": { "kind": "task-notification" },
    });
    assert!(!result_ends_user_turn(&wake));
    assert!(result_should_close_stdin(&wake, 0, /* user_turn_ended */ true));
}

// Regression: the `task-notification` wake `result` can arrive BEFORE the
// `background_tasks_changed` that clears the count. The result branch then
// sees a non-zero count and keeps stdin open, so the close must happen when
// the drain event finally brings the count to 0 — otherwise the process
// never exits and the run (e.g. a conductor worker) is stuck "running".
#[test]
fn drain_after_wake_result_closes_when_count_hits_zero() {
    // User turn already ended earlier in this sidecar.
    let user_turn_ended = true;

    // Wake result arrives while the drain event is still in flight (count 1).
    let wake = serde_json::json!({
        "type": "result", "subtype": "success", "num_turns": 1,
        "origin": { "kind": "task-notification" },
    });
    assert!(!result_should_close_stdin(&wake, 1, user_turn_ended));

    // The delayed `background_tasks_changed` drains the last task → close now.
    assert!(drain_should_close_stdin(0, user_turn_ended, false));

    // A leftover task draining BEFORE the user's turn (resume) must NOT close.
    assert!(!drain_should_close_stdin(
        0, /* user_turn_ended */ false, false
    ));
    // Tasks still live never close on drain.
    assert!(!drain_should_close_stdin(2, user_turn_ended, false));
}

// Regression for run ab0c13b1: publishing an artifact auto-arms an `ambient`
// watcher that lives as long as the process. It must not hold stdin open
// after the user's turn ends, or the run stays "running" forever.
#[test]
fn ambient_artifact_watch_does_not_block_close() {
    let tasks = serde_json::json!([{
        "task_id": "saj02595w", "task_type": "monitor_ws",
        "description": "live updates for artifact (auto-armed on publish)",
        "ambient": true,
    }]);
    let live = count_blocking_bg_tasks(&tasks);
    assert_eq!(live, 0);
    let done = serde_json::json!({
        "type": "result", "subtype": "success", "stop_reason": "end_turn",
    });
    assert!(result_should_close_stdin(&done, live, false));
}

#[test]
fn non_ambient_task_beside_ambient_keeps_stdin_open() {
    let tasks = serde_json::json!([
        { "task_id": "a", "task_type": "monitor_ws", "ambient": true },
        { "task_id": "b", "task_type": "local_bash" },
    ]);
    let live = count_blocking_bg_tasks(&tasks);
    assert_eq!(live, 1);
    let done = serde_json::json!({ "type": "result", "subtype": "success" });
    assert!(!result_should_close_stdin(&done, live, false));
}

#[test]
fn tasks_without_ambient_field_still_count() {
    let tasks = serde_json::json!([
        { "task_id": "a", "task_type": "local_bash" },
        { "task_id": "b", "task_type": "local_agent", "ambient": false },
    ]);
    assert_eq!(count_blocking_bg_tasks(&tasks), 2);
}

// Regression: a follow-up turn on a live sidecar (an earlier turn already
// ended, so `user_turn_ended` is true) whose background task drains while the
// turn is still running (foreground tool in flight). Arming the close here
// shut stdin mid-turn and the next tool needing approval hung with no prompt.
#[test]
fn drain_mid_turn_does_not_close() {
    assert!(!drain_should_close_stdin(0, true, /* turn_active */ true));
}

// Regression: the sidecar exits (and is reaped, so `child.id()` is None) while
// a descendant that inherited its stdout/stderr keeps the pipes open. The
// drain must reach teardown anyway — bounded reads, then a detach notice
// naming the group — WITHOUT killing the descendant.
#[cfg(unix)]
#[tokio::test]
async fn teardown_detaches_from_descendant_holding_pipes() {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c")
        .arg("echo last-line >&2; sleep 30 & exit 0")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_process_group(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let pgid = child.id();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    assert!(child.wait().await.unwrap().success());
    assert_eq!(child.id(), None, "reaped child has no id any more");

    let grace = std::time::Duration::from_millis(300);
    let started = std::time::Instant::now();
    let (out, out_eof) = drain_trailing_lines(&mut stdout, grace).await;
    let (err, err_eof) = drain_trailing_lines(&mut stderr, grace).await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "reads are bounded"
    );
    assert!(
        out.is_empty() && !out_eof,
        "stdout still held → no EOF, but we returned"
    );
    assert_eq!(
        err,
        vec!["last-line".to_string()],
        "trailing output is kept"
    );
    assert!(!err_eof);

    let notice = detach_notice(pgid);
    assert!(
        notice.contains(&format!("kill -TERM -{}", pgid.unwrap())),
        "{notice}"
    );
    // Nothing was killed: the descendant is still running.
    assert!(process_group_alive(pgid.unwrap()));

    // Test cleanup only (the drain never does this).
    kill_process_group(pgid.unwrap());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!process_group_alive(pgid.unwrap()));
    // Original group gone (e.g. the holder did setsid()): still a visible
    // notice, just without a group to kill.
    let gone = detach_notice(pgid);
    assert!(
        gone.starts_with("⚠") && !gone.contains("kill -TERM"),
        "{gone}"
    );
    assert!(!detach_notice(None).contains("kill -TERM"));
}

// The holder escaped the session's process group (setsid): the original
// group is gone, yet the pipe is still held. Detaching must still notify.
#[cfg(unix)]
#[tokio::test]
async fn detach_notice_when_holder_left_the_group() {
    let pid_file = std::env::temp_dir().join(format!("puppeteer-setsid-{}", uuid::Uuid::new_v4()));
    let mut cmd = tokio::process::Command::new("sh");
    // The holder starts a new session, so it is no longer in our process
    // group (perl's POSIX::setsid is a portable setsid), records its pid,
    // then becomes `sleep` while still holding our stdout.
    cmd.arg("-c")
        .arg("perl -e 'use POSIX qw(setsid); setsid(); open(F, \">$ENV{PIDF}\"); print F $$; close F; exec @ARGV' sleep 30 & exit 0")
        .env("PIDF", &pid_file)
        .stdout(std::process::Stdio::piped());
    detach_process_group(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let pgid = child.id();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(child.wait().await.unwrap().success());
    // Poll rather than sleep a fixed time: perl may not have written its pid
    // yet on a slow CI runner (the file can also exist but still be empty).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let holder: i32 = loop {
        let pid = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse().ok());
        match pid {
            Some(pid) => break pid,
            None if std::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await
            }
            None => panic!("holder never wrote its pid to {}", pid_file.display()),
        }
    };

    let (_, eof) =
        drain_trailing_lines(&mut stdout, std::time::Duration::from_millis(300)).await;
    assert!(!eof, "the escaped holder keeps stdout open");
    assert!(
        !process_group_alive(pgid.unwrap()),
        "original group is gone"
    );
    let notice = detach_notice(pgid);
    assert!(
        notice.starts_with("⚠") && !notice.contains("kill -TERM"),
        "{notice}"
    );
    // Detaching killed nothing: the holder is still alive.
    assert_eq!(unsafe { libc::kill(holder, 0) }, 0);

    // Test cleanup only.
    unsafe {
        libc::kill(holder, libc::SIGKILL);
    }
    let _ = std::fs::remove_file(&pid_file);
    drop(stdout);
}

// `ExitStatus::from_raw` takes a Unix wait status (signals included).
#[cfg(unix)]
#[test]
fn final_status_rules() {
    use std::os::unix::process::ExitStatusExt;
    let ok = Some(std::process::ExitStatus::from_raw(0));
    let exit1 = Some(std::process::ExitStatus::from_raw(1 << 8));
    let sigkill = Some(std::process::ExitStatus::from_raw(9));
    assert_eq!(final_run_status(false, false, None, None, ok), "done");
    assert_eq!(final_run_status(false, false, None, None, None), "done");
    assert_eq!(final_run_status(false, false, Some(0), None, ok), "done");
    assert_eq!(final_run_status(false, true, None, None, ok), "failed");
    assert_eq!(final_run_status(false, false, None, None, exit1), "failed");
    assert_eq!(
        final_run_status(false, false, None, None, sigkill),
        "failed"
    );
    // `_puppeteer_closed { code: 1 }` (e.g. codex app-server exited 1): failed even
    // when the process itself exited cleanly or was left running (detached).
    assert_eq!(final_run_status(false, false, Some(1), None, ok), "failed");
    assert_eq!(
        final_run_status(false, false, Some(1), None, None),
        "failed"
    );
    // `_puppeteer_closed { code: null, signal: "SIGTERM" }` (codex killed by a
    // signal): failed, even if the process exit itself looked clean.
    assert_eq!(
        final_run_status(false, false, None, Some("SIGTERM"), ok),
        "failed"
    );
    assert_eq!(
        final_run_status(false, false, None, Some("SIGTERM"), None),
        "failed"
    );
    // A user cancel is never relabelled.
    assert_eq!(
        final_run_status(true, true, Some(1), Some("SIGKILL"), exit1),
        "cancelled"
    );
}

#[test]
fn context_usage_becomes_a_tagged_log_record() {
    let event = serde_json::json!({
        "type": "_puppeteer_context_usage",
        "totalTokens": 65500, "maxTokens": 200000,
        "categories": { "mcp_tools": 9000, "mcp_tools_deferred": 20000 },
        "memoryFiles": { "count": 2, "tokens": 1500 },
    });
    let record = context_usage::record(&event, "claude", None).unwrap();
    assert_eq!(
        record,
        serde_json::json!({
            "type": "context_usage", "engine": "claude",
            "totalTokens": 65500, "maxTokens": 200000,
            "categories": { "mcp_tools": 9000, "mcp_tools_deferred": 20000 },
            "memoryFiles": { "count": 2, "tokens": 1500 },
        })
    );
    // One line that `grep '"type":"context_usage"'` finds.
    let line = record.to_string();
    assert!(line.contains(r#""type":"context_usage""#) && !line.contains('\n'), "{line}");
}

#[test]
fn ready_capability_detection() {
    let ready = serde_json::json!({ "type": "_puppeteer_ready", "capabilities": { "heartbeat_ms": 30000 } });
    assert!(ready_declares_heartbeat(&ready));
    assert!(!ready_declares_heartbeat(
        &serde_json::json!({ "type": "_puppeteer_ready" })
    ));
}

// Background subagents stream after the parent's `result`; only main-thread
// content (or a fresh init) marks the parent turn active.
#[test]
fn subagent_messages_are_not_main_turn_activity() {
    let sub = serde_json::json!({
        "type": "assistant", "parent_tool_use_id": "toolu_01CDnJDdZrRyPtWw6Eb3ujjS",
        "message": { "content": [] },
    });
    assert!(is_wake_activity(&sub));
    assert!(!is_main_turn_activity(&sub));

    let main =
        serde_json::json!({ "type": "assistant", "parent_tool_use_id": null, "message": {} });
    assert!(is_main_turn_activity(&main));
    let main_no_field = serde_json::json!({ "type": "user", "message": {} });
    assert!(is_main_turn_activity(&main_no_field));
    let init = serde_json::json!({ "type": "system", "subtype": "init" });
    assert!(is_main_turn_activity(&init));
    let progress = serde_json::json!({ "type": "system", "subtype": "task_progress" });
    assert!(!is_main_turn_activity(&progress));
    let drain = serde_json::json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] });
    assert!(!is_main_turn_activity(&drain));
}

// Codex has no spawning tool-use id per thread: the sidecar marks a sub-agent
// thread's lines `foreign_thread` instead, and a late one must not reopen the
// finished main turn.
#[test]
fn codex_sub_agent_lines_are_not_main_turn_activity() {
    let text = serde_json::json!({
        "type": "assistant", "foreign_thread": true,
        "message": { "role": "assistant", "content": [{ "type": "text", "text": "Verification: FAIL" }] },
    });
    assert!(!is_main_turn_activity(&text));
    let result = serde_json::json!({
        "type": "user", "foreign_thread": true,
        "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "k8", "content": "" }] },
    });
    assert!(!is_main_turn_activity(&result));

    let main = serde_json::json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [{ "type": "text", "text": "Done." }] },
    });
    assert!(is_main_turn_activity(&main));
    let unmarked = serde_json::json!({ "type": "user", "foreign_thread": false, "message": {} });
    assert!(is_main_turn_activity(&unmarked));
}

// Deferred drain-close (fix for "AbortError: Stream closed"): when a background
// task drains to 0, the drain event often arrives just BEFORE the CLI's
// in-process wake-up turn starts. Closing stdin on it kills that turn's
// permission channel. So the drain now only ARMS a grace deadline; any wake-turn
// activity disarms it (the wake turn's own `result` closes instead), and the
// timer closes only if the session stays idle. `is_wake_activity` is the disarm
// signal — it must fire for turn content but NOT for the drain event itself.
#[test]
fn only_stream_events_are_partial_deltas() {
    assert!(is_partial_delta(&serde_json::json!({ "type": "stream_event" })));
    assert!(!is_partial_delta(&serde_json::json!({ "type": "assistant" })));
    assert!(!is_partial_delta(&serde_json::json!({ "type": "result" })));
}

#[test]
fn wake_activity_disarms_but_drain_signal_does_not() {
    // Wake-turn content → disarm.
    assert!(is_wake_activity(&serde_json::json!({ "type": "assistant" })));
    assert!(is_wake_activity(&serde_json::json!({ "type": "user" })));
    assert!(is_wake_activity(&serde_json::json!({ "type": "stream_event" })));
    assert!(is_wake_activity(
        &serde_json::json!({ "type": "system", "subtype": "init" })
    ));

    // The drain signal itself is `type: system` too, but must NOT disarm —
    // otherwise it would cancel the very deadline it just armed.
    assert!(!is_wake_activity(&serde_json::json!({
        "type": "system", "subtype": "background_tasks_changed", "tasks": []
    })));
    // A `result` is handled by its own close gate, not by the disarm path.
    assert!(!is_wake_activity(&serde_json::json!({ "type": "result" })));
}
