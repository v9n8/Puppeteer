//! A Controller's Always (`allow_always` / `deny_always`) is refused before
//! anything reaches the engine wherever the desktop offers no Always: a broker
//! or once-only prompt, MCP, AskUserQuestion and ExitPlanMode. Sent through,
//! `remember` would let Codex grant the whole session (`acceptForSession`).
//! The rule sits on the Host, so it covers Claude and Codex runs alike.

use super::*;

/// Whether an Always answer must be refused: a broker prompt, or a pending
/// request (`(tool, once_only)`) whose tool Always does not apply to. An
/// unknown request is left to `respond_permission_inner` to settle.
pub(super) fn remember_refused(broker: bool, pending: Option<(&str, bool)>) -> bool {
    broker || pending.is_some_and(|(tool, once_only)| !remember_applies(tool, once_only))
}

/// [`remember_refused`] for `request_id`, read from the broker approvals and
/// the pending store. Only peeks: a refused prompt stays open for a once answer.
pub(super) async fn refused(approvals: &BrokerApprovals, run_id: &str, request_id: &str) -> bool {
    let broker = approvals.lock().await.contains_key(request_id);
    let pending = crate::runs::permission::peek_pending(run_id, request_id);
    remember_refused(broker, pending.as_ref().map(|p| (p.event.tool_name.as_str(), p.event.once_only)))
}

/// Audit the refusal and tell the Controller, which shows its once-only notice.
pub(super) async fn refuse(ctx: &HandlerCtx, action: &str, run_id: String, request_id: String) {
    reject(ctx, action, Some(&run_id), RejectReason::RememberNotAllowed).await;
    send_payload(ctx, refusal(run_id, request_id)).await;
}

fn refusal(run_id: String, request_id: String) -> StreamPayload {
    StreamPayload::PermissionResolved {
        run_id,
        request_id,
        accepted: false,
        reason: Some(RejectReason::RememberNotAllowed.as_str().to_string()),
        remembered: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::permission::{peek_pending, take_pending, track_pending, PermissionRequestEvent};

    const ENGINES: [&str; 2] = ["claude", "codex"];

    /// Track a prompt the way the sidecar of `engine` raises it.
    fn track(engine: &str, run_id: &str, request_id: &str, tool: &str, once_only: bool) {
        track_pending(
            PermissionRequestEvent {
                run_id: run_id.to_string(),
                request_id: request_id.to_string(),
                tool_name: tool.to_string(),
                once_only,
                engine: Some(engine.to_string()),
                ..Default::default()
            },
            None,
        );
    }

    /// The Always is refused before the engine is asked (the handler returns
    /// on `refused`), the phone hears `remember_not_allowed`, and the prompt
    /// is still pending for a once answer.
    async fn assert_refused(engine: &str, tool: &str, once_only: bool) {
        let (run_id, request_id) = (format!("dv31-{engine}-{tool}-{once_only}"), "req".to_string());
        track(engine, &run_id, &request_id, tool, once_only);
        let approvals = crate::runs::new_broker_approvals();
        assert!(refused(&approvals, &run_id, &request_id).await, "{engine} {tool} once_only={once_only}");
        assert_eq!(
            serde_json::to_value(refusal(run_id.clone(), request_id.clone())).unwrap(),
            serde_json::json!({
                "kind": "permission_resolved",
                "run_id": run_id,
                "request_id": request_id,
                "accepted": false,
                "reason": "remember_not_allowed",
            }),
        );
        assert!(peek_pending(&run_id, &request_id).is_some(), "the prompt stays open");
        take_pending(&run_id, &request_id);
    }

    async fn assert_forwarded(engine: &str, tool: &str) {
        let (run_id, request_id) = (format!("dv31-{engine}-{tool}"), "req".to_string());
        track(engine, &run_id, &request_id, tool, false);
        let approvals = crate::runs::new_broker_approvals();
        assert!(!refused(&approvals, &run_id, &request_id).await, "{engine} {tool}");
        take_pending(&run_id, &request_id);
    }

    #[test]
    fn always_is_refused_where_it_does_not_apply() {
        assert!(!remember_refused(false, Some(("Bash", false))));
        assert!(!remember_refused(false, Some(("mcp__puppeteer__notes_list", false))));
        for tool in ["MCP", "AskUserQuestion", "ExitPlanMode"] {
            assert!(remember_refused(false, Some((tool, false))), "{tool}");
        }
        assert!(remember_refused(false, Some(("Bash", true))), "once-only pending prompt");
        assert!(remember_refused(true, None), "broker prompt");
        assert!(!remember_refused(false, None), "unknown request is settled downstream");
    }

    #[tokio::test]
    async fn a_bare_mcp_always_is_refused() {
        for engine in ENGINES {
            assert_refused(engine, "MCP", false).await;
        }
    }

    #[tokio::test]
    async fn an_ask_user_question_always_is_refused() {
        for engine in ENGINES {
            assert_refused(engine, "AskUserQuestion", false).await;
        }
    }

    #[tokio::test]
    async fn an_exit_plan_mode_always_is_refused() {
        for engine in ENGINES {
            assert_refused(engine, "ExitPlanMode", false).await;
        }
    }

    #[tokio::test]
    async fn a_once_only_always_is_refused() {
        for engine in ENGINES {
            assert_refused(engine, "Bash", true).await;
        }
    }

    #[tokio::test]
    async fn a_broker_always_is_refused() {
        let approvals = crate::runs::new_broker_approvals();
        let (tx, _rx) = tokio::sync::oneshot::channel();
        approvals.lock().await.insert("dv31-broker-req".to_string(), tx);
        assert!(refused(&approvals, "dv31-broker", "dv31-broker-req").await);
    }

    #[tokio::test]
    async fn a_per_tool_always_still_goes_through() {
        for engine in ENGINES {
            assert_forwarded(engine, "Bash").await;
            assert_forwarded(engine, "mcp__puppeteer__notes_list").await;
        }
    }

    #[tokio::test]
    async fn an_unknown_request_is_left_to_the_answer_path() {
        let approvals = crate::runs::new_broker_approvals();
        assert!(!refused(&approvals, "dv31-none", "req").await);
    }

    // The gate runs before the idempotency claim and the engine call, so a
    // refused Always sends no `remember: true` and a once retry still works.
    #[test]
    fn the_gate_runs_before_the_engine_is_asked() {
        let src = include_str!("handler.rs").replace("\r\n", "\n");
        let body = &src[src.find("async fn handle_respond_permission(").unwrap()..];
        let gate = body
            .find("if remember && remember::refused(&ctx.broker_approvals, &run_id, &request_id).await {\n        remember::refuse(ctx, action, run_id, request_id).await;\n        return;\n    }")
            .expect("the Always gate returns after refusing");
        assert!(gate < body.find("idem.claim(&request_id)").unwrap());
        assert!(gate < body.find("respond_permission_inner(").unwrap());
    }
}
