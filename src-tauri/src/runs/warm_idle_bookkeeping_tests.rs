//! Lines a parked process sends that are not a wake turn (TR-18, TR-20).

use super::*;

/// What the SDK sends after a `result` (a prompt suggestion, a rate-limit
/// event, a commands change), the sidecar's own lines and a `status` line
/// neither close a parked process nor mark a wake; an engine message does both.
#[tokio::test]
async fn bookkeeping_lines_keep_the_process_parked() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, mut echo, _) = parked(&registry, "wi-bookkeeping").await;
    for line in [
        json!({ "type": "prompt_suggestion", "suggestion": "Run the tests", "uuid": "u1", "session_id": "s1" }),
        json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "allowed" }, "uuid": "u2", "session_id": "s1" }),
        json!({ "type": "system", "subtype": "status", "permissionMode": "plan" }),
        json!({ "type": "system", "subtype": "commands_changed", "uuid": "u3", "session_id": "s1" }),
        json!({ "type": "_puppeteer_heartbeat" }),
    ] {
        engine_traffic(generation, &line);
        assert!(is_parked(generation), "{line}");
        assert!(idle_since_park(generation), "{line} is no wake");
    }
    assert!(still_runs(&mut echo).await);
    engine_traffic(generation, &json!({ "type": "assistant" }));
    assert!(!is_parked(generation));
    assert!(!idle_since_park(generation), "a wake turn");
    assert!(exits(&mut echo).await);
    take_quiet(generation);
}

/// A `rate_limit_event` long after the park is a request of the session's own
/// (a wake turn starting): the process closes rather than be adopted mid-turn.
#[tokio::test]
async fn a_late_rate_limit_event_is_a_wake() {
    let _serial = serial().await;
    let registry = crate::runs::new_registry();
    let (generation, mut echo, _) = parked(&registry, "wi-late-rate-limit").await;
    tokio::time::sleep(RATE_LIMIT_GRACE + Duration::from_millis(50)).await;
    engine_traffic(generation, &json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "allowed" } }));
    assert!(!is_parked(generation));
    assert!(!idle_since_park(generation), "a wake turn");
    assert!(exits(&mut echo).await);
    take_quiet(generation);
}
