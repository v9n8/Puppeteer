use super::*;
use crate::runs::queued_turn::start_queued_prompt;
use std::time::Duration;
use crate::runs::stand_in::Echo;

// A run whose "sidecar" echoes like `cat`: every line handed to it comes back on its
// stdout, so the test sees exactly what reached the engine and when.
async fn running(
    busy: bool,
) -> (Db, RunRegistry, Echo) {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let dir = std::env::temp_dir().join(format!("puppeteer-gate-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(dir.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES ('r1', 'p1', 'session', 'running', 'c')")
        .execute(&db)
        .await
        .unwrap();
    let (mut child, stdout) = crate::runs::stand_in::spawn_echo().await;
    let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
    let registry = crate::runs::new_registry();
    registry.lock().await.insert(
        "r1".to_string(),
        RunHandles {
            proc: None,
            pgid: None,
            child,
            stdin: input,
            session_id: Arc::new(TokioMutex::new(None)),
            log_buf: Arc::new(TokioMutex::new(LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: None,
            codex_account_id: None,
            turn_gate: TurnGate { busy, ..Default::default() },
            generation: 0,
        },
    );
    (db, registry, stdout)
}

fn follow_up(text: &str) -> SendUserMessagePayload {
    SendUserMessagePayload {
        run_id: "r1".into(),
        content: text.into(),
        images: Vec::new(),
        override_budget: true,
        quotes: Vec::new(),
        quote_set: None,
    }
}

async fn next_line(out: &mut Echo) -> Option<serde_json::Value> {
    let line = tokio::time::timeout(Duration::from_millis(300), out.next_line()).await.ok()?.ok()??;
    serde_json::from_str(&line).ok()
}

async fn log_of(registry: &RunRegistry) -> String {
    let buf = registry.lock().await.get("r1").unwrap().log_buf.clone();
    let log = buf.lock().await.pending().to_owned();
    log
}

#[tokio::test]
async fn a_follow_up_sent_during_a_turn_waits_and_starts_as_its_own_turn() {
    let (db, registry, mut out) = running(true).await;

    // Mid-turn: nothing reaches the engine, nothing is logged, no turn yet.
    assert_eq!(send_user_message_inner(&db, &registry, follow_up("second"), false).await.unwrap(), None);
    assert!(next_line(&mut out).await.is_none());
    assert!(log_of(&registry).await.is_empty());

    // The turn ends: it goes out now, logged as a prompt of its own.
    assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (true, 0));
    let sent = next_line(&mut out).await.expect("the follow-up reached the engine");
    assert_eq!((sent["type"].as_str(), sent["text"].as_str()), (Some("prompt"), Some("second")));
    let logged: serde_json::Value = serde_json::from_str(log_of(&registry).await.trim()).unwrap();
    assert_eq!(logged["message"]["content"], "second");
    assert!(logged.get("steer").is_none());
    assert!(registry.lock().await.get("r1").unwrap().turn_gate.busy);

    // Its own turn ends with nothing waiting: the run is idle again, and a
    // follow-up now goes straight out.
    assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (false, 0));
    assert!(!registry.lock().await.get("r1").unwrap().turn_gate.busy);
    send_user_message_inner(&db, &registry, follow_up("third"), false).await.unwrap();
    assert_eq!(next_line(&mut out).await.unwrap()["text"], "third");
    assert!(registry.lock().await.get("r1").unwrap().turn_gate.busy);
}

// UX-29: the send saves the prompt's quotes and its log record names them,
// whether it goes out at once or waits for the running turn.
#[tokio::test]
async fn a_follow_up_with_quotes_saves_them_and_names_them_on_its_log_record() {
    let quote = |excerpt: &str| crate::runs::quotes::QuoteInput {
        kind: "entry".into(),
        source_entry_id: Some("msg_1".into()),
        start_offset: Some(0),
        end_offset: Some(3),
        excerpt: excerpt.into(),
        ..Default::default()
    };
    let set = "6f1c2a4e-0d3b-4b8e-9a51-2f7d8c9e0a1b";
    let (db, registry, _out) = running(false).await;
    let mut now = follow_up("> abc\n\nwhy?");
    now.quotes = vec![quote("abc")];
    now.quote_set = Some(set.into());
    send_user_message_inner(&db, &registry, now, false).await.unwrap();
    let logged: serde_json::Value = serde_json::from_str(log_of(&registry).await.trim()).unwrap();
    assert_eq!(logged["quote_set"], set);

    // Queued behind the turn just started; a bad id is replaced.
    let mut later = follow_up("> def");
    later.quotes = vec![quote("def")];
    later.quote_set = Some("not-a-uuid".into());
    send_user_message_inner(&db, &registry, later, false).await.unwrap();
    start_queued_prompt(&db, &registry, "r1", 0).await;
    let log = log_of(&registry).await;
    let second: serde_json::Value = serde_json::from_str(log.lines().nth(1).unwrap()).unwrap();
    let second_set = second["quote_set"].as_str().unwrap().to_string();
    assert!(Uuid::parse_str(&second_set).is_ok());

    let rows = crate::runs::quotes::of_run(&db, "r1").await.unwrap();
    let sets: Vec<_> = rows.iter().map(|q| (q.quote_set.clone(), q.excerpt.clone())).collect();
    assert_eq!(sets, [(set.to_string(), "abc".to_string()), (second_set, "def".to_string())]);

    // No quotes: the record stays as it was.
    send_user_message_inner(&db, &registry, follow_up("plain"), false).await.ok();
    start_queued_prompt(&db, &registry, "r1", 0).await;
    let last: serde_json::Value = serde_json::from_str(log_of(&registry).await.lines().last().unwrap()).unwrap();
    assert_eq!(last["message"]["content"], "plain");
    assert!(last.get("quote_set").is_none());
}

#[tokio::test]
async fn follow_ups_start_one_per_turn_in_order() {
    let (db, registry, mut out) = running(true).await;
    for text in ["a", "b"] {
        send_user_message_inner(&db, &registry, follow_up(text), false).await.unwrap();
    }
    assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (true, 0));
    assert_eq!(next_line(&mut out).await.unwrap()["text"], "a");
    assert!(next_line(&mut out).await.is_none(), "b waits for a's turn to end");
    assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (true, 0));
    assert_eq!(next_line(&mut out).await.unwrap()["text"], "b");
}

