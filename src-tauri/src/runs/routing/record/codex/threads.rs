//! Codex sub-agent threads (QO-AC101). A spawn's result names the thread the
//! new agent runs in (`tool_use_result.thread`, `sidecar-codex/collab-input.mjs`);
//! later lines about that agent name only its thread, so a drain keeps which
//! row each thread belongs to.
//!
//! A multi-agent v2 spawn carries no prompt (v2 encrypts it), so no `[kind]`
//! marker; its required, plain task name is where the policy asks the agent
//! to put the kind ([`task_name_marker`]).
//!
//! A v1 `wait` brings a finished agent's final message back; the sidecar
//! passes only its last `Verdict:` line, per thread (`tool_use_result.agents`),
//! read here as a check's reply is for Claude ([`Threads::verdicts`]).
//!
//! A sub-agent's cost (QO-AC100) comes from its thread's token usage: the
//! sidecar sends the thread's cumulative usage when one of its turns
//! completes ([`AGENT_USAGE`], `sidecar-codex/agent-usage.mjs`), priced here
//! at the model the row runs on. Cumulative, so each line overwrites the last.

use std::collections::HashMap;

use serde_json::Value;

use super::super::text;
use crate::conductor::defaults::TASK_KINDS;
use crate::db::Db;
use crate::runs::pricing;
use crate::runs::routing::judge::{self, Verdict};

