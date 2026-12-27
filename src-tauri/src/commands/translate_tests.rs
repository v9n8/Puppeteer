use super::*;

#[tokio::test]
async fn only_the_selection_bar_follows_its_switch() {
    let db = crate::slack_threads::tests::memory_db().await;
    assert_eq!(require_source(&db, Some(SELECTION_SOURCE)).await, Ok(()), "on by default");
    crate::commands::settings::set_setting(&db, "feature.text_tools.selection.translate", "false")
        .await
        .unwrap();
    assert_eq!(
        require_source(&db, Some(SELECTION_SOURCE)).await,
        Err("feature_disabled: text_tools.selection.translate".to_string())
    );
    // Calendar sends no source.
    assert_eq!(require_source(&db, None).await, Ok(()));
    crate::commands::settings::set_setting(&db, "feature.text_tools", "false").await.unwrap();
    assert!(require_source(&db, Some(SELECTION_SOURCE)).await.is_err(), "module off");
    assert_eq!(require_source(&db, None).await, Ok(()));
}

#[test]
fn reaper_spares_busy_and_fresh_sidecars() {
    let fresh = Duration::from_secs(5);
    let stale = IDLE_RECYCLE + Duration::from_secs(1);
    // Turns in flight: never reaped, whatever else holds.
    assert!(!should_reap(true, 1, 12, 12, stale));
    assert!(!should_reap(false, 1, 0, 12, stale));
    // Idle, fresh, under budget: kept warm.
    assert!(!should_reap(true, 0, 0, 12, fresh));
    assert!(!should_reap(true, 0, 3, 12, fresh));
}

#[test]
fn reaper_frees_idle_spent_or_dead_sidecars() {
    let fresh = Duration::from_secs(5);
    let stale = IDLE_RECYCLE + Duration::from_secs(1);
    // Prewarmed but never used, or used and then left alone.
    assert!(should_reap(true, 0, 0, 12, stale));
    assert!(should_reap(true, 0, 4, 12, stale));
    // Codex (budget 1) right after its single turn.
    assert!(should_reap(true, 0, 1, 1, fresh));
    // Dead process.
    assert!(should_reap(false, 0, 0, 12, fresh));
}

#[test]
fn session_options_are_tool_less() {
    let o = session_options("  ", "/tmp");
    assert_eq!(o["noTools"], true);
    assert_eq!(o["permissionMode"], "dontAsk");
    assert_eq!(o["allowedTools"], serde_json::json!([]));
    assert!(o.get("mcpServers").is_none());
    assert_eq!(o["model"], "haiku");
    assert_eq!(o["cwd"], "/tmp");
    assert_eq!(session_options(" sonnet ", "/tmp")["model"], "sonnet");
    // Never auto-approve: bypass would skip every permission check.
    assert!(!o.to_string().contains("bypassPermissions"));
}

fn delta(text: &str) -> String {
    serde_json::json!({
        "type": "stream_event",
        "event": { "delta": { "type": "text_delta", "text": text } }
    })
    .to_string()
}

fn assistant(text: &str) -> String {
    serde_json::json!({
        "type": "assistant",
        "message": { "content": [{ "type": "text", "text": text }] }
    })
    .to_string()
}

/// Queue `turns` (each with a channel), drain `lines` from an in-memory
/// reader, and return the receivers plus every emitted (turn, event).
async fn drive(
    turns: &[u64],
    lines: &[String],
) -> (
    Vec<UnboundedReceiver<TurnEvent>>,
    Vec<(u64, TurnEvent)>,
    bool,
) {
    let routing = Arc::new(TokioMutex::new(TurnRouting::default()));
    let mut rxs = Vec::new();
    for &t in turns {
        let (tx, rx) = unbounded_channel();
        routing.lock().await.queue.push_back((t, Some(tx)));
        rxs.push(rx);
    }
    let alive = Arc::new(AtomicBool::new(true));
    let input = lines.join("\n").into_bytes();
    let mut emitted = Vec::new();
    drain_lines(&input[..], routing, alive.clone(), |turn, ev| {
        emitted.push((turn, ev.clone()))
    })
    .await;
    (rxs, emitted, alive.load(Ordering::SeqCst))
}

fn collect(rx: &mut UnboundedReceiver<TurnEvent>) -> Vec<TurnEvent> {
    let mut v = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        v.push(ev);
    }
    v
}

