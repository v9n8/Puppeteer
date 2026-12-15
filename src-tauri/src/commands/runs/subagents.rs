//! A run's sub-agents read from disk for the agents panel (UX-113), so one
//! whose Agent card lies outside the loaded part of the log still shows:
//! `get_run_subagent_records` scans the whole run log for the Agent calls and
//! their task events, `get_subagent_transcript` reads one sub-agent's own
//! transcript. The CLI hands out a task's `output_file` as a symlink in its
//! temp dir, which a /tmp sweep removes; it points at the file read here, next
//! to the session's transcript. Both only read, like `get_run_log`, so a
//! Controller may call them (no `LOCAL_ONLY_COMMANDS` entry).

use super::{fetch_run_log_row, resolve_log_source, resolve_transcript, truncate_chars};
use crate::db::Db;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tauri::State;

/// Longest string kept from a prompt, a result or a transcript message: a
/// pasted file or a whole file read would otherwise cross IPC in full.
const TEXT_MAX: usize = 8000;
/// Transcript records sent at most: the latest ones.
const TRANSCRIPT_RECORDS_MAX: usize = 2000;
/// Agent call input the panel reads.
const AGENT_INPUT_KEYS: [&str; 5] = ["description", "subagent_type", "run_in_background", "prompt", "model"];

#[derive(Debug, Serialize)]
pub struct SubagentRecords {
    pub records: Vec<String>,
}

fn is_agent_tool(name: &str) -> bool {
    name.eq_ignore_ascii_case("agent") || name.eq_ignore_ascii_case("task")
}

fn clip(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(truncate_chars(s, TEXT_MAX)),
        other => other.clone(),
    }
}

/// A tool result's text: a string, or the text blocks of an array.
fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn pick(v: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| v.get(*k).map(|x| (k.to_string(), x.clone())))
        .collect()
}