/// The sidecar's line with a sub-agent thread's usage.
pub(in crate::runs::routing::record) const AGENT_USAGE: &str = "_puppeteer_agent_usage";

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

    /// The verdicts a collab result brings: (row, verdict) of each agent that
    /// finished with a `Verdict:` line and runs the work of a row this drain
    /// recorded. An agent still running, or ended another way, said nothing
    /// final.
    pub(in crate::runs::routing::record) fn verdicts(&self, v: &Value) -> Vec<(String, Verdict)> {
        let Some(agents) = v.pointer("/tool_use_result/agents").and_then(Value::as_object) else { return Vec::new() };
        agents
            .iter()
            .filter(|(_, agent)| text(agent, "status").as_deref() == Some("completed"))
            .filter_map(|(thread, agent)| {
                let verdict = judge::parse_verdict(&text(agent, "verdict_line")?)?;
                Some((self.rows.get(thread)?.clone(), verdict))
            })
            .collect()
    }

    /// An [`AGENT_USAGE`] line: the cost of the row whose agent runs in its
    /// thread, at the row's resolved model. A row with no model keeps only
    /// the token count (`tokens`, not used by the cost rule). A thread this
    /// drain did not record changes nothing.
    pub(in crate::runs::routing::record) async fn price_usage(&self, db: &Db, run_id: &str, v: &Value) -> Result<(), sqlx::Error> {
        let Some(row) = text(v, "thread").and_then(|thread| self.rows.get(&thread)) else { return Ok(()) };
        let usage = v.get("usage");
        let tokens = |key: &str| usage.and_then(|u| u.get(key)).and_then(Value::as_i64).unwrap_or(0);
        let (input, output, cache_read) = (tokens("input_tokens"), tokens("output_tokens"), tokens("cache_read_input_tokens"));
        let writes = pricing::CacheWrites::from_usage(usage);
        let model: Option<String> = sqlx::query_scalar("SELECT resolved_model FROM routing_decisions WHERE id = ?")
            .bind(row)
            .fetch_optional(db)
            .await?
            .flatten();
        let cost = model.map(|model| pricing::estimate_cost(&model, input, output, writes, cache_read));
        sqlx::query(
            "UPDATE routing_decisions SET cost_usd = ?, cost_source = ?, total_tokens = ?, \
             account_id = (SELECT codex_account_id FROM runs WHERE id = ?) WHERE id = ?",
        )
        .bind(cost)
        .bind(if cost.is_some() { "thread_usage" } else { "tokens" })
        .bind(input + output + writes.total + cache_read)
        .bind(run_id)
        .bind(row)
        .execute(db)
        .await?;
        Ok(())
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

    /// QO-AC104: a finished agent's `Verdict:` line judges its row; one still
    /// running, with no line or a line with no verdict, or on a thread this
    /// drain did not record, gives none.
    #[test]
    fn a_wait_result_gives_the_verdicts_of_recorded_agents() {
        let mut threads = Threads::default();
        for (thread, row) in [("t1", "row-1"), ("t2", "row-2"), ("t3", "row-3"), ("t4", "row-4")] {
            threads.rows.insert(thread.into(), row.into());
        }
        let wait = serde_json::json!({"tool_use_result": {"agents": {
            "t1": {"status": "completed", "verdict_line": "**Verdict:** FAIL — auth test red"},
            "t2": {"status": "running", "verdict_line": "Verdict: PASS"},
            "t3": {"status": "completed", "verdict_line": "Verdict: NONE"},
            "t4": {"status": "completed"},
            "t9": {"status": "completed", "verdict_line": "Verdict: PASS"}
        }}});
        assert_eq!(threads.verdicts(&wait), vec![("row-1".to_string(), Verdict::Fail)]);
        assert!(threads.verdicts(&serde_json::json!({"tool_use_result": {"status": "completed"}})).is_empty());
        assert!(threads.verdicts(&serde_json::json!({"type": "user"})).is_empty());
    }

    /// The sidecar's `Task` + result for a spawn running in `thread` on `model`.
    fn spawn(id: &str, thread: &str, model: Option<&str>) -> [Value; 2] {
        [
            serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "Task",
                "input": {"subagent_type": "spawnAgent", "description": format!("[review] spawnAgent · {id}")}}]}}),
            serde_json::json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "", "is_error": false}]},
                "tool_use_result": {"status": "completed", "resolvedModel": model, "thread": thread}}),
        ]
    }

    /// QO-AC100: a usage line prices the row of its thread at the row's model
    /// and overwrites the earlier figure (the usage is cumulative); a row with
    /// no model keeps the tokens only; a thread no row owns changes nothing.
    #[tokio::test]
    async fn a_thread_usage_line_prices_its_row() {
        let db = crate::commands::response_styles::tests::test_db().await;
        for insert in [
            "INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('c1', 'c', '/c', 'c')",
            "INSERT INTO runs (id, project_id, type, engine, created_at, codex_account_id) VALUES ('r1', 'p1', 'session', 'codex', 'c', 'c1')",
        ] {
            sqlx::query(insert).execute(&db).await.unwrap();
        }
        let mut recorder = crate::runs::routing::record::Recorder::new(&db, "r1", "codex");
        let usage = |thread: &str, input: i64, read: i64, output: i64| {
            serde_json::json!({"type": AGENT_USAGE, "thread": thread, "usage": {"input_tokens": input, "output_tokens": output,
                "cache_creation_input_tokens": 0, "cache_read_input_tokens": read}})
        };
        let lines: Vec<Value> = [spawn("a", "t1", Some("gpt-5.5")), spawn("b", "t2", None)]
            .into_iter()
            .flatten()
            .chain([usage("t1", 1_000, 0, 10), usage("t1", 2_000_000, 1_000_000, 100_000), usage("t2", 300, 200, 50), usage("t9", 5, 5, 5)])
            .collect();
        for line in &lines {
            recorder.observe(Some(line)).await;
        }
        let rows: Vec<(String, Option<f64>, Option<String>, Option<i64>, Option<String>)> =
            sqlx::query_as("SELECT tool_use_id, cost_usd, cost_source, total_tokens, account_id FROM routing_decisions ORDER BY rowid")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        // gpt-5.5: 2M input at $5, 1M cached at $0.50, 100k output at $30.
        let (id, cost, source, tokens, account) = &rows[0];
        assert!((cost.unwrap() - 13.5).abs() < 1e-9, "{cost:?}");
        assert_eq!((id.as_str(), source.as_deref(), *tokens, account.as_deref()), ("a", Some("thread_usage"), Some(3_100_000), Some("c1")));
        assert_eq!(rows[1], ("b".into(), None, Some("tokens".into()), Some(550), Some("c1".into())));
    }
}
