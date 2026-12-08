//! Engine events that are kept out of the run log and the Remote Control
//! stream. Claude Code sends `system/thinking_tokens` (a running estimate of a
//! thinking block's size) many times a turn: it made up about a fifth of the
//! lines of a run log, and nothing reads it back. The drain (`runs::sidecar`)
//! still lets the liveness watchdog see it, and still emits it to the webview,
//! where the Conductor worker panel's "last active" age moves on any event
//! (`lib/workerActivity.ts`) and may have nothing else during a long thought.
//! Old logs that hold it still open: every log reader skips a system subtype it
//! does not know.

use serde_json::Value;

/// A `system/thinking_tokens` progress event.
pub fn is_thinking_tokens(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("system")
        && v.get("subtype").and_then(Value::as_str) == Some("thinking_tokens")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_thinking_tokens_system_event_matches() {
        assert!(is_thinking_tokens(&json!({
            "type": "system", "subtype": "thinking_tokens", "estimated_tokens": 232, "estimated_tokens_delta": 182
        })));
        for other in [
            json!({ "type": "system", "subtype": "init", "session_id": "s" }),
            json!({ "type": "system", "subtype": "status", "status": "compacting" }),
            json!({ "type": "system" }),
            json!({ "type": "stream_event", "event": { "type": "content_block_delta" } }),
            json!({ "type": "assistant", "subtype": "thinking_tokens", "message": { "content": [] } }),
            json!("thinking_tokens"),
        ] {
            assert!(!is_thinking_tokens(&other), "{other}");
        }
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// The drain needs a live sidecar, so its source is checked: the event is
    /// left out of the log and the remote stream through the same flag as a
    /// partial delta, after the liveness watchdog has seen it.
    #[test]
    fn the_drain_keeps_it_out_of_the_log_and_the_remote_stream() {
        let src = concat!(include_str!("sidecar.rs"), include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n");
        let drain = section(&src, "liveness.on_engine_event(now, v)", "// ---- non-JSON line");
        let flag = "let is_delta = is_partial_delta(v) || super::noise_events::is_thinking_tokens(v);";
        assert_eq!(src.matches("noise_events::is_thinking_tokens(").count(), 1);
        assert!(drain.contains(flag), "the flag is set after the watchdog saw the event");
        let after = &drain[drain.find(flag).unwrap()..];
        assert!(after.contains("if !is_delta {\n                                    append_log(&log_buf"));
        assert!(after.contains("remote_bus.as_ref().filter(|_| !is_delta)"));
    }
}