#[tokio::test]
async fn a_follow_up_that_can_no_longer_be_handed_over_is_reported_lost() {
    let (db, registry, _out) = running(true).await;
    send_user_message_inner(&db, &registry, follow_up("late"), false).await.unwrap();
    registry.lock().await.get_mut("r1").unwrap().stdin.take();
    assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (false, 1));
    // Closed input: refused up front, never queued.
    assert_eq!(
        send_user_message_inner(&db, &registry, follow_up("later"), false).await,
        Err(FOLLOW_UP_REFUSED.to_string())
    );
    assert!(registry.lock().await.get("r1").unwrap().turn_gate.queued.is_empty());
}

// What the drain does on the turn's `result` while a Stop waits.
async fn turn_ends(registry: &RunRegistry) {
    let mut reg = registry.lock().await;
    let handles = reg.get_mut("r1").unwrap();
    assert!(handles.turn_gate.stop_turn_ended());
    handles.stdin.take();
}

// AC-13: the engine ends the interrupted turn and the sidecar exits by itself.
#[tokio::test]
async fn a_stop_interrupts_the_turn_and_kills_nothing_when_it_ends() {
    let (_db, registry, mut out) = running(true).await;
    let stop = tokio::spawn({
        let registry = registry.clone();
        async move { graceful_stop(&registry, "r1", Duration::from_secs(5)).await }
    });
    assert_eq!(next_line(&mut out).await.expect("the interrupt reached the engine")["type"], "interrupt");
    turn_ends(&registry).await;
    let exited = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(status) = registry.lock().await.get_mut("r1").unwrap().child.try_wait().unwrap() {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the sidecar exits once its input closes");
    assert!(exited.success(), "not killed: {exited:?}");
    // The drain's end.
    registry.lock().await.remove("r1");
    assert_eq!(stop.await.unwrap(), StopOutcome::Ended);
}

#[tokio::test]
async fn a_stop_kills_the_sidecar_when_the_turn_does_not_end_in_time() {
    let (_db, registry, mut out) = running(true).await;
    let started = std::time::Instant::now();
    assert_eq!(graceful_stop(&registry, "r1", Duration::from_millis(300)).await, StopOutcome::Killed);
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert!(!registry.lock().await.contains_key("r1"));
    assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
}

#[tokio::test]
async fn a_second_stop_kills_at_once() {
    let (_db, registry, mut out) = running(true).await;
    let first = tokio::spawn({
        let registry = registry.clone();
        async move { graceful_stop(&registry, "r1", Duration::from_secs(30)).await }
    });
    assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
    let started = std::time::Instant::now();
    assert_eq!(graceful_stop(&registry, "r1", Duration::from_secs(30)).await, StopOutcome::Killed);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!registry.lock().await.contains_key("r1"));
    let first = tokio::time::timeout(Duration::from_secs(1), first).await.expect("the first Stop stops waiting");
    assert_eq!(first.unwrap(), StopOutcome::Ended);
}