/// The run-log records that list every sub-agent of a run: its Agent calls
/// (input reduced to what the panel reads), their results, the
/// `task_started` of each, its latest `task_progress` and its `task_notification` (with the hand-back
/// report, the background agent's final answer). In log order, so the
/// webview's own parser builds the cards from them.
pub(crate) fn subagent_records<I: IntoIterator<Item = String>>(lines: I) -> Vec<String> {
    let mut ids: HashSet<String> = HashSet::new();
    let mut out: Vec<Option<String>> = Vec::new();
    // Agent call id → slot of its latest progress, emptied when a newer one comes.
    let mut progress_at: HashMap<String, usize> = HashMap::new();
    for line in lines {
        // Cheap substring checks before a JSON parse: most records never match.
        let agent_call = line.contains("\"tool_use\"") && (line.contains("\"Agent\"") || line.contains("\"Task\""));
        let task_event = line.contains("\"subtype\":\"task_");
        let agent_result = line.contains("tool_result") && ids.iter().any(|id| line.contains(id.as_str()));
        if !agent_call && !task_event && !agent_result {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        if ty == "system" {
            let Some(tool_id) = v.get("tool_use_id").and_then(Value::as_str) else { continue };
            if !ids.contains(tool_id) {
                continue;
            }
            match v.get("subtype").and_then(Value::as_str) {
                // Whether it runs in the background: the CLI may decide so with no flag in the call (UX-115).
                Some("task_started") => {
                    let rec = pick(&v, &["type", "subtype", "task_id", "tool_use_id", "is_backgrounded"]);
                    out.push(Some(Value::Object(rec).to_string()));
                }
                Some("task_progress") => {
                    let rec = pick(&v, &["type", "subtype", "task_id", "tool_use_id", "usage", "last_tool_name", "summary"]);
                    if let Some(at) = progress_at.insert(tool_id.to_string(), out.len()) {
                        out[at] = None;
                    }
                    out.push(Some(Value::Object(rec).to_string()));
                }
                Some("task_notification") => {
                    let mut rec = pick(&v, &["type", "subtype", "task_id", "tool_use_id", "status", "usage", "summary"]);
                    if let Some(text) = v.pointer("/handback_report/text").and_then(Value::as_str) {
                        rec.insert("handback_report".into(), json!({ "text": text }));
                    }
                    out.push(Some(Value::Object(rec).to_string()));
                }
                _ => {}
            }
            continue;
        }
        let Some(content) = v.pointer("/message/content").and_then(Value::as_array) else { continue };
        let mut kept: Vec<Value> = Vec::new();
        for block in content {
            let str_of = |k: &str| block.get(k).and_then(Value::as_str).unwrap_or("");
            match (ty, str_of("type")) {
                ("assistant", "tool_use") if is_agent_tool(str_of("name")) => {
                    let mut input = Map::new();
                    if let Some(obj) = block.get("input").and_then(Value::as_object) {
                        for k in AGENT_INPUT_KEYS {
                            if let Some(x) = obj.get(k) {
                                input.insert(k.to_string(), clip(x));
                            }
                        }
                    }
                    ids.insert(str_of("id").to_string());
                    kept.push(json!({ "type": "tool_use", "id": str_of("id"), "name": str_of("name"), "input": input }));
                }
                ("user", "tool_result") if ids.contains(str_of("tool_use_id")) => {
                    kept.push(json!({
                        "type": "tool_result",
                        "tool_use_id": str_of("tool_use_id"),
                        "is_error": block.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                        "content": truncate_chars(&result_text(block.get("content")), TEXT_MAX),
                    }));
                }
                _ => {}
            }
        }
        if kept.is_empty() {
            continue;
        }
        let mut rec = json!({ "type": ty, "message": { "content": kept } });
        if let Some(parent) = v.get("parent_tool_use_id").filter(|p| p.is_string()) {
            rec["parent_tool_use_id"] = parent.clone();
        }
        out.push(Some(rec.to_string()));
    }
    out.into_iter().flatten().collect()
}

/// A sub-agent's transcript for the session transcript `<sid>.jsonl`:
/// `<sid>/subagents/agent-<task>.jsonl`. The task id comes from the webview,
/// so it may only be a plain name, and the file it resolves to (symlinks
/// followed) must sit in that folder.
pub(crate) fn subagent_transcript_path(session_transcript: &Path, task_id: &str) -> Result<PathBuf, String> {
    let plain = !task_id.is_empty()
        && task_id.len() <= 64
        && task_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return Err(format!("not a task id: {task_id:?}"));
    }
    let dir = session_transcript.with_extension("").join("subagents");
    let file = dir.join(format!("agent-{task_id}.jsonl"));
    let (Ok(dir), Ok(file)) = (dir.canonicalize(), file.canonicalize()) else {
        return Err("no transcript for this sub-agent".into());
    };
    if !file.starts_with(&dir) || !file.is_file() {
        return Err("the sub-agent's transcript is outside its session folder".into());
    }
    Ok(file)
}

/// Cut every long string; drop images, whose data a cut would break.
fn clip_all(v: &mut Value) {
    match v {
        Value::String(s) if s.len() > TEXT_MAX => *s = truncate_chars(s, TEXT_MAX),
        Value::Array(items) => {
            items.retain(|x| x.get("type").and_then(Value::as_str) != Some("image"));
            items.iter_mut().for_each(clip_all);
        }
        Value::Object(fields) => fields.values_mut().for_each(clip_all),
        _ => {}
    }
}

/// The latest user / assistant records of a sub-agent transcript, without the
/// CLI's `toolUseResult` copy of each result and with long strings cut.
pub(crate) fn transcript_records<I: IntoIterator<Item = String>>(lines: I) -> Vec<String> {
    let mut out: VecDeque<String> = VecDeque::new();
    for line in lines {
        let Ok(mut v) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(fields) = v.as_object_mut() else { continue };
        if !matches!(fields.get("type").and_then(Value::as_str), Some("user" | "assistant")) {
            continue;
        }
        fields.remove("toolUseResult");
        if let Some(message) = fields.get_mut("message") {
            clip_all(message);
        }
        out.push_back(v.to_string());
        if out.len() > TRANSCRIPT_RECORDS_MAX {
            out.pop_front();
        }
    }
    out.into()
}

