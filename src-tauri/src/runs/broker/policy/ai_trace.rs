//! AI-trace guard for gh / glab: the shim scans the text a write command would
//! post (PR / MR / issue / comment / release text, `api` fields, body files,
//! stdin) and sends the lines it caught as `ai_trace_hits`
//! (`sidecar-proxy/shim-ai-trace.mjs`). A request with hits is denied before any
//! approval prompt. Only runs started with `sessions.ai_trace_guard` on scan, so
//! the broker does not read the setting again. The hits come from the client:
//! they are capped and cleaned before they reach the reason, the audit log and
//! the agent.

use super::PolicyDecision;

const MAX_HITS: usize = 5;
const MAX_HIT_CHARS: usize = 160;

/// `decision`, or a Deny naming the caught lines when a gh / glab request
/// carries hits. An existing Deny keeps its own reason.
pub fn deny_ai_traces(decision: PolicyDecision, tool: &str, hits: &[String]) -> PolicyDecision {
    if !matches!(tool, "gh" | "glab") || matches!(decision, PolicyDecision::Deny { .. }) {
        return decision;
    }
    let shown: Vec<String> = hits.iter().map(|h| clean(h)).filter(|h| !h.is_empty()).take(MAX_HITS).collect();
    if shown.is_empty() {
        return decision;
    }
    PolicyDecision::Deny {
        reason: format!(
            "AI trace check: the text to post contains AI traces ({}). Remove these lines and run the command again.",
            shown.join("; ")
        ),
    }
}

/// One printable line of at most [`MAX_HIT_CHARS`] characters.
fn clean(hit: &str) -> String {
    let line: String = hit.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
    let line = line.trim();
    if line.chars().count() <= MAX_HIT_CHARS {
        return line.to_string();
    }
    let mut cut: String = line.chars().take(MAX_HIT_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;

    use super::*;
    use crate::runs::broker::approver::Approver;
    use crate::runs::broker::tests::{mem_db, StaticResolver};
    use crate::runs::broker::{exec, process_line, BrokerRequest};

    fn hits(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn ask() -> PolicyDecision {
        PolicyDecision::Ask { reason: "gh pr create".into() }
    }

    fn reason(d: PolicyDecision) -> String {
        match d {
            PolicyDecision::Deny { reason } => reason,
            other => panic!("not a deny: {other:?}"),
        }
    }

    #[test]
    fn hits_on_gh_or_glab_deny_with_the_lines() {
        for tool in ["gh", "glab"] {
            let r = reason(deny_ai_traces(ask(), tool, &hits(&["--body: Co-Authored-By: Claude"])));
            assert_eq!(
                r,
                "AI trace check: the text to post contains AI traces (--body: Co-Authored-By: Claude). \
                 Remove these lines and run the command again."
            );
        }
        assert!(matches!(deny_ai_traces(PolicyDecision::Allow, "gh", &hits(&["x"])), PolicyDecision::Deny { .. }));
    }

    #[test]
    fn no_hits_other_tools_and_an_existing_deny_are_unchanged() {
        assert_eq!(deny_ai_traces(ask(), "gh", &[]), ask());
        assert_eq!(deny_ai_traces(ask(), "gh", &hits(&["", " \u{7}\t"])), ask());
        for tool in ["git", "aws", "az", "terraform", "mcp"] {
            assert_eq!(deny_ai_traces(ask(), tool, &hits(&["Co-Authored-By: Claude"])), ask(), "{tool}");
        }
        let deny = PolicyDecision::Deny { reason: "credential-printing command".into() };
        assert_eq!(deny_ai_traces(deny.clone(), "gh", &hits(&["Co-Authored-By: Claude"])), deny);
    }

    #[test]
    fn at_most_five_hits_of_160_chars_without_control_chars() {
        let many: Vec<String> = (0..8).map(|i| format!("hit {i}")).collect();
        let r = reason(deny_ai_traces(ask(), "gh", &many));
        assert!(r.contains("hit 0; hit 1; hit 2; hit 3; hit 4)"), "{r}");
        assert!(!r.contains("hit 5"), "{r}");

        let long = format!("\u{1b}[31m{}\r\n\u{7}", "x".repeat(300));
        let r = reason(deny_ai_traces(ask(), "glab", &[long]));
        let shown = &r[r.find('(').unwrap() + 1..r.find(')').unwrap()];
        assert_eq!(shown.chars().count(), 160);
        assert!(shown.starts_with("[31mxxx") && shown.ends_with('…'), "{shown}");
        assert!(!r.chars().any(|c| c.is_control()), "{r:?}");
    }

    /// Records every prompt; approves.
    #[derive(Default)]
    struct Recording(Mutex<Vec<String>>);

    #[async_trait]
    impl Approver for Recording {
        async fn approve(&self, _req: &BrokerRequest, reason: &str) -> bool {
            self.0.lock().unwrap().push(reason.to_string());
            true
        }
    }

    async fn process(line: &str, approver: Arc<Recording>) -> (String, Option<String>) {
        let db = mem_db().await;
        let resolver = StaticResolver(approver);
        let line = exec::tests::as_exec(line);
        let resp = process_line(&line, &db, &resolver, None, &exec::tests::exec_config(), &mut None).await;
        (resp.decision, resp.reason)
    }

    #[tokio::test]
    async fn a_request_with_hits_is_denied_without_asking() {
        let approver = Arc::new(Recording::default());
        let (decision, reason) = process(
            r#"{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","create","--body","x"],"ai_trace_hits":["--body: Co-Authored-By: Claude"]}"#,
            approver.clone(),
        )
        .await;
        assert_eq!(decision, "deny");
        assert!(reason.unwrap().contains("(--body: Co-Authored-By: Claude)"));
        assert!(approver.0.lock().unwrap().is_empty(), "the user must not be asked");
    }

    #[tokio::test]
    async fn without_hits_or_the_field_the_user_is_asked_as_before() {
        for extra in [r#","ai_trace_hits":[]"#, ""] {
            let approver = Arc::new(Recording::default());
            let line = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"gh","argv":["pr","create"]{extra}}}"#);
            let _ = process(&line, approver.clone()).await;
            assert_eq!(approver.0.lock().unwrap().len(), 1, "extra={extra}");
        }
        let req: BrokerRequest = serde_json::from_str(r#"{"project_id":"p1","tool":"gh","argv":[]}"#).unwrap();
        assert!(req.ai_trace_hits.is_empty());
    }
}
