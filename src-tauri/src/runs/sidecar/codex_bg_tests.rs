//! The Codex sidecar sends its background terminals as the Claude-shaped
//! `background_tasks_changed` line (sidecar-codex/bg-terminals.mjs). These pin
//! that the engine-agnostic drain helpers read that exact line: the session is
//! kept open while a terminal lives and may close once the list is empty.

use super::*;
use crate::runs::bg_tasks::{blocking_tasks, merge_started};

fn codex_terminals(ids: &[&str]) -> Value {
    let tasks: Vec<Value> = ids
        .iter()
        .map(|id| serde_json::json!({ "task_id": id, "task_type": "terminal", "description": format!("run {id}") }))
        .collect();
    serde_json::json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": tasks })
}

#[test]
fn codex_terminals_are_blocking_tasks_in_the_webview_shape() {
    let line = codex_terminals(&["p1", "7"]);
    assert_eq!(count_blocking_bg_tasks(&line["tasks"]), 2);
    let tasks = merge_started(&[], blocking_tasks(&line["tasks"]), "2026-12-09T00:00:00Z");
    assert_eq!(tasks.len(), 2);
    assert_eq!(
        serde_json::to_value(&tasks[0]).unwrap(),
        serde_json::json!({
            "task_id": "p1", "task_type": "terminal", "description": "run p1",
            "started_at": "2026-12-09T00:00:00Z",
        })
    );
}

#[test]
fn a_live_codex_terminal_keeps_stdin_open_and_an_empty_list_lets_it_close() {
    let result = serde_json::json!({ "type": "result", "subtype": "success", "num_turns": 1 });
    let live = count_blocking_bg_tasks(&codex_terminals(&["p1"])["tasks"]);
    assert!(!result_should_close_stdin(&result, live, true));
    let empty = codex_terminals(&[]);
    let left = count_blocking_bg_tasks(&empty["tasks"]);
    assert!(result_should_close_stdin(&result, left, true));
    assert!(drain_should_close_stdin(left, true, false));
    // The list line is not a wake-up turn: it does not disarm the deferred close.
    assert!(!is_wake_activity(&empty));
}
