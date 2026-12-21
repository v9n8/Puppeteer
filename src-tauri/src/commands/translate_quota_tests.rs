//! Quota-blocked turns on the translate drain (`route_message`).

use super::*;

const LIMIT: &str = "Claude AI usage limit reached|1767225600";

fn assistant(text: &str) -> String {
    serde_json::json!({
        "type": "assistant",
        "message": { "content": [{ "type": "text", "text": text }] }
    })
    .to_string()
}

fn limit_result() -> String {
    serde_json::json!({ "type": "result", "is_error": true, "result": LIMIT }).to_string()
}

fn ok_result() -> String {
    r#"{"type":"result"}"#.to_string()
}

fn epoch(secs: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(secs, 0).unwrap()
}

/// Queue `turns` on an `engine` sidecar (each with a channel; `hooked` ones
/// with a quota hook), drain `lines`, return the channels, hooks and emits.
async fn drive_on(
    engine: &'static str,
    turns: &[u64],
    hooked: &[u64],
    lines: &[String],
) -> (Vec<UnboundedReceiver<TurnEvent>>, Vec<oneshot::Receiver<fallback::QuotaBlocked>>, Vec<(u64, TurnEvent)>) {
    let routing = Arc::new(TokioMutex::new(TurnRouting { engine, ..Default::default() }));
    let (mut rxs, mut hooks) = (Vec::new(), Vec::new());
    for &t in turns {
        let (tx, rx) = unbounded_channel();
        let mut r = routing.lock().await;
        r.queue.push_back((t, Some(tx)));
        if hooked.contains(&t) {
            let (hook, rx) = oneshot::channel();
            r.quota_hooks.insert(t, hook);
            hooks.push(rx);
        }
        rxs.push(rx);
    }
    let input = lines.join("\n").into_bytes();
    let mut emitted = Vec::new();
    drain_lines(&input[..], routing, Arc::new(AtomicBool::new(true)), |turn, ev| emitted.push((turn, ev.clone()))).await;
    (rxs, hooks, emitted)
}

async fn drive(turns: &[u64], lines: &[String]) -> Vec<UnboundedReceiver<TurnEvent>> {
    drive_on("claude", turns, &[], lines).await.0
}

fn collect(rx: &mut UnboundedReceiver<TurnEvent>) -> Vec<TurnEvent> {
    let mut v = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        v.push(ev);
    }
    v
}

#[tokio::test]
async fn a_usage_limit_result_is_never_a_translation() {
    let lines = vec![assistant(LIMIT), limit_result()];
    let mut rxs = drive(&[1], &lines).await;
    let events = collect(&mut rxs[0]);
    assert!(!events.iter().any(|e| matches!(e, TurnEvent::Done(_))), "{events:?}");
    assert_eq!(events.last(), Some(&TurnEvent::Error(ERR_FAILED.into())));
}

#[tokio::test]
async fn a_blocked_turn_goes_to_its_hook_and_the_next_turn_still_routes() {
    let lines = vec![assistant(LIMIT), limit_result(), assistant("Hi"), ok_result()];
    let (mut rxs, mut hooks, emitted) = drive_on("claude", &[1, 2], &[1], &lines).await;
    let blocked = hooks[0].try_recv().expect("handed over");
    assert_eq!(blocked.reset, Some(epoch(1_767_225_600)));
    assert!(blocked.tx.is_some(), "the turn's channel goes with it");
    // Nothing ended turn 1: the fallback will.
    assert!(collect(&mut rxs[0]).is_empty());
    assert_eq!(emitted, vec![(2, TurnEvent::Done("Hi".into()))]);
    assert_eq!(collect(&mut rxs[1]), vec![TurnEvent::Done("Hi".into())]);
}

#[tokio::test]
async fn a_rejected_rate_limit_event_blocks_and_an_allowed_one_does_not() {
    let rejected = serde_json::json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "rejected", "resetsAt": 1_767_229_200 }
    })
    .to_string();
    let error = serde_json::json!({ "type": "result", "is_error": true, "result": "API Error" }).to_string();
    let (_, mut hooks, _) = drive_on("claude", &[1], &[1], &[rejected, error]).await;
    assert_eq!(hooks[0].try_recv().expect("blocked").reset, Some(epoch(1_767_229_200)));

    let allowed = serde_json::json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed", "resetsAt": 1_767_229_200 }
    })
    .to_string();
    let (mut rxs, mut hooks, _) = drive_on("claude", &[1], &[1], &[allowed, assistant("Xin chào"), ok_result()]).await;
    assert_eq!(collect(&mut rxs[0]), vec![TurnEvent::Done("Xin chào".into())]);
    assert!(hooks[0].try_recv().is_err(), "hook dropped: not blocked");
}

#[tokio::test]
async fn a_codex_limit_blocked_turn_goes_to_its_hook_other_errors_do_not() {
    let err = r#"{"type":"_puppeteer_error","error":"You've hit your usage limit."}"#.to_string();
    let blocked = serde_json::json!({
        "type": "result", "is_error": true, "limit_blocked": true,
        "limit_resets_at": "2026-12-21T15:37:00.000Z"
    })
    .to_string();
    let (mut rxs, mut hooks, emitted) = drive_on("codex", &[1], &[1], &[err.clone(), blocked]).await;
    let got = hooks[0].try_recv().expect("blocked");
    assert_eq!(got.reset.map(|r| r.to_rfc3339()), Some("2026-12-21T15:37:00+00:00".to_string()));
    assert!(collect(&mut rxs[0]).is_empty() && emitted.is_empty());

    // A failure that is not the quota (e.g. the CLI is missing) ends as an error, no hand-over.
    let other = r#"{"type":"result","is_error":true}"#.to_string();
    let (mut rxs, mut hooks, _) = drive_on("codex", &[1], &[1], &[err, other]).await;
    assert_eq!(collect(&mut rxs[0]), vec![TurnEvent::Error("You've hit your usage limit.".into())]);
    assert!(hooks[0].try_recv().is_err());
}

#[test]
fn a_dead_sidecar_drops_every_quota_hook() {
    let mut r = TurnRouting::default();
    let (hook, mut rx) = oneshot::channel();
    r.queue.push_back((1, None));
    r.quota_hooks.insert(1, hook);
    fail_pending(&mut r);
    assert!(r.quota_hooks.is_empty());
    assert!(rx.try_recv().is_err());
}
