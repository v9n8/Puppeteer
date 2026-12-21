//! The item-based rollout written by newer Codex CLIs (seen on `codex-tui` 0.177).
//!
//! These rollouts carry no `event_msg` `user_message` / `agent_message`: the
//! conversation is in `event_msg` `item_completed` records instead
//! (`UserMessage`, `AgentMessage`, `Reasoning`, `CommandExecution`, …), and
//! shell commands run through a `custom_tool_call` named `exec` whose input is a
//! JS script calling `tools.exec_command`. Only the command itself is worth
//! showing, and its `CommandExecution` item already carries it with its output.

use serde_json::Value;
use std::collections::HashSet;

/// What an `item_completed` item adds to the transcript.
pub(super) enum Item {
    /// The user's words, before the session-framing strip.
    User(String),
    /// One assistant text line.
    Agent(Value),
    /// Thinking or tool lines.
    Lines(Vec<Value>),
}

/// A `task_started` event: the start of a turn.
pub(super) fn is_turn_start(v: &Value) -> bool {
    event_type(v) == Some("task_started")
}

/// The turns (counted by [`is_turn_start`], from 0 before the first) whose text
/// is in the older `event_msg` `user_message` / `agent_message` vocabulary, so
/// their items must not add it a second time. Only the lines that can be one of
/// those events are parsed: the rollout is read again line by line afterwards,
/// and holding every record of a long one at once would be costly.
pub(super) fn legacy_turns(raw: &str) -> HashSet<usize> {
    let mut legacy = HashSet::new();
    let mut turn = 0usize;
    for line in raw.lines() {
        if !["task_started", "user_message", "agent_message"].iter().any(|k| line.contains(k)) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if is_turn_start(&v) {
            turn += 1;
        } else if matches!(event_type(&v), Some("user_message" | "agent_message")) {
            legacy.insert(turn);
        }
    }
    legacy
}

fn event_type(v: &Value) -> Option<&str> {
    if v.get("type").and_then(|x| x.as_str()) != Some("event_msg") {
        return None;
    }
    v.get("payload")?.get("type")?.as_str()
}

/// Translate one `item_completed` item. `None` for an item with nothing to show
/// (an empty reasoning, a `clock.sleep` extension whose `function_call` is
/// already shown, or a type not known yet).
pub(super) fn translate(item: &Value) -> Option<Item> {
    match item.get("type").and_then(|x| x.as_str())? {
        "UserMessage" => Some(Item::User(texts(item.get("content")?))),
        "AgentMessage" => {
            let text = texts(item.get("content")?);
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            let mut message = serde_json::json!({
                "role": "assistant",
                "content": [{ "type": "text", "text": text }],
            });
            // commentary / final_answer: which text is the answer (as the live sidecar sends it).
            if let Some(phase) = item.get("phase").and_then(|x| x.as_str()).filter(|p| !p.is_empty()) {
                message["phase"] = Value::from(phase);
            }
            Some(Item::Agent(serde_json::json!({ "type": "assistant", "message": message })))
        }
        "Reasoning" => {
            // Most reasoning is encrypted: only a summary heading, when any, is plain text.
            let mut parts = Vec::new();
            for key in ["summary_text", "raw_content"] {
                for part in item.get(key).and_then(|x| x.as_array()).into_iter().flatten() {
                    if let Some(t) = part.as_str().or_else(|| part.get("text").and_then(|x| x.as_str())) {
                        parts.push(t);
                    }
                }
            }
            let text = parts.join("\n");
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            Some(Item::Lines(vec![serde_json::json!({
                "type": "assistant",
                "message": { "role": "assistant", "content": [{ "type": "thinking", "thinking": text }] },
            })]))
        }
        "CommandExecution" => Some(Item::Lines(command_lines(item))),
        _ => None,
    }
}

