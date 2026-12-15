//! Codex sub-agents (QO-AC82). The Codex sidecar sends every collab call of
//! the main agent as a Claude-shaped `Task` whose `subagent_type` is the
//! collab tool (`sidecar-codex/collab-input.mjs`). Only `spawnAgent` starts a
//! piece of work; `wait`, `sendInput`… talk to an agent already running and
//! are not recorded. A spawn's input names the model / effort the agent asked
//! for; its result (`tool_use_result`) the ones the new agent runs on.
//!
//! A Codex `result` carries the last reply of the session's own thread
//! (`sidecar-codex/turn-reply.mjs`), so a Codex worker's `Verification:` is
//! read at `TurnEnded` as Claude's (QO-AC103). A spawn's `completed` is Codex
//! accepting the new thread, not the end of its work, so its result has no
//! `Verdict:` to read; a check's verdict comes with the v1 `wait` that brings
//! its final message back ([`threads::Threads::verdicts`], QO-AC104; v2 has
//! no such result). A `[kind] rework:` description sends earlier work back as
//! for Claude ([`super::judge`] via `spawned`).
//!
//! The description is the sidecar's own `[kind] spawnAgent · <model>`, the
//! same for two different tasks of one kind and model, so the escalation
//! pairing (the same work asked again one tier up) would join them. A spawn's
//! description gets a short hash of its prompt ([`prompt_key`]): different
//! work never pairs, the same prompt one tier up still does, and no prompt
//! text is stored.
//!
//! A multi-agent v2 spawn (`subAgentActivity`, QO-AC101) comes as the same
//! `spawnAgent` with its task name (`agent_path`) instead of a prompt and
//! nothing asked for: its kind comes from the task name
//! ([`threads::task_name_marker`]), and the task name in the description
//! keeps different tasks apart.
//!
//! A spawn made by a sub-agent's own thread (QO-AC106) is not the main
//! agent's: the sidecar marks its input `nested` and it is not recorded, so
//! its result finds no row either.
//!
//! A `_puppeteer_agent_usage` line prices the row of the sub-agent thread it
//! names (QO-AC100, [`threads::Threads::price_usage`]).

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{blocks, parse as parse_claude, text, Event, Recorder};

pub(super) mod threads;

/// The collab tool that starts a sub-agent.
const SPAWN: &str = "spawnAgent";

/// Read one Codex stream message: the main agent's spawns and their results.
pub(super) fn parse(v: &Value) -> Vec<Event> {
    parse_claude(v)
        .into_iter()
        .filter_map(|event| match event {
            Event::Spawn(mut spawn) if spawn.agent_type == SPAWN => {
                let input = call_input(v, &spawn.tool_use_id);
                if input.and_then(|input| input.get("nested")).and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                if let Some(key) = prompt_key(v, &spawn.tool_use_id) {
                    spawn.description = format!("{} · #{key}", spawn.description);
                }
                let task_name = input.and_then(|input| text(input, "agent_path"));
                if let Some(marker) = task_name.as_deref().and_then(threads::task_name_marker) {
                    spawn.description = format!("{marker}{}", spawn.description);
                }
                Some(Event::Spawn(spawn))
            }
            Event::Result { tool_use_id, status, resolved_model, total_tokens, duration_ms, .. } => {
                Some(Event::Result { tool_use_id, status, resolved_model, total_tokens, duration_ms, verdict: None })
            }
            Event::Failed { tool_use_id } => Some(Event::Failed { tool_use_id }),
            Event::TurnEnded { text } => Some(Event::TurnEnded { text }),
            _ => None,
        })
        .collect()
}

/// The input of the call `tool_use_id` in this message.
fn call_input<'a>(v: &'a Value, tool_use_id: &str) -> Option<&'a Value> {
    blocks(v, "tool_use").find(|b| text(b, "id").as_deref() == Some(tool_use_id))?.get("input")
}

/// The first 8 hex digits of the SHA-256 of a call's prompt, when it has one.
fn prompt_key(v: &Value, tool_use_id: &str) -> Option<String> {
    let prompt = text(call_input(v, tool_use_id)?, "prompt")?;
    Some(hex::encode(&Sha256::digest(prompt.as_bytes())[..4]))
}

