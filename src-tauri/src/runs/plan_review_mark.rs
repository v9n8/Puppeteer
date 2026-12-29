//! The `_puppeteer_plan_review_pending` log record: a Codex plan turn ended and
//! its plan review (Approve / Keep planning) is still waiting, so the drain keeps
//! the session open (`codex_plan_mode::holds_open`). The prompt itself lives in
//! memory only; this line lets a resume after the app closed tell "plan not
//! approved yet" from a turn cut mid-edit.
//!
//! Known gaps, both falling back to the "cut off" message: a review pending
//! while background tasks were live at the `result` gets no mark (the session
//! was not held for the review alone, and those tasks may have been writing);
//! a quit before the drain flushed its log buffer loses the mark. An Approve
//! the app closed on before Codex took the implementing turn leaves the mark
//! last, so the agent asks the user again.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

use crate::commands::runs::{fetch_run_log_row, read_records_backwards, resolve_log_source, LogSource};
use crate::db::Db;

pub const MARKER: &str = "_puppeteer_plan_review_pending";

/// Run → the review (spawn generation, request id) last marked, so one hold
/// writes one line however many `result`s arrive while it waits.
static MARKED: LazyLock<Mutex<HashMap<String, (u64, String)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The marker line (newline included) for the review that holds spawn
/// `generation` of `run_id` open, the first time it is asked for that review;
/// `None` after that, or when no review holds the session.
pub fn first_hold(run_id: &str, generation: u64, at: DateTime<Utc>) -> Option<String> {
    let review = (generation, crate::runs::codex_plan_mode::held_review(run_id, generation)?);
    let mut marked = MARKED.lock().unwrap_or_else(|e| e.into_inner());
    if marked.get(run_id) == Some(&review) {
        return None;
    }
    marked.insert(run_id.to_string(), review);
    Some(format!("{}\n", serde_json::json!({ "type": MARKER, "at": at.to_rfc3339_opts(SecondsFormat::Secs, true) })))
}

/// The run was deleted: drop what is kept for it.
pub fn forget(run_id: &str) {
    MARKED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

/// Whether the log tail (`records`, oldest first) ends with a plan review still
/// waiting: walking back, the marker comes before any prompt or reply. A prompt
/// is a `user` record: the host's own for a new message or a steer (which also
/// withdraw the review), Approve's synthetic one, or a tool result of a later
/// turn. Bookkeeping after the marker (`turn_cut`, other `_puppeteer_*` records,
/// a `result`) and lines that are not JSON (the "plan review was withdrawn" log
/// line, a half-written last line) do not count.
pub fn plan_review_pending(records: &[String]) -> bool {
    for line in records.iter().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("type").and_then(Value::as_str) {
            Some(MARKER) => return true,
            Some("user" | "assistant") => return false,
            _ => {}
        }
    }
    false
}

/// [`plan_review_pending`] over the run's own log file, read when the user asks.
/// False when the log cannot be found or read, or is not the file our drain
/// writes: the resume then says "cut off", the safe message.
pub async fn pending_in_log(db: &Db, run_id: &str) -> bool {
    let Ok(row) = fetch_run_log_row(db, run_id).await else { return false };
    let Some((LogSource::Conventional, path)) = resolve_log_source(&row, run_id) else { return false };
    pending_in_file(&path)
}

