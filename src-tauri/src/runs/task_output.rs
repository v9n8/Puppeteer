//! Live output of a running Bash command, view-only. The Claude sidecar tails
//! the file the CLI writes the command's output to (`sidecar/task-output-tail.mjs`)
//! and sends each new part as `_puppeteer_task_output {task_id, tool_use_id,
//! text, skipped?}`. The drain hands it to the session view on
//! `run:task_output:{run_id}` and nowhere else: not to the run log, not to the
//! remote stream (the final tool result carries the real output), so a token a
//! command prints stays on this machine's screen.

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};

/// Largest part the sidecar reads at once; anything bigger is not its own.
const MAX_TEXT_BYTES: usize = 262_144;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TaskOutput {
    pub task_id: String,
    pub tool_use_id: String,
    pub text: String,
    /// Output before this part was left out (the command wrote faster than it was read).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
}

/// The part a sidecar message carries, or `None` when it is malformed.
pub fn parse(v: &Value) -> Option<TaskOutput> {
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    let out = TaskOutput {
        task_id: text("task_id")?,
        tool_use_id: text("tool_use_id")?,
        text: text("text")?,
        skipped: v.get("skipped").and_then(Value::as_bool).unwrap_or(false),
    };
    (out.text.len() <= MAX_TEXT_BYTES).then_some(out)
}

/// Tells the session view; a malformed part is dropped without a word.
pub fn on_output(app: &AppHandle, run_id: &str, v: &Value) {
    if let Some(out) = parse(v) {
        let _ = app.emit(&format!("run:task_output:{run_id}"), &out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_well_formed_part_is_kept_as_sent() {
        let v = json!({"type": "_puppeteer_task_output", "task_id": "b1", "tool_use_id": "toolu_1", "text": "line 1\n"});
        let out = parse(&v).unwrap();
        assert_eq!(out, TaskOutput { task_id: "b1".into(), tool_use_id: "toolu_1".into(), text: "line 1\n".into(), skipped: false });
        assert_eq!(serde_json::to_value(&out).unwrap(), json!({"task_id": "b1", "tool_use_id": "toolu_1", "text": "line 1\n"}));
        let skipped = parse(&json!({"task_id": "b1", "tool_use_id": "t", "text": "x", "skipped": true})).unwrap();
        assert_eq!(serde_json::to_value(&skipped).unwrap()["skipped"], json!(true));
    }

    #[test]
    fn a_malformed_part_is_dropped() {
        for v in [
            json!({"task_id": "b1", "tool_use_id": "t"}),
            json!({"task_id": "b1", "tool_use_id": "t", "text": 7}),
            json!({"tool_use_id": "t", "text": "x"}),
            json!({"task_id": ["b1"], "tool_use_id": "t", "text": "x"}),
            json!({"task_id": "b1", "text": "x"}),
            json!({"task_id": "b1", "tool_use_id": "t", "text": "x".repeat(MAX_TEXT_BYTES + 1)}),
        ] {
            assert_eq!(parse(&v), None, "{v}");
        }
        assert!(parse(&json!({"task_id": "b1", "tool_use_id": "t", "text": "x".repeat(MAX_TEXT_BYTES)})).is_some());
    }

    /// The drain needs a live sidecar, so its source is checked: the part has
    /// its own arm before the raw-SDK catch-all (which logs every line and
    /// forwards it to the remote stream), and the handler only emits.
    #[test]
    fn the_drain_only_shows_it() {
        let drain = include_str!("sidecar/drain_line.rs").replace("\r\n", "\n");
        let arm = r#"(Some(v), "_puppeteer_task_output") => crate::runs::task_output::on_output(&app, &run_id, v),"#;
        assert_eq!(drain.matches(arm).count(), 1, "one arm in the drain");
        let catch_all = drain.find("(Some(v), _) =>").unwrap();
        assert!(drain.find(arm).unwrap() < catch_all, "the arm comes before the catch-all");

        let src = include_str!("task_output.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub fn on_output").unwrap()..src.find("#[cfg(test)]").unwrap()];
        for word in ["append_log", "remote", "bus", "tracing", "log::", "#[tauri::command]"] {
            assert!(!body.contains(word), "on_output must not use {word}");
        }
        assert!(!src[..src.find("#[cfg(test)]").unwrap()].contains("#[tauri::command]"));
    }
}