fn read_lines(path: &Path) -> Result<impl Iterator<Item = String>, String> {
    let file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    Ok(BufReader::with_capacity(256 * 1024, file).lines().map_while(Result::ok))
}

#[tauri::command]
pub async fn get_run_subagent_records(db: State<'_, Db>, run_id: String) -> Result<SubagentRecords, String> {
    let row = fetch_run_log_row(db.inner(), &run_id).await?;
    let Some((_, path)) = resolve_log_source(&row, &run_id) else {
        return Ok(SubagentRecords { records: Vec::new() });
    };
    Ok(SubagentRecords { records: subagent_records(read_lines(&path)?) })
}

/// The transcript file of one sub-agent of a run. Also read by the routing
/// cost (`runs::routing::subagent_cost`), which lives outside this module.
pub(crate) async fn run_subagent_transcript(db: &Db, run_id: &str, task_id: &str) -> Result<PathBuf, String> {
    let row = fetch_run_log_row(db, run_id).await?;
    let transcript = resolve_transcript(&row).ok_or("this run has no transcript")?;
    subagent_transcript_path(&transcript, task_id)
}

#[tauri::command]
pub async fn get_subagent_transcript(
    db: State<'_, Db>,
    run_id: String,
    task_id: String,
) -> Result<SubagentRecords, String> {
    let path = run_subagent_transcript(db.inner(), &run_id, &task_id).await?;
    Ok(SubagentRecords { records: transcript_records(read_lines(&path)?) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[Value]) -> Vec<String> {
        v.iter().map(Value::to_string).collect()
    }
    fn parsed(records: &[String]) -> Vec<Value> {
        records.iter().map(|r| serde_json::from_str(r).unwrap()).collect()
    }

    #[test]
    fn the_run_log_keeps_only_agent_calls_their_results_and_latest_progress() {
        let log = lines(&[
            json!({"type":"assistant","message":{"content":[
                {"type":"text","text":"starting"},
                {"type":"tool_use","id":"t-agent","name":"Agent","input":{"description":"Look","subagent_type":"Explore","prompt":"p".repeat(9000),"run_in_background":true,"extra":"x"}},
                {"type":"tool_use","id":"t-bash","name":"Bash","input":{"command":"ls"}}]}}),
            json!({"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"t-agent","is_backgrounded":true,"prompt":"p","uuid":"u"}),
            json!({"type":"system","subtype":"task_progress","task_id":"a1","tool_use_id":"t-agent","usage":{"tool_uses":1},"last_tool_name":"Read","uuid":"u"}),
            json!({"type":"system","subtype":"task_progress","task_id":"b1","tool_use_id":"t-bash","usage":{"tool_uses":1}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t-bash","content":"files"}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t-agent","content":[{"type":"text","text":"launched"}]}]}}),
            json!({"type":"assistant","parent_tool_use_id":"t-agent","message":{"content":[{"type":"tool_use","id":"t-read","name":"Read","input":{}}]}}),
            json!({"type":"system","subtype":"task_progress","task_id":"a1","tool_use_id":"t-agent","usage":{"tool_uses":2},"last_tool_name":"Grep"}),
            json!({"type":"system","subtype":"task_notification","task_id":"a1","tool_use_id":"t-agent","status":"completed","output_file":"/tmp/x","handback":"send","handback_report":{"text":"The report","extra":1}}),
        ]);
        let out = parsed(&subagent_records(log));
        assert_eq!(out.len(), 5, "{out:#?}");
        let call = &out[0]["message"]["content"];
        assert_eq!(call.as_array().unwrap().len(), 1, "only the Agent call");
        assert_eq!(call[0]["input"]["description"], "Look");
        assert_eq!(call[0]["input"]["run_in_background"], true);
        assert!(call[0]["input"].get("extra").is_none());
        assert_eq!(call[0]["input"]["prompt"].as_str().unwrap().chars().count(), TEXT_MAX);
        assert_eq!(
            out[1],
            json!({"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"t-agent","is_backgrounded":true}),
            "the start says whether it runs in the background"
        );
        assert_eq!(out[2]["message"]["content"][0]["content"], "launched");
        assert_eq!(out[3]["last_tool_name"], "Grep", "the older progress gave way");
        assert!(out[3].get("uuid").is_none());
        assert_eq!(out[4]["status"], "completed");
        assert_eq!(out[4]["handback_report"], json!({"text":"The report"}));
        assert!(out[4].get("output_file").is_none());
    }

    #[test]
    fn a_nested_agent_call_keeps_its_parent() {
        let log = lines(&[
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"outer","name":"Task","input":{}}]}}),
            json!({"type":"assistant","parent_tool_use_id":"outer","message":{"content":[{"type":"tool_use","id":"inner","name":"Agent","input":{}}]}}),
        ]);
        let out = parsed(&subagent_records(log));
        assert_eq!(out.len(), 2);
        assert_eq!(out[1]["parent_tool_use_id"], "outer");
        assert!(out[0].get("parent_tool_use_id").is_none());
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer_subagents_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_task_id_finds_its_transcript_next_to_the_session_and_nothing_else() {
        let root = temp_dir("path");
        let session = root.join("sid-1.jsonl");
        fs::write(&session, "{}").unwrap();
        let subagents = root.join("sid-1").join("subagents");
        fs::create_dir_all(&subagents).unwrap();
        fs::write(subagents.join("agent-a1b2.jsonl"), "{}").unwrap();
        fs::write(root.join("secret.jsonl"), "{}").unwrap();

        let found = subagent_transcript_path(&session, "a1b2").unwrap();
        assert!(found.ends_with("sid-1/subagents/agent-a1b2.jsonl"));
        for bad in ["", "../secret", "a/b", "a.b", &"x".repeat(65)] {
            assert!(subagent_transcript_path(&session, bad).is_err(), "{bad:?}");
        }
        assert!(subagent_transcript_path(&session, "missing").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("secret.jsonl"), subagents.join("agent-out.jsonl")).unwrap();
            assert!(subagent_transcript_path(&session, "out").is_err(), "a symlink out of the folder");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_transcript_keeps_messages_without_the_result_copy_and_with_long_text_cut() {
        let long = "y".repeat(TEXT_MAX + 50);
        let log = lines(&[
            json!({"type":"user","message":{"role":"user","content":"Do the thing"}}),
            json!({"type":"attachment","attachment":{}}),
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"r1","name":"Read","input":{"file_path":"a.rs"}}]}}),
            json!({"type":"user","toolUseResult":{"file":long},"message":{"content":[
                {"type":"tool_result","tool_use_id":"r1","content":long},
                {"type":"image","source":{"type":"base64","data":long}}]}}),
        ]);
        let out = parsed(&transcript_records(log));
        assert_eq!(out.len(), 3, "the attachment is left out");
        assert!(out[2].get("toolUseResult").is_none());
        let blocks = out[2]["message"]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 1, "the image is dropped");
        assert_eq!(blocks[0]["content"].as_str().unwrap().len(), TEXT_MAX);
    }

    #[test]
    fn a_long_transcript_sends_its_latest_records() {
        let log: Vec<String> = (0..TRANSCRIPT_RECORDS_MAX + 3)
            .map(|i| json!({"type":"assistant","message":{"content":[{"type":"text","text":i.to_string()}]}}).to_string())
            .collect();
        let out = parsed(&transcript_records(log));
        assert_eq!(out.len(), TRANSCRIPT_RECORDS_MAX);
        assert_eq!(out[0]["message"]["content"][0]["text"], "3");
    }
}
