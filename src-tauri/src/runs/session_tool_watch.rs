//! An agent's `session_archive` / `session_flag_set` (sidecar-mcp/lib/session-tools.mjs)
//! write the database from the MCP server's own process, so nothing in the app
//! hears it. The run's drain (`runs::sidecar`) passes each message here; once one
//! of those calls comes back without an error, the paired phone gets fresh lists
//! (`RemoteRunEvent::ListsChanged`), as after an archive from the History menu.
//!
//! Claude and Codex share the shape: a `tool_use` block in an `assistant`
//! message, its `tool_result` in a `user` message (see `runs::step_marks`).

use std::collections::HashSet;

use serde_json::Value;

const TOOLS: [&str; 2] = ["mcp__puppeteer__session_archive", "mcp__puppeteer__session_flag_set"];

/// The session tool calls of one run still waiting for their result.
#[derive(Default)]
pub struct SessionToolWatch {
    pending: HashSet<String>,
}

fn blocks<'a>(msg: &'a Value, block_type: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
    msg.pointer("/message/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |b| b.get("type").and_then(Value::as_str) == Some(block_type))
}

impl SessionToolWatch {
    /// Whether `msg` brings the successful result of a session tool call: the run lists changed.
    pub fn lists_changed(&mut self, msg: &Value) -> bool {
        match msg.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                for b in blocks(msg, "tool_use") {
                    let name = b.get("name").and_then(Value::as_str).unwrap_or_default();
                    if let (true, Some(id)) = (TOOLS.contains(&name), b.get("id").and_then(Value::as_str)) {
                        self.pending.insert(id.to_string());
                    }
                }
                false
            }
            Some("user") => {
                let mut changed = false;
                for b in blocks(msg, "tool_result") {
                    let Some(id) = b.get("tool_use_id").and_then(Value::as_str) else { continue };
                    let failed = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    changed |= self.pending.remove(id) && !failed;
                }
                changed
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, name: &str) -> Value {
        json!({ "type": "assistant", "message": { "content": [
            { "type": "text", "text": "tidying up" },
            { "type": "tool_use", "id": id, "name": name, "input": {} } ] } })
    }

    fn result(id: &str, is_error: bool) -> Value {
        json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": id, "is_error": is_error, "content": "ok" } ] } })
    }

    #[test]
    fn a_session_tool_result_changes_the_lists_once() {
        let mut w = SessionToolWatch::default();
        assert!(!w.lists_changed(&call("t1", "mcp__puppeteer__session_archive")));
        assert!(w.lists_changed(&result("t1", false)));
        // The same result again (a replay) changes nothing more.
        assert!(!w.lists_changed(&result("t1", false)));
        assert!(!w.lists_changed(&call("t2", "mcp__puppeteer__session_flag_set")));
        assert!(w.lists_changed(&result("t2", false)));
    }

    #[test]
    fn a_refused_call_or_another_tool_changes_nothing() {
        let mut w = SessionToolWatch::default();
        w.lists_changed(&call("t1", "mcp__puppeteer__session_archive"));
        assert!(!w.lists_changed(&result("t1", true)));
        w.lists_changed(&call("t2", "mcp__puppeteer__sessions_recent"));
        w.lists_changed(&call("t3", "Bash"));
        assert!(!w.lists_changed(&result("t2", false)));
        assert!(!w.lists_changed(&result("t3", false)));
        assert!(!w.lists_changed(&json!({ "type": "result", "subtype": "success" })));
    }
}
