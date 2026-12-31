//! An agent's `session_archive` / `session_flag_set` (sidecar-mcp/lib/session-tools.mjs)
//! and `schedule_propose` (schedule-tools.mjs) write the database from the MCP
//! server's own process, so nothing in the app hears it. The run's drain
//! (`runs::sidecar`) passes each message here; once one of those calls comes back
//! without an error, the paired phone gets fresh lists (`RemoteRunEvent::ListsChanged`),
//! as after an archive from the History menu, or every window hears
//! `schedules:changed`, whether or not one shows the Session.
//!
//! Claude and Codex share the shape: a `tool_use` block in an `assistant`
//! message, its `tool_result` in a `user` message (see `runs::step_marks`).

use std::collections::HashSet;

use serde_json::Value;

const TOOLS: [&str; 2] = ["mcp__puppeteer__session_archive", "mcp__puppeteer__session_flag_set"];
const SCHEDULE_TOOLS: [&str; 1] = ["mcp__puppeteer__schedule_propose"];

/// The watched tool calls of one run still waiting for their result, per set.
#[derive(Default)]
pub struct SessionToolWatch {
    pending: HashSet<String>,
    pending_schedules: HashSet<String>,
}

fn blocks<'a>(msg: &'a Value, block_type: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
    msg.pointer("/message/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |b| b.get("type").and_then(Value::as_str) == Some(block_type))
}

/// Whether `msg` brings the successful result of a call to one of `tools`; their calls
/// still waiting are kept in `pending`.
fn watch(pending: &mut HashSet<String>, tools: &[&str], msg: &Value) -> bool {
    match msg.get("type").and_then(Value::as_str) {
        Some("assistant") => {
            for b in blocks(msg, "tool_use") {
                let name = b.get("name").and_then(Value::as_str).unwrap_or_default();
                if let (true, Some(id)) = (tools.contains(&name), b.get("id").and_then(Value::as_str)) {
                    pending.insert(id.to_string());
                }
            }
            false
        }
        Some("user") => {
            let mut changed = false;
            for b in blocks(msg, "tool_result") {
                let Some(id) = b.get("tool_use_id").and_then(Value::as_str) else { continue };
                let failed = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                changed |= pending.remove(id) && !failed;
            }
            changed
        }
        _ => false,
    }
}

impl SessionToolWatch {
    /// Whether `msg` brings the successful result of a session tool call: the run lists changed.
    pub fn lists_changed(&mut self, msg: &Value) -> bool {
        watch(&mut self.pending, &TOOLS, msg)
    }

    /// Whether `msg` brings the successful result of `schedule_propose`: a proposal was written.
    pub fn schedules_changed(&mut self, msg: &Value) -> bool {
        watch(&mut self.pending_schedules, &SCHEDULE_TOOLS, msg)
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

    /// The drain feeds each message to both checks, in this order.
    fn both(w: &mut SessionToolWatch, msg: &Value) -> (bool, bool) {
        (w.lists_changed(msg), w.schedules_changed(msg))
    }

    #[test]
    fn a_schedule_proposal_changes_the_schedules_once() {
        let mut w = SessionToolWatch::default();
        assert_eq!(both(&mut w, &call("t1", "mcp__puppeteer__schedule_propose")), (false, false));
        assert_eq!(both(&mut w, &result("t1", false)), (false, true));
        assert_eq!(both(&mut w, &result("t1", false)), (false, false), "a replay changes nothing more");
        // A refused proposal wrote nothing.
        both(&mut w, &call("t2", "mcp__puppeteer__schedule_propose"));
        assert_eq!(both(&mut w, &result("t2", true)), (false, false));
        // A session tool still changes only the lists.
        both(&mut w, &call("t3", "mcp__puppeteer__session_archive"));
        assert_eq!(both(&mut w, &result("t3", false)), (true, false));
        both(&mut w, &call("t4", "mcp__other__schedule_propose"));
        assert_eq!(both(&mut w, &result("t4", false)), (false, false));
    }

    #[test]
    fn two_proposals_in_one_turn_each_change_the_schedules() {
        let mut w = SessionToolWatch::default();
        let calls = json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": "a", "name": "mcp__puppeteer__schedule_propose", "input": {} },
            { "type": "tool_use", "id": "b", "name": "mcp__puppeteer__schedule_propose", "input": {} } ] } });
        both(&mut w, &calls);
        assert!(w.schedules_changed(&result("a", false)));
        assert!(w.schedules_changed(&result("b", false)));
        assert!(w.pending_schedules.is_empty());
    }

    // Codex emits the same `tool_use` / `tool_result` shape (sidecar-codex `emitToolUse` /
    // `emitToolResult`), with `role` set: the same check hears its proposals.
    #[test]
    fn a_codex_proposal_changes_the_schedules() {
        let mut w = SessionToolWatch::default();
        w.schedules_changed(&json!({ "type": "assistant", "message": { "role": "assistant", "content": [
            { "type": "tool_use", "id": "c1", "name": "mcp__puppeteer__schedule_propose", "input": {} } ] } }));
        assert!(w.schedules_changed(&json!({ "type": "user", "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": "c1", "content": "ok", "is_error": false } ] } })));
    }

    // The drain tells every window once a proposal is written.
    #[test]
    fn the_drain_emits_schedules_changed_after_a_proposal() {
        let drain = include_str!("sidecar/drain_line.rs").replace("\r\n", "\n");
        let hook = drain.find("if session_tools.schedules_changed(v) {").expect("the drain checks for proposals");
        assert!(drain[hook..].trim_start_matches("if session_tools.schedules_changed(v) {").trim_start().starts_with("crate::schedules::commands::changed(app);"));
    }
}