#[tokio::test]
async fn drain_delivers_chunks_then_done_to_the_front_turn() {
    let lines = vec![
        "not json".to_string(),
        delta("Xin "),
        delta("chào"),
        assistant("Xin chào"),
        r#"{"type":"result"}"#.to_string(),
        delta("Hi"),
        assistant("Hi"),
        r#"{"type":"result"}"#.to_string(),
    ];
    let (mut rxs, emitted, alive) = drive(&[1, 2], &lines).await;
    assert_eq!(
        collect(&mut rxs[0]),
        vec![
            TurnEvent::Chunk("Xin ".into()),
            TurnEvent::Chunk("chào".into()),
            TurnEvent::Done("Xin chào".into()),
        ]
    );
    assert_eq!(
        collect(&mut rxs[1]),
        vec![TurnEvent::Chunk("Hi".into()), TurnEvent::Done("Hi".into())]
    );
    // The same events are emitted (for the Tauri UI), tagged by turn.
    assert_eq!(emitted.len(), 5);
    assert_eq!(emitted[2], (1, TurnEvent::Done("Xin chào".into())));
    assert_eq!(emitted[4], (2, TurnEvent::Done("Hi".into())));
    // stdout closed afterwards → handle marked dead, nothing left to fail.
    assert!(!alive);
}

#[tokio::test]
async fn drain_reports_sidecar_error_at_result() {
    let lines = vec![
        delta("partial"),
        r#"{"type":"_puppeteer_error","error":"boom"}"#.to_string(),
        r#"{"type":"result"}"#.to_string(),
    ];
    let (mut rxs, _, _) = drive(&[7], &lines).await;
    assert_eq!(
        collect(&mut rxs[0]),
        vec![
            TurnEvent::Chunk("partial".into()),
            TurnEvent::Error("boom".into()),
        ]
    );
}

/// The sidecar's error text is the CLI's and can echo a key; the Translate UI
/// gets it both at a turn's `result` and when the session closes with turns pending.
#[tokio::test]
async fn drain_redacts_the_sidecar_error_text() {
    let error = r#"{"type":"_puppeteer_error","error":"auth failed: sk-ant-api03-AbCdEf0123456789xyz"}"#;
    let lines = vec![
        error.to_string(),
        r#"{"type":"result"}"#.to_string(),
        error.to_string(),
        r#"{"type":"_puppeteer_closed"}"#.to_string(),
    ];
    let (mut rxs, emitted, _) = drive(&[1, 2], &lines).await;
    let redacted = TurnEvent::Error("auth failed: [redacted]".into());
    assert_eq!(collect(&mut rxs[0]), vec![redacted.clone()]);
    assert_eq!(collect(&mut rxs[1]), vec![redacted.clone()]);
    assert_eq!(emitted, vec![(1, redacted.clone()), (2, redacted)]);
}

#[tokio::test]
async fn drain_fails_pending_turns_when_stdout_closes() {
    let lines = vec![
        delta("a"),
        r#"{"type":"_puppeteer_closed"}"#.to_string(),
        delta("ignored"),
    ];
    let (mut rxs, emitted, alive) = drive(&[1, 2], &lines).await;
    assert_eq!(
        collect(&mut rxs[0]),
        vec![
            TurnEvent::Chunk("a".into()),
            TurnEvent::Error(ERR_SESSION_ENDED.into()),
        ]
    );
    assert_eq!(
        collect(&mut rxs[1]),
        vec![TurnEvent::Error(ERR_SESSION_ENDED.into())]
    );
    assert_eq!(emitted.len(), 3);
    assert!(!alive);
}

#[test]
fn dropped_receiver_does_not_break_routing() {
    let mut r = TurnRouting::default();
    let (tx, rx) = unbounded_channel();
    drop(rx);
    r.queue.push_back((1, Some(tx)));
    r.queue.push_back((2, None));
    let (out, stop) = route_message(&mut r, &serde_json::from_str(&delta("x")).unwrap());
    assert!(!stop);
    assert_eq!(out, vec![(1, TurnEvent::Chunk("x".into()))]);
    let empty_result: Value = serde_json::json!({ "type": "result" });
    let (out, _) = route_message(&mut r, &empty_result);
    assert_eq!(out, vec![(1, TurnEvent::Error(ERR_EMPTY_RESULT.into()))]);
    assert_eq!(r.queue.len(), 1);
}