/// `Bash` tool_use + tool_result for a command, as the live sidecar shows it.
fn command_lines(item: &Value) -> Vec<Value> {
    let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("");
    let command = match item.get("command") {
        // `["/bin/zsh", "-lc", "<script>"]`: the script is what was asked for.
        Some(Value::Array(argv)) => match argv.as_slice() {
            [_, flag, script] if matches!(flag.as_str(), Some("-c" | "-lc")) => {
                script.as_str().unwrap_or_default().to_string()
            }
            _ => argv.iter().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(" "),
        },
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let output = item.get("aggregated_output").and_then(|x| x.as_str()).unwrap_or("");
    let exit_code = item.get("exit_code").and_then(|x| x.as_i64());
    let status = item.get("status").and_then(|x| x.as_str());
    let is_error = exit_code.is_some_and(|c| c != 0) || matches!(status, Some("failed" | "declined"));
    vec![
        serde_json::json!({
            "type": "assistant",
            "message": { "role": "assistant", "content": [
                { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } }
            ] },
        }),
        serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": id, "content": output, "is_error": is_error }
            ] },
        }),
    ]
}

/// An `exec` script that runs shell commands: each one is shown from its own
/// `CommandExecution` item, so the script and its output would only repeat it.
fn is_shell_wrapper(call: &Value) -> bool {
    call.get("name").and_then(|x| x.as_str()) == Some("exec")
        && call
            .get("input")
            .and_then(|x| x.as_str())
            .is_some_and(|s| s.contains("tools.exec_command") || s.contains("tools.write_stdin"))
}

/// A `custom_tool_call` that is not a shell wrapper (e.g. an `exec` script
/// calling a web tool, or an older CLI's freeform `apply_patch`). Its freeform
/// input goes in as `{input}`, the arguments of the same tool as a
/// `function_call`, so both show the same card.
pub(super) fn custom_call_line(call: &Value, hidden_calls: &mut HashSet<String>) -> Option<Value> {
    let id = call.get("call_id").and_then(|x| x.as_str());
    if is_shell_wrapper(call) {
        if let Some(id) = id {
            hidden_calls.insert(id.to_string());
        }
        return None;
    }
    let name = call.get("name").and_then(|x| x.as_str()).unwrap_or("tool");
    let id = id.unwrap_or("");
    let args = serde_json::json!({ "input": call.get("input").cloned().unwrap_or(Value::Null) });
    let (name, input) = super::map_function_call(name, &args);
    Some(serde_json::json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [
            { "type": "tool_use", "id": id, "name": name, "input": input }
        ] },
    }))
}

/// The output of a `custom_tool_call`: a string, or `input_text` parts.
pub(super) fn custom_output_line(out: &Value, hidden_calls: &HashSet<String>) -> Option<Value> {
    let id = out.get("call_id").and_then(|x| x.as_str()).unwrap_or("");
    if hidden_calls.contains(id) {
        return None;
    }
    let content = match out.get("output") {
        Some(Value::String(s)) => s.clone(),
        Some(parts) => texts(parts),
        None => String::new(),
    };
    Some(serde_json::json!({
        "type": "user",
        "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": id, "content": content, "is_error": false }
        ] },
    }))
}

/// A mirrored user `line` with its prompt time (`at`, see `runs::turn_marks`):
/// the rollout `record`'s own `timestamp`, when it has a readable one.
pub(super) fn with_at(mut line: Value, record: &Value) -> Value {
    if let Some(at) = crate::runs::turn_marks::timestamp_ms(record) {
        line["at"] = Value::from(at);
    }
    line
}

/// The answer's end mark for a `task_complete` `record`: its `duration_ms`,
/// finished at the record's `timestamp`. `None` without either: no time is
/// guessed (an interrupted turn has no `task_complete` at all).
pub(super) fn turn_end_line(record: &Value) -> Option<Value> {
    let duration = record.get("payload")?.get("duration_ms")?.as_i64()?;
    let at = crate::runs::turn_marks::timestamp_ms(record)?;
    Some(crate::runs::turn_marks::turn_end(at, Some(duration)))
}