/// The same window as a resume reads for a pending fork (`commands::runs::resume`).
fn pending_in_file(path: &Path) -> bool {
    read_records_backwards(path, u64::MAX, 200, 4 << 20).is_ok_and(|(records, _)| plan_review_pending(&records))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::permission::{take_pending, track_pending, PermissionRequestEvent};
    use serde_json::json;

    fn request(run_id: &str, request_id: &str, tool: &str, engine: &str) -> PermissionRequestEvent {
        PermissionRequestEvent {
            run_id: run_id.to_string(),
            request_id: request_id.to_string(),
            tool_name: tool.to_string(),
            engine: Some(engine.to_string()),
            ..Default::default()
        }
    }

    fn at() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-29T10:00:00Z").unwrap().into()
    }

    #[test]
    fn a_held_review_is_marked_once() {
        assert_eq!(first_hold("prm-once", 4, at()), None, "nothing waits");
        track_pending(request("prm-once", "a", "ExitPlanMode", "codex"), Some(4));
        let line = first_hold("prm-once", 4, at()).expect("first hold");
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1, "{line}");
        let v: Value = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(v, json!({ "type": "_puppeteer_plan_review_pending", "at": "2026-12-29T10:00:00Z" }));
        assert_eq!(first_hold("prm-once", 4, at()), None, "the same hold");
        assert_eq!(first_hold("prm-once", 5, at()), None, "another spawn's review does not hold it");

        // Answered, then the next plan turn raises a review of its own.
        assert!(take_pending("prm-once", "a").is_some());
        assert_eq!(first_hold("prm-once", 4, at()), None, "answered");
        track_pending(request("prm-once", "b", "ExitPlanMode", "codex"), Some(4));
        assert!(first_hold("prm-once", 4, at()).is_some(), "a new review");
        assert!(take_pending("prm-once", "b").is_some());
        // A request id a new spawn reuses is still a new review.
        track_pending(request("prm-once", "b", "ExitPlanMode", "codex"), Some(5));
        assert!(first_hold("prm-once", 5, at()).is_some(), "a new spawn");
        assert!(take_pending("prm-once", "b").is_some());

        track_pending(request("prm-claude", "c", "ExitPlanMode", "claude"), Some(4));
        assert_eq!(first_hold("prm-claude", 4, at()), None, "Claude's review never holds a session");
        assert!(take_pending("prm-claude", "c").is_some());
        track_pending(request("prm-bash", "d", "Bash", "codex"), Some(4));
        assert_eq!(first_hold("prm-bash", 4, at()), None, "a tool prompt waits inside its turn");
        assert!(take_pending("prm-bash", "d").is_some());

        track_pending(request("prm-forget", "e", "ExitPlanMode", "codex"), Some(1));
        assert!(first_hold("prm-forget", 1, at()).is_some());
        forget("prm-forget");
        assert!(first_hold("prm-forget", 1, at()).is_some(), "forgotten with the run");
        assert!(take_pending("prm-forget", "e").is_some());
    }

    fn lines(records: &[Value]) -> Vec<String> {
        records.iter().map(Value::to_string).collect()
    }

    fn turn() -> Vec<Value> {
        vec![
            json!({ "type": "user", "message": { "role": "user", "content": "Plan the login fix" } }),
            json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "Here is the plan." }] } }),
            json!({ "type": "_puppeteer_turn_end", "at": 1 }),
            json!({ "type": "result", "subtype": "success" }),
            json!({ "type": "_puppeteer_turn_timing", "total_ms": 5 }),
        ]
    }

    fn marker() -> Value {
        json!({ "type": MARKER, "at": "2026-12-29T10:00:00Z" })
    }

    fn cut() -> Value {
        json!({ "type": "_puppeteer_turn_cut", "reason": "app_closed", "at": "2026-12-29T11:00:00Z" })
    }

    fn tail(after: &[Value]) -> Vec<String> {
        let mut records = turn();
        records.push(marker());
        records.extend_from_slice(after);
        lines(&records)
    }

    #[test]
    fn a_waiting_review_is_read_from_the_log_tail() {
        assert!(plan_review_pending(&tail(&[cut()])));
        assert!(plan_review_pending(&tail(&[json!({ "type": "_puppeteer_context_usage", "used": 1 }), cut()])), "bookkeeping");
        assert!(plan_review_pending(&tail(&[json!({ "type": "result", "subtype": "success" }), cut()])), "a later result");
        assert!(plan_review_pending(&tail(&[marker(), cut()])), "two marks");
        // The real shape of a withdrawal (`watchdog_line`): a plain log line. On
        // its own it ends the session (stop, interrupt): the plan was not approved.
        let withdrawn = |why: &str| format!("[log:info] The plan review was withdrawn: {why}.");
        let mut stopped = tail(&[]);
        stopped.push(withdrawn("the session was stopped"));
        stopped.push(cut().to_string());
        assert!(plan_review_pending(&stopped), "withdrawn by a stop");
        // A new message withdraws it, then the host logs the prompt.
        let mut moved_on = tail(&[]);
        moved_on.push(withdrawn("a new message was sent"));
        moved_on.push(json!({ "type": "user", "message": { "role": "user", "content": "Actually, do X" }, "at": 2 }).to_string());
        moved_on.push(cut().to_string());
        assert!(!plan_review_pending(&moved_on), "withdrawn by a new message");
        let steer = json!({ "type": "user", "message": { "role": "user", "content": "and Y" }, "steer": true, "at": 2 });
        assert!(!plan_review_pending(&tail(&[steer, cut()])), "a steer");

        let approved = json!({ "type": "user", "isSynthetic": true, "message": { "role": "user", "content": "The user approved your plan." } });
        let reply = json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "Implementing." }] } });
        assert!(!plan_review_pending(&tail(&[approved, reply.clone(), json!({ "type": "result" })])), "approved");
        let tool_result = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t", "content": "ok" }] } });
        assert!(!plan_review_pending(&tail(&[tool_result, cut()])), "a later turn's tool result");
        assert!(!plan_review_pending(&tail(&[reply, cut()])), "a reply");

        assert!(!plan_review_pending(&lines(&[turn(), vec![cut()]].concat())), "no mark");
        assert!(!plan_review_pending(&[]));
        let mut half = tail(&[]);
        half.push("{\"type\":\"assistant\",\"message\":{\"con".to_string());
        assert!(plan_review_pending(&half), "a half-written last line is skipped");
    }

    fn temp_log(name: &str, body: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("puppeteer-prm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        (dir, path)
    }

    #[test]
    fn the_log_file_is_read_from_its_end() {
        let (dir, path) = temp_log("r.log", &(tail(&[cut()]).join("\n") + "\n"));
        assert!(pending_in_file(&path));
        // Unterminated, as an append cut by the exit leaves it.
        std::fs::write(&path, tail(&[]).join("\n") + "\n{\"type\":\"_pupp").unwrap();
        assert!(pending_in_file(&path));
        // A mark older than the window a resume reads: the safe message.
        let mut old = tail(&[]);
        old.extend((0..200).map(|i| json!({ "type": "_puppeteer_context_usage", "used": i }).to_string()));
        std::fs::write(&path, old.join("\n") + "\n").unwrap();
        assert!(!pending_in_file(&path));
        assert!(!pending_in_file(&dir.join("missing.log")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_marker_adds_nothing_to_an_exported_transcript() {
        let header = crate::runs::transcript::Header {
            title: "Plan",
            project: "web",
            engine: "codex",
            run_id: "r-1",
            exported_at: "2026-12-29T00:00:00+00:00",
        };
        let without = lines(&turn()).join("\n") + "\n";
        let with = tail(&[]).join("\n") + "\n";
        let md = |log: &str| crate::runs::transcript::to_markdown(log.as_bytes(), &header).unwrap();
        assert!(md(&without).contains("Here is the plan."));
        assert_eq!(md(&with), md(&without));
    }
}
