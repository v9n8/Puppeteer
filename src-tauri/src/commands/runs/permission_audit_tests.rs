use super::*;
use crate::runs::broker::audit::{capture, Origin};
use crate::runs::permission::{self, PermissionRequestEvent};

fn track(run_id: &str, request_id: &str, input: serde_json::Value) {
    permission::track_pending(PermissionRequestEvent {
        run_id: run_id.to_string(),
        request_id: request_id.to_string(),
        tool_name: "Bash".to_string(),
        tool_input: input,
        ..Default::default()
    }, None);
}

fn payload(run_id: &str, request_id: &str, decision: &str, remember: bool) -> RespondPermissionPayload {
    RespondPermissionPayload {
        run_id: run_id.to_string(),
        request_id: request_id.to_string(),
        decision: decision.to_string(),
        reason: None,
        answers: None,
        picks: None,
        response: None,
        remember,
        auto_rule: false,
    }
}

/// Answer `request_id` through the broker branch (no sidecar needed) and
/// return its audit records.
async fn answer(run_id: &str, request_id: &str, decision: &str, remember: bool, origin: Origin) -> Vec<String> {
    let (lines, _guard) = capture::start();
    track(run_id, request_id, serde_json::json!({ "command": "gh pr list" }));
    let approvals = crate::runs::new_broker_approvals();
    let (tx, rx) = tokio::sync::oneshot::channel();
    approvals.lock().await.insert(request_id.to_string(), tx);
    let registry = crate::runs::new_registry();
    respond_permission_inner(&registry, &approvals, payload(run_id, request_id, decision, remember), origin)
        .await
        .unwrap();
    assert_eq!(rx.await.unwrap().allow, decision == "allow");
    lines.tool_records(run_id)
}

#[tokio::test]
async fn each_answer_writes_one_record() {
    let cases = [
        ("audit-allow", "allow", false, Origin::Local, "decision=allow origin=local"),
        ("audit-always", "allow", true, Origin::Local, "decision=allow_always origin=local"),
        ("audit-deny", "deny", false, Origin::Local, "decision=deny origin=local"),
        ("audit-rule", "allow", true, Origin::AutoRule, "decision=allow origin=auto_rule"),
        ("audit-rule-deny", "deny", false, Origin::AutoRule, "decision=deny origin=auto_rule"),
        ("audit-remote", "allow", true, Origin::Remote, "decision=allow_always origin=remote"),
    ];
    for (run, decision, remember, origin, want) in cases {
        let records = answer(run, "req-1", decision, remember, origin).await;
        assert_eq!(records.len(), 1, "{run}: {records:?}");
        let r = &records[0];
        assert!(r.contains(want), "{run}: {r}");
        for field in ["request=req-1", "engine=claude", "tool=\"Bash\"", "at=", "input=\"gh pr list\""] {
            assert!(r.contains(field), "{run} lacks {field}: {r}");
        }
    }
}

#[tokio::test]
async fn a_lost_race_or_a_failed_delivery_writes_nothing() {
    let (lines, _guard) = capture::start();
    let approvals = crate::runs::new_broker_approvals();
    let registry = crate::runs::new_registry();
    // Already answered elsewhere: nothing is pending.
    let err = respond_permission_inner(&registry, &approvals, payload("audit-lost", "r", "allow", false), Origin::Remote)
        .await
        .unwrap_err();
    assert_eq!(err, PERMISSION_ALREADY_HANDLED);
    // The sidecar is gone: the request is put back for a retry, unanswered.
    track("audit-undelivered", "r", serde_json::Value::Null);
    assert!(respond_permission_inner(&registry, &approvals, payload("audit-undelivered", "r", "allow", false), Origin::Local)
        .await
        .is_err());
    assert!(permission::peek_pending("audit-undelivered", "r").is_some());
    permission::clear_pending("audit-undelivered", 0);
    assert!(lines.tool_records("audit-lost").is_empty());
    assert!(lines.tool_records("audit-undelivered").is_empty());
}

#[test]
fn the_sidecar_line_says_where_the_answer_came_from() {
    let cases = [
        (Origin::Local, "local"),
        (Origin::AutoRule, "local"),
        (Origin::Remote, "remote"),
    ];
    for (origin, want) in cases {
        let line = permission_response_line(&payload("run", "req-1", "deny", false), origin);
        assert!(line.ends_with('\n'), "{line:?}");
        let v: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(v["type"], "permission_response");
        assert_eq!(v["requestId"], "req-1");
        assert_eq!(v["decision"], "deny");
        assert_eq!(v["origin"], want, "{origin:?}");
    }
}

#[test]
fn the_sidecar_line_carries_picks_only_when_given() {
    let parse = |p: &RespondPermissionPayload| -> serde_json::Value {
        serde_json::from_str(permission_response_line(p, Origin::Local).trim_end()).unwrap()
    };
    let picks = serde_json::json!({ "Q": ["Paris", "FR"] });
    let with = RespondPermissionPayload { picks: Some(picks.clone()), ..payload("run", "req-1", "allow", false) };
    assert_eq!(parse(&with)["picks"], picks);
    assert_eq!(parse(&payload("run", "req-1", "allow", false)).get("picks"), Some(&serde_json::Value::Null));
    // An older desktop (and the phone) sends no picks at all.
    let old: RespondPermissionPayload =
        serde_json::from_value(serde_json::json!({ "run_id": "r", "request_id": "q", "decision": "allow" })).unwrap();
    assert_eq!(old.picks, None);
}

#[test]
fn a_withdrawn_request_is_audited_as_a_cancel_once() {
    let (lines, _guard) = capture::start();
    track("audit-cancel", "codex-n-3", serde_json::json!({ "command": "rm -rf build" }));
    assert!(permission::resolve_pending("audit-cancel", "codex-n-3"));
    // Already gone (answered, or withdrawn twice): no second record.
    assert!(!permission::resolve_pending("audit-cancel", "codex-n-3"));
    let records = lines.tool_records("audit-cancel");
    assert_eq!(records.len(), 1, "{records:?}");
    for field in ["engine=codex", "decision=cancel", "origin=engine", "input=\"rm -rf build\""] {
        assert!(records[0].contains(field), "lacks {field}: {}", records[0]);
    }
}