#[test]
fn a_metered_turn_gets_its_own_result_message() {
    let mut r = TurnRouting::default();
    let (tx, _rx) = unbounded_channel();
    let (sink, mut result) = oneshot::channel();
    r.queue.push_back((1, None));
    r.queue.push_back((2, Some(tx)));
    r.result_sinks.insert(2, sink);
    let first = serde_json::json!({ "type": "result", "total_cost_usd": 0.5 });
    route_message(&mut r, &serde_json::from_str(&assistant("a")).unwrap());
    route_message(&mut r, &first);
    assert!(result.try_recv().is_err(), "turn 1's result is not turn 2's");
    let second = serde_json::json!({ "type": "result", "total_cost_usd": 0.01 });
    route_message(&mut r, &serde_json::from_str(&assistant("b")).unwrap());
    route_message(&mut r, &second);
    assert_eq!(result.try_recv().unwrap(), second);
    assert!(r.result_sinks.is_empty());

    // The sidecar dies first: the sink is dropped, its receiver errors.
    let (sink, mut result) = oneshot::channel();
    r.queue.push_back((3, None));
    r.result_sinks.insert(3, sink);
    fail_pending(&mut r);
    assert!(result.try_recv().is_err());
    assert!(r.result_sinks.is_empty());
}

#[tokio::test]
async fn interleaved_channel_and_event_only_turns_stay_fifo() {
    // UI turn (no channel) between two API turns.
    let routing = Arc::new(TokioMutex::new(TurnRouting::default()));
    let (tx1, mut rx1) = unbounded_channel();
    let (tx3, mut rx3) = unbounded_channel();
    {
        let mut r = routing.lock().await;
        r.queue.push_back((1, Some(tx1)));
        r.queue.push_back((2, None));
        r.queue.push_back((3, Some(tx3)));
    }
    let lines = [
        delta("one"),
        assistant("one"),
        r#"{"type":"result"}"#.to_string(),
        delta("two"),
        assistant("two"),
        r#"{"type":"result"}"#.to_string(),
        delta("three"),
        assistant("three"),
        r#"{"type":"result"}"#.to_string(),
    ]
    .join("\n");
    let mut emitted = Vec::new();
    drain_lines(
        lines.as_bytes(),
        routing,
        Arc::new(AtomicBool::new(true)),
        |turn, ev| emitted.push((turn, ev.clone())),
    )
    .await;
    assert_eq!(
        collect(&mut rx1),
        vec![
            TurnEvent::Chunk("one".into()),
            TurnEvent::Done("one".into())
        ]
    );
    assert_eq!(
        collect(&mut rx3),
        vec![
            TurnEvent::Chunk("three".into()),
            TurnEvent::Done("three".into())
        ]
    );
    assert!(emitted.contains(&(2, TurnEvent::Chunk("two".into()))));
    assert!(emitted.contains(&(2, TurnEvent::Done("two".into()))));
}

#[test]
fn recycle_limit_is_per_instance() {
    let shared = TranslateState::default();
    assert_eq!(shared.max_turns(false), MAX_TURNS_BEFORE_RECYCLE);
    assert!(shared.emit_events);
    let slack = TranslateState::default().with_recycle_after(6).silent();
    assert_eq!(slack.max_turns(false), 6);
    assert_eq!(slack.max_turns(true), 1);
    assert!(!slack.emit_events);
}

