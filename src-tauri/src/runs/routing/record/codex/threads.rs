//! Codex sub-agent threads (QO-AC101). A spawn's result names the thread the
//! new agent runs in (`tool_use_result.thread`, `sidecar-codex/collab-input.mjs`);
//! later lines about that agent name only its thread, so a drain keeps which
//! row each thread belongs to.
//!
//! A multi-agent v2 spawn carries no prompt (v2 encrypts it), so no `[kind]`
//! marker; its required, plain task name is where the policy asks the agent
//! to put the kind ([`task_name_marker`]).

use std::collections::HashMap;

use serde_json::Value;

use super::super::text;
use crate::conductor::defaults::TASK_KINDS;

/// thread id → row id, for every spawn this drain recorded.
#[derive(Debug, Default)]
pub(crate) struct Threads {
    rows: HashMap<String, String>,
}

impl Threads {
    /// A spawn's result: the thread it names runs the work of `row_id`.
    pub(in crate::runs::routing::record) fn note_spawn(&mut self, v: &Value, row_id: &str) {
        if let Some(thread) = v.get("tool_use_result").and_then(|result| text(result, "thread")) {
            self.rows.insert(thread, row_id.to_string());
        }
    }

    /// The row of the agent running in `thread`.
    #[cfg(test)]
    pub(crate) fn row(&self, thread: &str) -> Option<&str> {
        self.rows.get(thread).map(String::as_str)
    }
}

/// The description marker of a v2 task name `<kind>_…`: `review_auth` →
/// `[review] `, `implement_rework_login` → `[implement] rework: `. A name
/// with no known kind gives none (the row's kind is `other`). Only the last
/// part of a path-like name counts.
pub(super) fn task_name_marker(name: &str) -> Option<String> {
    let name = name.rsplit('/').next().unwrap_or(name).trim().to_ascii_lowercase();
    let (kind, rest) = name.split_once('_')?;
    let kind = TASK_KINDS.iter().find(|k| **k == kind)?;
    Some(if rest.starts_with("rework_") { format!("[{kind}] rework: ") } else { format!("[{kind}] ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_name_gives_its_kind_marker() {
        for (name, marker) in [
            ("review_auth", Some("[review] ")),
            ("implement_rework_login", Some("[implement] rework: ")),
            ("Test_API", Some("[test] ")),
            ("/root/docs_readme", Some("[docs] ")),
            ("other_misc", Some("[other] ")),
            // The rework part needs its own `_` after it.
            ("implement_rework", Some("[implement] ")),
            ("implement_reworked_x", Some("[implement] ")),
            ("review", None),
            ("deploy_app", None),
            ("reviewer_auth", None),
            ("", None),
        ] {
            assert_eq!(task_name_marker(name).as_deref(), marker, "{name}");
        }
    }

    #[test]
    fn a_spawn_result_names_its_thread() {
        let mut threads = Threads::default();
        threads.note_spawn(&serde_json::json!({"tool_use_result": {"status": "completed", "thread": "t9"}}), "row-1");
        threads.note_spawn(&serde_json::json!({"tool_use_result": {"status": "completed"}}), "row-2");
        threads.note_spawn(&serde_json::json!({"tool_use_result": {"thread": "  "}}), "row-3");
        assert_eq!(threads.row("t9"), Some("row-1"));
        assert_eq!(threads.rows.len(), 1);
    }
}