#[tokio::test]
async fn nothing_queued_runs_after_a_stop() {
    let (db, registry, mut out) = running(true).await;
    send_user_message_inner(&db, &registry, follow_up("queued"), false).await.unwrap();
    let StopStart::Waiting(_ack) = begin_stop(&registry, "r1").await else {
        panic!("a turn is running: the stop waits for it");
    };
    assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
    // New input is refused while the stop waits.
    for refused in [
        send_user_message_inner(&db, &registry, follow_up("later"), false).await.map(|_| ()),
        steer_run_inner(&db, &registry, follow_up("steer")).await.map(|_| ()),
    ] {
        assert_eq!(refused, Err(STOPPING_REFUSED.to_string()));
    }
    // The turn ends: the follow-up waiting for it never starts.
    turn_ends(&registry).await;
    assert_eq!(start_queued_prompt(&db, &registry, "r1", 0).await, (false, 0));
    assert!(next_line(&mut out).await.is_none());
    assert_eq!(registry.lock().await.get("r1").unwrap().turn_gate.queued.len(), 1);
}

#[tokio::test]
async fn a_stop_kills_at_once_with_no_turn_or_no_input() {
    let (_db, idle, mut out) = running(false).await;
    assert_eq!(graceful_stop(&idle, "r1", Duration::from_secs(30)).await, StopOutcome::Killed);
    assert!(next_line(&mut out).await.is_none(), "no interrupt without a turn");

    let (_db, closed, _out) = running(true).await;
    closed.lock().await.get_mut("r1").unwrap().stdin.take();
    let started = std::time::Instant::now();
    assert_eq!(graceful_stop(&closed, "r1", Duration::from_secs(30)).await, StopOutcome::Killed);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(graceful_stop(&closed, "r1", Duration::from_secs(30)).await, StopOutcome::NotLive);
}

// The quota stop and Remote Control: return at once, mark the run
// cancelled once the turn has ended.
#[tokio::test]
async fn a_detached_cancel_does_not_wait_for_the_turn() {
    let (db, registry, mut out) = running(true).await;
    let started = std::time::Instant::now();
    cancel_run_detached(&registry, &db, "r1", true).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(registry.lock().await.get("r1").unwrap().turn_gate.stopping);
    assert_eq!(next_line(&mut out).await.unwrap()["type"], "interrupt");
    turn_ends(&registry).await;
    registry.lock().await.remove("r1");
    let status = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = 'r1'")
                .fetch_one(&db)
                .await
                .unwrap();
            if status != "running" {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the run is marked once it ended");
    assert_eq!(status, "cancelled");
}