#[test]
fn only_busy_live_sidecars_are_retired() {
    assert!(should_retire(true, 1));
    assert!(!should_retire(true, 0));
    // Dead sidecars are killed even with turns queued (their drain has
    // already failed them, or teardown will).
    assert!(!should_retire(false, 3));
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_kills_retiring_sidecars() {
    use std::os::unix::process::CommandExt;
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let state = TranslateState::default();
    state.retiring.lock().unwrap().insert(child.id());
    state.shutdown().await;
    let status = child.wait().unwrap();
    assert!(!status.success(), "killed, not finished");
    assert!(state.retiring.lock().unwrap().is_empty());
}

#[tokio::test]
async fn retired_sidecar_finishes_its_pending_turns_before_teardown() {
    // A retired sidecar's drain keeps routing its queue; `wait_drained`
    // returns once that queue is empty, with the session still alive.
    let routing = Arc::new(TokioMutex::new(TurnRouting::default()));
    let (tx, mut rx) = unbounded_channel();
    routing.lock().await.queue.push_back((5, Some(tx)));
    let alive = Arc::new(AtomicBool::new(true));
    let (mut writer, reader) = tokio::io::duplex(4096);
    let drain = tokio::spawn(drain_lines(
        reader,
        routing.clone(),
        alive.clone(),
        |_, _| {},
    ));

    let waiter = {
        let (routing, alive) = (routing.clone(), alive.clone());
        tokio::spawn(async move { wait_drained(&routing, &alive, RETIRE_CAP).await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!waiter.is_finished());

    let out = format!(
        "{}\n{}\n{{\"type\":\"result\"}}\n",
        delta("ok"),
        assistant("ok")
    );
    writer.write_all(out.as_bytes()).await.unwrap();
    assert!(waiter.await.unwrap());
    assert!(alive.load(Ordering::SeqCst));
    assert_eq!(
        collect(&mut rx),
        vec![TurnEvent::Chunk("ok".into()), TurnEvent::Done("ok".into())]
    );
    drop(writer);
    drain.await.unwrap();
}

#[tokio::test]
async fn wait_drained_stops_on_death_or_cap() {
    let routing = TokioMutex::new(TurnRouting::default());
    routing.lock().await.queue.push_back((1, None));
    let alive = AtomicBool::new(true);
    assert!(!wait_drained(&routing, &alive, Duration::from_millis(50)).await);
    alive.store(false, Ordering::SeqCst);
    assert!(wait_drained(&routing, &alive, Duration::from_secs(5)).await);
}

#[test]
fn only_the_front_turn_counts_as_hung() {
    let mut r = TurnRouting::default();
    assert!(!is_front(&r, 1));
    r.queue.push_back((1, None));
    r.queue.push_back((2, None));
    assert!(is_front(&r, 1));
    assert!(!is_front(&r, 2));
}

/// A resident `cat` stands in for the sidecar: it stays alive and silent
/// until killed, like a sidecar stuck on a hung turn.
#[cfg(unix)]
async fn fake_warm(turns: &[u64]) -> (WarmSidecar, Vec<UnboundedReceiver<TurnEvent>>) {
    let mut cmd = tokio::process::Command::new("cat");
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    crate::runs::sidecar::detach_process_group(&mut cmd);
    cmd.kill_on_drop(true);
    let mut child = cmd.spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stdin = child.stdin.take().unwrap();
    let routing = Arc::new(TokioMutex::new(TurnRouting::default()));
    let mut rxs = Vec::new();
    for &t in turns {
        let (tx, rx) = unbounded_channel();
        routing.lock().await.queue.push_back((t, Some(tx)));
        rxs.push(rx);
    }
    let alive = Arc::new(AtomicBool::new(true));
    tokio::spawn(drain_lines(
        stdout,
        routing.clone(),
        alive.clone(),
        |_, _| {},
    ));
    let w = WarmSidecar {
        child,
        stdin,
        signature: String::new(),
        is_codex: false,
        started: true,
        turns: turns.len() as u32,
        last_used: Instant::now(),
        routing,
        alive,
        _proc: None,
    };
    (w, rxs)
}

#[cfg(unix)]
#[tokio::test]
async fn abandoning_the_hung_front_turn_tears_the_sidecar_down() {
    let state = TranslateState::default();
    let (w, mut rxs) = fake_warm(&[1, 2]).await;
    let alive = w.alive.clone();
    *state.inner.lock().await = Some(w);

    // Not the front turn → nothing happens.
    state.abandon_turn(2).await;
    assert!(state.inner.lock().await.is_some());
    assert!(alive.load(Ordering::SeqCst));

    state.abandon_turn(1).await;
    assert!(state.inner.lock().await.is_none());
    // Killing the process closes stdout → every queued turn is failed.
    for rx in rxs.iter_mut() {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("turn failed after teardown");
        assert_eq!(ev, Some(TurnEvent::Error(ERR_SESSION_ENDED.into())));
    }
    assert!(!alive.load(Ordering::SeqCst));

    // Stale turn id (sidecar already gone) → no-op.
    state.abandon_turn(1).await;
    assert!(state.inner.lock().await.is_none());
}