impl Recorder {
    /// [`parse`], after noting a recorded spawn's thread, giving a spawn
    /// that named no effort the one its agent runs on (the tier a row is
    /// counted at needs one) and storing the verdicts a `wait` brings. A
    /// sub-agent's usage line only prices its row.
    pub(super) async fn codex_events(&mut self, v: &Value) -> Vec<Event> {
        if text(v, "type").as_deref() == Some(threads::AGENT_USAGE) {
            if let Err(e) = self.codex.price_usage(&self.db, &self.run_id, v).await {
                tracing::warn!(event = "routing_record_failed", run_id = %self.run_id, error = %e);
            }
            return Vec::new();
        }
        let result = v.get("tool_use_result").filter(|result| result.is_object());
        let tool_use_id = result.and_then(|_| blocks(v, "tool_result").find_map(|block| text(block, "tool_use_id")));
        if let Some(id) = tool_use_id.and_then(|tool_use_id| self.rows.get(&tool_use_id)) {
            self.codex.note_spawn(v, id);
            if let Some(effort) = result.and_then(|result| text(result, "effort")) {
                let _ = sqlx::query("UPDATE routing_decisions SET requested_effort = ? WHERE id = ? AND requested_effort IS NULL")
                    .bind(effort)
                    .bind(id)
                    .execute(&self.db)
                    .await
                    .map_err(|e| tracing::warn!(event = "routing_record_failed", run_id = %self.run_id, error = %e));
            }
        }
        for (row, verdict) in self.codex.verdicts(v) {
            let _ = crate::runs::routing::judge::record_verdict(&self.db, &self.run_id, &row, verdict)
                .await
                .map_err(|e| tracing::warn!(event = "routing_record_failed", run_id = %self.run_id, error = %e));
        }
        parse(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
    struct Row {
        kind: String,
        decided_by: String,
        agent_type: Option<String>,
        task_kind: String,
        requested_model: Option<String>,
        resolved_model: Option<String>,
        requested_effort: Option<String>,
        effort_source: String,
        description: Option<String>,
        status: Option<String>,
    }

    async fn codex_db() -> Db {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'codex', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn rows(db: &Db) -> Vec<Row> {
        sqlx::query_as(
            "SELECT kind, decided_by, agent_type, task_kind, requested_model, resolved_model, requested_effort, \
             effort_source, description, status FROM routing_decisions ORDER BY created_at, rowid",
        )
        .fetch_all(db)
        .await
        .unwrap()
    }

    /// The sidecar's `Task` for a collab item (`emitToolUse`).
    fn collab(id: &str, input: Value) -> Value {
        serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "Task", "input": input}]}})
    }

    /// The sidecar's `tool_result` for a finished collab item (`emitToolResult`).
    fn done(id: &str, result: Option<Value>) -> Value {
        let mut v = serde_json::json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "t2: pendingInit", "is_error": false}]}});
        if let Some(result) = result {
            v["tool_use_result"] = result;
        }
        v
    }

    fn key(prompt: &str) -> String {
        hex::encode(&Sha256::digest(prompt.as_bytes())[..4])
    }

    async fn feed(recorder: &mut Recorder, lines: &[Value]) {
        for line in lines {
            recorder.observe(Some(line)).await;
        }
    }

    /// QO-AC82: a spawn of the main Codex agent and its result make one
    /// sub-agent row with the item's model and effort.
    #[tokio::test]
    async fn a_codex_spawn_is_recorded_with_its_model_and_effort() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        feed(&mut recorder, &[
            collab("k1", serde_json::json!({"subagent_type": "spawnAgent", "description": "[review] spawnAgent · gpt-5", "prompt": "[review] check", "model": "gpt-5", "effort": "high"})),
            done("k1", Some(serde_json::json!({"status": "completed", "resolvedModel": "gpt-5", "effort": "high"}))),
        ])
        .await;
        assert_eq!(rows(&db).await, vec![Row {
            kind: "subagent".into(),
            decided_by: "agent".into(),
            agent_type: Some("spawnAgent".into()),
            task_kind: "review".into(),
            requested_model: Some("gpt-5".into()),
            resolved_model: Some("gpt-5".into()),
            requested_effort: Some("high".into()),
            effort_source: "param".into(),
            description: Some(format!("[review] spawnAgent · gpt-5 · #{}", key("[review] check"))),
            status: Some("completed".into()),
        }]);
    }

    /// A spawn that named nothing runs on the parent's model and effort: the
    /// result fills them in, the decision stays the default. Settings ›
    /// Sub-agent effort only reaches Claude, so it is not the source here.
    #[tokio::test]
    async fn a_spawn_naming_nothing_gets_what_its_agent_runs_on() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        feed(&mut recorder, &[
            collab("k1", serde_json::json!({"subagent_type": "spawnAgent", "description": "spawnAgent"})),
            done("k1", Some(serde_json::json!({"status": "completed", "resolvedModel": "gpt-5-codex", "effort": "medium"}))),
        ])
        .await;
        let row = &rows(&db).await[0];
        assert_eq!((row.decided_by.as_str(), row.effort_source.as_str()), ("default", "unknown"));
        assert_eq!(row.requested_model, None);
        assert_eq!(row.resolved_model.as_deref(), Some("gpt-5-codex"));
        assert_eq!(row.requested_effort.as_deref(), Some("medium"));
        assert_eq!(row.status.as_deref(), Some("completed"));
    }

    /// `wait` / `sendInput` / `closeAgent` only talk to a running agent; a
    /// result for a call that was never recorded changes nothing.
    #[tokio::test]
    async fn other_collab_calls_are_not_recorded() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        for (id, tool) in [("k2", "wait"), ("k3", "sendInput"), ("k4", "closeAgent")] {
            feed(&mut recorder, &[
                collab(id, serde_json::json!({"subagent_type": tool, "description": format!("{tool} · t2"), "prompt": "[review] again"})),
                done(id, Some(serde_json::json!({"status": "completed", "effort": "high"}))),
            ])
            .await;
        }
        // A Codex stream never has Claude's `Agent` call; a non-collab tool
        // named `Task` with another type is not a spawn either.
        feed(&mut recorder, &[collab("k5", serde_json::json!({"subagent_type": "Explore", "description": "[plan] x"}))]).await;
        assert!(rows(&db).await.is_empty());
    }

    /// A spawn Codex refused fails its row; one interrupted or never answered
    /// is stopped when the drain ends.
    #[tokio::test]
    async fn a_failed_or_unfinished_spawn_is_closed() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let spawn = |id: &str| collab(id, serde_json::json!({"subagent_type": "spawnAgent", "description": format!("[plan] {id}")}));
        let mut failed = done("a", Some(serde_json::json!({"status": "failed"})));
        failed["message"]["content"][0]["is_error"] = Value::Bool(true);
        feed(&mut recorder, &[spawn("a"), failed, spawn("b"), done("b", Some(serde_json::json!({"status": "interrupted"}))), spawn("c")]).await;
        recorder.close().await;
        let statuses: Vec<_> = rows(&db).await.into_iter().map(|r| r.status).collect();
        assert_eq!(statuses, ["failed", "stopped", "stopped"].map(|s| Some(s.to_string())));
    }

    /// The rework marker the sidecar copied into the description is read the
    /// same way as Claude's (the kind here).
    #[tokio::test]
    async fn the_copied_marker_names_the_kind() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        feed(&mut recorder, &[collab("k1", serde_json::json!({"subagent_type": "spawnAgent", "description": "[implement] rework: spawnAgent · gpt-5", "model": "gpt-5"}))]).await;
        assert_eq!(rows(&db).await[0].task_kind, "implement");
    }

    /// The sidecar's `Task` + result for a v2 `subAgentActivity` (kind
    /// `started`): the task name, what the agent runs on, its thread.
    fn v2_spawn(id: &str, task_name: &str, thread: &str) -> [Value; 2] {
        [
            collab(id, serde_json::json!({"subagent_type": "spawnAgent", "description": format!("spawnAgent · gpt-6 · {task_name}"), "agent_path": task_name, "runtime": "v2"})),
            done(id, Some(serde_json::json!({"status": "completed", "resolvedModel": "gpt-6", "effort": "high", "thread": thread}))),
        ]
    }

    /// QO-AC101: a v2 spawn makes one sub-agent row with the model / effort
    /// it runs on, decided by the default (nothing was asked for), its kind
    /// from the task name; its thread belongs to that row.
    #[tokio::test]
    async fn a_codex_v2_spawn_is_recorded_with_what_it_runs_on() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        feed(&mut recorder, &v2_spawn("call_1", "review_auth", "t9")).await;
        assert_eq!(rows(&db).await, vec![Row {
            kind: "subagent".into(),
            decided_by: "default".into(),
            agent_type: Some("spawnAgent".into()),
            task_kind: "review".into(),
            requested_model: None,
            resolved_model: Some("gpt-6".into()),
            requested_effort: Some("high".into()),
            effort_source: "unknown".into(),
            description: Some("[review] spawnAgent · gpt-6 · review_auth".into()),
            status: Some("completed".into()),
        }]);
        let id: String = sqlx::query_scalar("SELECT id FROM routing_decisions").fetch_one(&db).await.unwrap();
        assert_eq!(recorder.codex.row("t9"), Some(id.as_str()));
        // A task name with no known kind: `other`, no marker.
        feed(&mut recorder, &v2_spawn("call_2", "look_around", "t10")).await;
        assert_eq!(rows(&db).await[1].task_kind, "other");
        assert_eq!(rows(&db).await[1].description.as_deref(), Some("spawnAgent · gpt-6 · look_around"));
    }

    /// A v1 spawn's result names its thread too.
    #[tokio::test]
    async fn a_codex_v1_spawn_result_names_its_thread() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        feed(&mut recorder, &[
            collab("k1", serde_json::json!({"subagent_type": "spawnAgent", "description": "[plan] spawnAgent"})),
            done("k1", Some(serde_json::json!({"status": "completed", "thread": "t2"}))),
            // A result for a call never recorded notes nothing.
            done("k9", Some(serde_json::json!({"status": "completed", "thread": "t3"}))),
        ])
        .await;
        let id: String = sqlx::query_scalar("SELECT id FROM routing_decisions").fetch_one(&db).await.unwrap();
        assert_eq!(recorder.codex.row("t2"), Some(id.as_str()));
        assert_eq!(recorder.codex.row("t3"), None);
    }

    /// QO-AC101: a `<kind>_rework_` task name sends back the nearest earlier
    /// row of the same kind, as a `[kind] rework:` description does.
    #[tokio::test]
    async fn a_v2_rework_task_name_sends_back_the_earlier_same_kind_spawn() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let lines: Vec<Value> = [
            v2_spawn("a", "implement_login", "t1"),
            v2_spawn("b", "review_login", "t2"),
            v2_spawn("c", "implement_rework_login", "t3"),
        ]
        .into_iter()
        .flatten()
        .collect();
        feed(&mut recorder, &lines).await;
        let reworked: Vec<(String, String, i64)> = sqlx::query_as("SELECT tool_use_id, task_kind, reworked FROM routing_decisions ORDER BY rowid")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(reworked, [("a", "implement", 1), ("b", "review", 0), ("c", "implement", 0)].map(|(id, k, r)| (id.to_string(), k.to_string(), r)));
    }

    /// QO-AC78 for Codex: a `[kind] rework:` spawn sends back the nearest
    /// earlier spawn of the same kind, not one of another kind.
    #[tokio::test]
    async fn a_codex_rework_spawn_sends_back_the_earlier_same_kind_spawn() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let spawn = |id: &str, description: &str| collab(id, serde_json::json!({"subagent_type": "spawnAgent", "description": description}));
        feed(&mut recorder, &[
            spawn("a", "[implement] spawnAgent · gpt-5"),
            spawn("b", "[review] spawnAgent · gpt-5"),
            spawn("c", "[implement] rework: spawnAgent · gpt-5"),
        ])
        .await;
        let reworked: Vec<(String, i64)> =
            sqlx::query_as("SELECT tool_use_id, reworked FROM routing_decisions ORDER BY rowid").fetch_all(&db).await.unwrap();
        assert_eq!(reworked, [("a", 1), ("b", 0), ("c", 0)].map(|(id, r)| (id.to_string(), r)));
    }

    /// QO-AC82 + QO-AC83: the rows read back as the report and the update do
    /// (`ROW_COLUMNS`) are on engine `codex` and counted on the Codex tier the
    /// spawn ran on; a rework sends the earlier one back as a failure there.
    #[tokio::test]
    async fn codex_spawn_rows_count_on_the_codex_ladder() {
        use crate::runs::routing::report::{self, TierKey, ROW_COLUMNS};
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        feed(&mut recorder, &[
            collab("a", serde_json::json!({"subagent_type": "spawnAgent", "description": "[implement] spawnAgent"})),
            done("a", Some(serde_json::json!({"status": "completed", "resolvedModel": "gpt-5-codex", "effort": "medium"}))),
            collab("b", serde_json::json!({"subagent_type": "spawnAgent", "description": "[implement] rework: spawnAgent · gpt-5-codex", "model": "gpt-5-codex", "effort": "high"})),
        ])
        .await;
        let rows: Vec<report::DecisionRow> =
            sqlx::query_as(&format!("SELECT {ROW_COLUMNS} FROM routing_decisions ORDER BY rowid")).fetch_all(&db).await.unwrap();
        assert!(rows.iter().all(|r| r.engine == "codex"), "{rows:?}");
        let codex = |effort: &str| ("implement".to_string(), TierKey::Codex { model: "gpt-5-codex".into(), effort: effort.into() });
        let stats = crate::runs::routing::update::stats(&rows);
        assert_eq!((stats[&codex("medium")].samples, stats[&codex("medium")].failures), (1, 1));
        assert!(!stats.contains_key(&codex("high")), "the rework call has no signal yet");

        let groups = report::load(&db, 7).await.unwrap().groups;
        let keys: Vec<_> = groups.iter().map(|g| (g.engine.as_str(), g.model.as_str(), g.effort.as_str(), g.runs, g.counted)).collect();
        assert_eq!(keys, [("codex", "gpt-5-codex", "medium", 1, 1), ("codex", "gpt-5-codex", "high", 1, 0)]);
    }

    /// (escalated, decided_by) of each row, in order.
    async fn escalations(db: &Db) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT escalated, decided_by FROM routing_decisions ORDER BY rowid").fetch_all(db).await.unwrap()
    }

    /// Two different tasks of one kind on one model, medium then high, have
    /// the same sidecar description: their prompts keep them apart, so the
    /// first is not counted as a failed try of the second.
    #[tokio::test]
    async fn different_codex_tasks_one_tier_apart_are_no_escalation() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let spawn = |id: &str, prompt: &str, effort: &str| {
            collab(id, serde_json::json!({"subagent_type": "spawnAgent", "description": "[implement] spawnAgent · gpt-x", "prompt": prompt, "model": "gpt-x", "effort": effort}))
        };
        feed(&mut recorder, &[spawn("a", "[implement] add the login form", "medium"), spawn("b", "[implement] migrate the billing table", "high")]).await;
        assert_eq!(escalations(&db).await, [(0, "agent"), (0, "agent")].map(|(e, d)| (e, d.to_string())));
        let stored: Vec<String> = sqlx::query_scalar("SELECT description FROM routing_decisions").fetch_all(&db).await.unwrap();
        assert!(stored.iter().all(|d| !d.contains("login") && !d.contains("billing")), "{stored:?}");
    }

    /// The same prompt asked again one tier up is still an escalation.
    #[tokio::test]
    async fn the_same_codex_task_one_tier_up_is_an_escalation() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let spawn = |id: &str, effort: &str| {
            collab(id, serde_json::json!({"subagent_type": "spawnAgent", "description": "[implement] spawnAgent · gpt-x", "prompt": "[implement] add the login form", "model": "gpt-x", "effort": effort}))
        };
        feed(&mut recorder, &[spawn("a", "medium"), spawn("b", "high")]).await;
        assert_eq!(escalations(&db).await, [(1, "agent"), (0, "escalation")].map(|(e, d)| (e, d.to_string())));
    }

    /// QO-AC106: spawns the sidecar marked `nested` (made by a sub-agent's
    /// thread, v1 or v2) make no row and their results change nothing; the
    /// main agent's spawn in the same drain still makes its row.
    #[tokio::test]
    async fn a_nested_codex_spawn_is_not_the_main_agents() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let mut nested_v2 = v2_spawn("n2", "review_inner", "t8");
        nested_v2[0]["message"]["content"][0]["input"]["nested"] = Value::Bool(true);
        let mut lines = vec![
            collab("n1", serde_json::json!({"subagent_type": "spawnAgent", "description": "[review] spawnAgent · gpt-5", "prompt": "[review] inner", "nested": true})),
            done("n1", Some(serde_json::json!({"status": "completed", "resolvedModel": "gpt-5", "effort": "high", "thread": "t7"}))),
            collab("k1", serde_json::json!({"subagent_type": "spawnAgent", "description": "[implement] spawnAgent · gpt-5", "prompt": "[implement] outer", "model": "gpt-5"})),
            done("k1", Some(serde_json::json!({"status": "completed", "resolvedModel": "gpt-5", "effort": "medium", "thread": "t2"}))),
        ];
        lines.extend(nested_v2);
        feed(&mut recorder, &lines).await;
        recorder.close().await;
        let rows: Vec<(String, String, Option<String>)> =
            sqlx::query_as("SELECT tool_use_id, task_kind, status FROM routing_decisions").fetch_all(&db).await.unwrap();
        assert_eq!(rows, [("k1".to_string(), "implement".to_string(), Some("completed".to_string()))]);
        assert!(recorder.codex.row("t2").is_some());
        assert_eq!((recorder.codex.row("t7"), recorder.codex.row("t8")), (None, None));
        // `nested: false` (or anything but `true`) is the main agent's.
        let own = collab("k2", serde_json::json!({"subagent_type": "spawnAgent", "description": "spawnAgent", "nested": false}));
        assert_eq!(parse(&own).len(), 1);
    }

    /// A spawn's result is Codex accepting the thread: a `Verdict:` in it is
    /// not the sub-agent's and is not read.
    #[tokio::test]
    async fn a_codex_spawn_result_gives_no_verdict() {
        let mut result = done("k1", Some(serde_json::json!({"status": "completed"})));
        result["message"]["content"][0]["content"] = Value::String("t2: completed — done\nVerdict: FAIL".into());
        assert!(matches!(parse_claude(&result)[..], [Event::Result { verdict: Some(_), .. }]), "Claude's reading would take it");
        assert!(matches!(parse(&result)[..], [Event::Result { verdict: None, .. }]));
    }

    /// QO-AC103: a Codex worker's `result` now carries its reply; a last
    /// `Verification: FAIL` is kept on its open worker row and holds the
    /// worker for the retry, as for Claude.
    #[tokio::test]
    async fn a_codex_workers_failed_verification_is_read() {
        let db = codex_db().await;
        sqlx::query("UPDATE runs SET role = 'worker' WHERE id = 'r1'").execute(&db).await.unwrap();
        let args = serde_json::json!({"task_kind": "implement"});
        crate::runs::routing::worker::spawned(&db, "c", "r1", &args, crate::conductor::defaults::EffortSource::Unknown).await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let result = |text: &str| serde_json::json!({"type": "result", "subtype": "success", "num_turns": 1, "result": text});
        recorder.observe(Some(&result("Changed a.ts.\nVerification: FAIL — 2 tests red"))).await;
        let verification: Option<String> =
            sqlx::query_scalar("SELECT verification FROM routing_decisions WHERE kind = 'worker'").fetch_one(&db).await.unwrap();
        assert_eq!(verification.as_deref(), Some("fail"));
        assert!(recorder.failed);
        // A result with no reply (none kept by the sidecar): missing, no hold.
        recorder.observe(Some(&serde_json::json!({"type": "result", "subtype": "success"}))).await;
        assert!(!recorder.failed);
    }

    /// QO-AC104: a v1 `wait` that brings a `[review]` sub-agent's final
    /// message back with `Verdict: FAIL` stores that verdict on its row and
    /// judges the earlier `[implement]` row failed.
    #[tokio::test]
    async fn a_wait_verdict_judges_the_checked_work() {
        let db = codex_db().await;
        let mut recorder = Recorder::new(&db, "r1", "codex");
        let spawn = |id: &str, kind: &str| collab(id, serde_json::json!({"subagent_type": "spawnAgent", "description": format!("[{kind}] spawnAgent · gpt-5"), "prompt": format!("[{kind}] {id}")}));
        feed(&mut recorder, &[
            spawn("a", "implement"),
            done("a", Some(serde_json::json!({"status": "completed", "thread": "t1"}))),
            spawn("b", "review"),
            done("b", Some(serde_json::json!({"status": "completed", "thread": "t2"}))),
            collab("w", serde_json::json!({"subagent_type": "wait", "description": "wait · t2"})),
            done("w", Some(serde_json::json!({"agents": {"t2": {"status": "completed", "verdict_line": "Verdict: FAIL — auth test red"}}}))),
        ])
        .await;
        let rows: Vec<(String, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT task_kind, verdict, judged FROM routing_decisions ORDER BY rowid").fetch_all(&db).await.unwrap();
        assert_eq!(rows, [("implement", None, Some("fail")), ("review", Some("fail"), None)]
            .map(|(k, v, j)| (k.to_string(), v.map(str::to_string), j.map(str::to_string))));
    }
}