/// The text parts of a content array (`{type: "text"|"Text"|"input_text", text}`), joined.
fn texts(content: &Value) -> String {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text").and_then(|x| x.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::super::parse_codex_rollout;
    use std::io::Write;
    use std::path::PathBuf;

    fn temp_file(name: &str, content: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("puppeteer_codex_items_{}_{}.jsonl", name, std::process::id()));
        std::fs::File::create(&p).unwrap().write_all(content.as_bytes()).unwrap();
        p
    }

    /// Trimmed from a codex-tui 0.177.1 rollout: no `user_message` / `agent_message` events.
    const ITEMS_ROLLOUT: &str = concat!(
        r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-3","originator":"codex-tui"}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>x</environment_context>"}]}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"Fix the sync"}]}}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Reading the repo first."}],"phase":"commentary"}}}"#, "\n",
        r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"c1","input":"text(await tools.exec_command({cmd:`git status`}))"}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"exec-1","command":["/bin/zsh","-lc","git status"],"aggregated_output":"On branch main","exit_code":0,"status":"completed"}}}"#, "\n",
        r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"c1","output":[{"type":"input_text","text":"Script completed"}]}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","summary_text":[],"raw_content":[]}}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","summary_text":["**Checking the watcher**"],"raw_content":[]}}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"exec-2","command":["/bin/zsh","-lc","false"],"aggregated_output":"","exit_code":1,"status":"completed"}}}"#, "\n",
        r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Done."}],"phase":"final_answer"}}}"#, "\n",
    );

    fn log_lines(log: &str) -> Vec<serde_json::Value> {
        log.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn item_rollout_shows_prompt_answers_thinking_and_commands() {
        let f = temp_file("items", ITEMS_ROLLOUT);
        let p = parse_codex_rollout(&f, "/proj").expect("should parse");
        let _ = std::fs::remove_file(&f);
        assert_eq!(p.title, "Fix the sync");
        assert_eq!(p.turn_count, 2);
        let lines = log_lines(&p.log);
        // user, commentary, Bash use + result, thinking, Bash use + result, answer.
        assert_eq!(lines.len(), 8, "{}", p.log);
        assert_eq!(lines[0]["message"]["content"], "Fix the sync");
        assert_eq!(lines[1]["message"]["phase"], "commentary");
        assert_eq!(lines[2]["message"]["content"][0]["name"], "Bash");
        assert_eq!(lines[2]["message"]["content"][0]["input"]["command"], "git status");
        assert_eq!(lines[3]["message"]["content"][0]["content"], "On branch main");
        assert_eq!(lines[4]["message"]["content"][0]["thinking"], "**Checking the watcher**");
        assert_eq!(lines[6]["message"]["content"][0]["is_error"], true);
        assert_eq!(lines[7]["message"]["content"][0]["text"], "Done.");
        // The exec wrapper and its output are not shown next to the command.
        assert!(!p.log.contains("Script completed"));
        assert!(!p.log.contains("environment_context"));
    }

    #[test]
    fn exec_script_without_a_command_is_shown() {
        let rollout = concat!(
            r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-4"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"c9","input":"text(await tools.web__run({q:`codex`}))"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"c9","output":[{"type":"input_text","text":"3 results"}]}}"#, "\n",
        );
        let f = temp_file("exec", rollout);
        let p = parse_codex_rollout(&f, "/proj").expect("should parse");
        let _ = std::fs::remove_file(&f);
        let lines = log_lines(&p.log);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["message"]["content"][0]["name"], "exec");
        assert_eq!(lines[1]["message"]["content"][0]["content"], "3 results");
    }

    #[test]
    fn a_turn_with_legacy_text_is_not_shown_twice() {
        let rollout = concat!(
            r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-5"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"Old turn"}]}}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"user_message","message":"Old turn"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Old answer"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Old answer"}]}}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"New turn"}]}}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"New answer"}]}}}"#, "\n",
        );
        let f = temp_file("mixed", rollout);
        let p = parse_codex_rollout(&f, "/proj").expect("should parse");
        let _ = std::fs::remove_file(&f);
        assert_eq!(p.log.matches("Old turn").count(), 1, "{}", p.log);
        assert_eq!(p.log.matches("Old answer").count(), 1);
        assert_eq!(p.log.matches("New turn").count(), 1);
        assert_eq!(p.turn_count, 2);
        assert_eq!(p.title, "Old turn");
    }

    #[test]
    fn a_freeform_apply_patch_shows_as_an_edit() {
        // Older CLIs: the patch as a `custom_tool_call`, in a turn with the older text events.
        // A command output naming `task_started` does not start a turn.
        let rollout = concat!(
            r#"{"type":"session_meta","payload":{"cwd":"/proj","id":"thread-6"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"user_message","message":"Edit a.ts"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c0","output":"grep task_started"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","call_id":"c1","input":"*** Begin Patch\n*** Update File: a.ts\n-old\n+new\n*** End Patch"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"c1","output":"Success"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Edited."}]}}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Edited."}}"#, "\n",
        );
        let f = temp_file("patch", rollout);
        let p = parse_codex_rollout(&f, "/proj").expect("should parse");
        let _ = std::fs::remove_file(&f);
        let use_ = log_lines(&p.log).into_iter().find(|l| l["message"]["content"][0]["type"] == "tool_use").unwrap();
        assert_eq!(use_["message"]["content"][0]["name"], "Edit");
        assert!(use_["message"]["content"][0]["input"]["input"].as_str().unwrap().contains("*** Update File: a.ts"));
        assert_eq!(p.log.matches("Edited.").count(), 1, "{}", p.log);
    }

    #[test]
    fn prompts_carry_their_time_and_a_completed_task_ends_the_answer() {
        let rollout = concat!(
            r#"{"timestamp":"2026-12-21T07:30:00.000Z","type":"session_meta","payload":{"cwd":"/proj","id":"thread-7"}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:32:00.000Z","type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:32:00.000Z","type":"event_msg","payload":{"type":"user_message","message":"Old style"}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:32:30.000Z","type":"event_msg","payload":{"type":"agent_message","message":"Ok."}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:34:41.000Z","type":"event_msg","payload":{"type":"task_complete","duration_ms":161000,"completed_at":1797838481}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:35:00.000Z","type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:35:00.000Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"Item style"}]}}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:35:05.000Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Done."}]}}}"#, "\n",
            r#"{"timestamp":"2026-12-21T07:35:06.000Z","type":"event_msg","payload":{"type":"turn_aborted","reason":"interrupted"}}"#, "\n",
        );
        let f = temp_file("times", rollout);
        let p = parse_codex_rollout(&f, "/proj").expect("should parse");
        let _ = std::fs::remove_file(&f);
        let lines = log_lines(&p.log);
        assert_eq!(lines.len(), 5, "{}", p.log);
        assert_eq!(lines[0]["at"], 1_797_838_320_000_i64);
        assert!(lines[1].get("at").is_none(), "only prompts carry a time");
        assert_eq!(lines[2], serde_json::json!({ "type": "_puppeteer_turn_end", "at": 1_797_838_481_000_i64, "duration_ms": 161_000 }));
        assert_eq!(lines[3]["at"], 1_797_838_500_000_i64);
        // The interrupted turn has no `task_complete`: no end mark.
        assert_eq!(lines[4]["type"], "assistant");
    }

    #[test]
    fn a_task_complete_without_a_duration_or_time_logs_no_mark() {
        use super::turn_end_line;
        let no_duration = serde_json::json!({ "timestamp": "2026-12-21T07:34:41.000Z", "type": "event_msg", "payload": { "type": "task_complete" } });
        let no_time = serde_json::json!({ "type": "event_msg", "payload": { "type": "task_complete", "duration_ms": 5 } });
        assert_eq!(turn_end_line(&no_duration), None);
        assert_eq!(turn_end_line(&no_time), None);
    }
}
