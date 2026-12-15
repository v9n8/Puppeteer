//! QO-08 cost: what a Claude sub-agent row cost, read from the sub-agent's own
//! transcript (`<session>/subagents/agent-<id>.jsonl`) once the row closes.
//! The stream only gives a token total; the transcript has the usage of every
//! API call with its model, so each call is priced at list rate
//! (`runs::pricing`). No transcript, or no usage in it, leaves the row with
//! only its token count (`cost_source = 'tokens'`), outside the cost coverage.
//!
//! The closing line names the agent (`tool_use_result.agentId` of a completed
//! foreground call, `task_id` of a `task_notification`), so the recorder keeps
//! no state for this. Reading and pricing run on a spawned task, off the
//! drain's path.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

use crate::db::Db;
use crate::runs::pricing::{estimate_cost, CacheWrites};

/// The list-price cost of a sub-agent transcript's API calls; `None` when no
/// assistant line carries a usage. The CLI writes one line per content block,
/// each with the call's whole usage, so a `message.id` counts once.
pub fn price_lines<I: Iterator<Item = String>>(lines: I) -> Option<f64> {
    let mut seen = HashSet::new();
    let mut total = None;
    for line in lines {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(message) = v.get("message") else { continue };
        let Some(usage) = message.get("usage").filter(|u| u.is_object()) else { continue };
        if let Some(id) = message.get("id").and_then(Value::as_str) {
            if !seen.insert(id.to_string()) {
                continue;
            }
        }
        let tokens = |key: &str| usage.get(key).and_then(Value::as_i64).unwrap_or(0);
        let model = message.get("model").and_then(Value::as_str).unwrap_or_default();
        *total.get_or_insert(0.0) += estimate_cost(
            model,
            tokens("input_tokens"),
            tokens("output_tokens"),
            CacheWrites::from_usage(Some(usage)),
            tokens("cache_read_input_tokens"),
        );
    }
    total
}

fn price_file(path: &Path) -> Option<f64> {
    let file = std::fs::File::open(path).ok()?;
    price_lines(BufReader::new(file).lines().map_while(Result::ok))
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// `(tool_use_id, agent id)` of a sub-agent that a main-thread line says has
/// ended: a completed foreground result, or a notification (any status: a
/// failed or stopped agent still spent its tokens).
fn ended(v: &Value) -> Option<(&str, &str)> {
    if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
        return None;
    }
    match v.get("type").and_then(Value::as_str)? {
        "user" => {
            let result = v.get("tool_use_result")?;
            if text(result, "status")? != "completed" {
                return None;
            }
            let agent = text(result, "agentId")?;
            let tool_use_id = v
                .pointer("/message/content")?
                .as_array()?
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                .find_map(|b| b.get("tool_use_id").and_then(Value::as_str))?;
            Some((tool_use_id, agent))
        }
        "system" if text(v, "subtype") == Some("task_notification") => {
            text(v, "status")?;
            Some((text(v, "tool_use_id")?, text(v, "task_id")?))
        }
        _ => None,
    }
}

/// Price the row of a sub-agent this line says has ended. `rows`: the
/// drain's tool_use_id → row id. The handle is for tests; the drain drops it.
pub fn on_line(
    db: &Db,
    run_id: &str,
    v: &Value,
    rows: &HashMap<String, String>,
) -> Option<tokio::task::JoinHandle<()>> {
    let (tool_use_id, agent_id) = ended(v)?;
    let row_id = rows.get(tool_use_id)?.clone();
    let (db, run_id, agent_id) = (db.clone(), run_id.to_string(), agent_id.to_string());
    Some(tokio::spawn(async move { price_row(&db, &run_id, &row_id, &agent_id).await }))
}

/// A foreground call ends with both a result and a notification: the first
/// write wins, the row is not written again.
async fn price_row(db: &Db, run_id: &str, row_id: &str, agent_id: &str) {
    let cost = match crate::commands::runs::subagents::run_subagent_transcript(db, run_id, agent_id).await {
        Ok(path) => tokio::task::spawn_blocking(move || price_file(&path)).await.ok().flatten(),
        Err(_) => None,
    };
    let source = if cost.is_some() { "transcript" } else { "tokens" };
    let written = sqlx::query(
        "UPDATE routing_decisions SET cost_usd = ?, cost_source = ?, \
         account_id = (SELECT claude_account_id FROM runs WHERE id = ?) WHERE id = ? AND cost_source IS NULL",
    )
    .bind(cost)
    .bind(source)
    .bind(run_id)
    .bind(row_id)
    .execute(db)
    .await;
    if let Err(e) = written {
        tracing::warn!(event = "routing_record_failed", run_id = %run_id, error = %e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRANSCRIPT: &str = include_str!("fixtures/subagent-cost.jsonl");
    const RUN4: &str = include_str!("fixtures/run4.jsonl");
    /// Spike A (foreground) and Spike B (background) of `run4.jsonl`.
    const FOREGROUND: (&str, &str) = ("toolu_01VPj3Tya1RgnaNuMjMzYZmT", "ac5a28988fc0e3f42");
    const BACKGROUND: &str = "toolu_01U3P14Zo9QjZd3M3C54pvm6";

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    fn lines(text: &str) -> impl Iterator<Item = String> + '_ {
        text.lines().map(str::to_string)
    }

    /// Sonnet 5.5 at $2 / $10 / $0.20 per M, cache writes $2.50 (5 min) and
    /// $4 (1 h, also a write without a lifetime). Call A:
    /// 10×2 + 1000×10 + 2000×4 + 50000×0.2 = 28,020 µ$; call B:
    /// 5×2 + 500×10 + 1000×2.5 + 60000×0.2 = 19,510 µ$.
    const PRICE: f64 = 0.028_02 + 0.019_51;

    /// QO-AC91: three lines of one call and one other line are two calls.
    #[test]
    fn a_repeated_message_id_is_priced_once() {
        close(price_lines(lines(TRANSCRIPT)).unwrap(), PRICE);
    }

    /// QO-AC92: no usage line is no cost, not a zero one.
    #[test]
    fn a_transcript_without_usage_has_no_cost() {
        assert_eq!(price_lines(std::iter::empty()), None);
        assert_eq!(price_lines(lines(TRANSCRIPT).filter(|l| !l.contains("\"assistant\""))), None);
        assert_eq!(price_lines(lines("not json\n{\"type\":\"assistant\",\"message\":{\"id\":\"m\"}}")), None);
    }

    #[test]
    fn only_a_main_thread_line_that_ends_an_agent_names_it() {
        let ended: Vec<_> = RUN4.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect();
        let ended: Vec<_> = ended.iter().filter_map(ended_pair).collect();
        assert_eq!(
            ended,
            vec![
                (FOREGROUND.0.to_string(), FOREGROUND.1.to_string()),
                (FOREGROUND.0.to_string(), FOREGROUND.1.to_string()),
                (BACKGROUND.to_string(), "a310a9d349087ca1c".to_string()),
            ],
            "notification and result of A, notification of B; not B's async_launched"
        );
        let nested = serde_json::json!({
            "type": "user", "parent_tool_use_id": "toolu_parent",
            "message": {"content": [{"type": "tool_result", "tool_use_id": "t"}]},
            "tool_use_result": {"status": "completed", "agentId": "a1"}
        });
        assert_eq!(ended_pair(&nested), None);
    }

    fn ended_pair(v: &Value) -> Option<(String, String)> {
        ended(v).map(|(t, a)| (t.to_string(), a.to_string()))
    }

    #[derive(Debug, sqlx::FromRow)]
    struct Cost {
        cost_usd: Option<f64>,
        cost_source: Option<String>,
        account_id: Option<String>,
    }

    async fn cost(db: &Db, id: &str) -> Cost {
        sqlx::query_as("SELECT cost_usd, cost_source, account_id FROM routing_decisions WHERE id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn feed(db: &Db, rows: &HashMap<String, String>, text: &str) -> usize {
        let handles: Vec<_> = text
            .lines()
            .filter_map(|l| on_line(db, "r1", &serde_json::from_str(l).unwrap(), rows))
            .collect();
        let n = handles.len();
        for handle in handles {
            handle.await.unwrap();
        }
        n
    }

    /// QO-AC91 / QO-AC92 on run 4: A's transcript is on disk and both its
    /// closing lines reach the row once; B has none.
    #[tokio::test]
    async fn a_closed_row_takes_its_transcript_cost_once_and_the_runs_account() {
        let dir = std::env::temp_dir().join(format!("puppeteer-subagent-cost-{}", uuid::Uuid::new_v4()));
        let agents = dir.join("s1").join("subagents");
        std::fs::create_dir_all(&agents).unwrap();
        let session = dir.join("s1.jsonl");
        std::fs::write(&session, "").unwrap();
        let transcript = agents.join(format!("agent-{}.jsonl", FOREGROUND.1));
        std::fs::write(&transcript, TRANSCRIPT).unwrap();

        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('a1', 'a', '/a', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, engine, created_at, session_id, transcript_path, claude_account_id) \
             VALUES ('r1', 'p1', 'session', 'claude', 'c', 's1', ?, 'a1')",
        )
        .bind(session.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO routing_decisions (id, run_id, created_at, kind, decided_by, tool_use_id) \
             VALUES ('ra', 'r1', 'c', 'subagent', 'agent', ?), ('rb', 'r1', 'c', 'subagent', 'agent', ?)",
        )
        .bind(FOREGROUND.0)
        .bind(BACKGROUND)
        .execute(&db)
        .await
        .unwrap();
        let rows = HashMap::from([(FOREGROUND.0.to_string(), "ra".to_string()), (BACKGROUND.to_string(), "rb".to_string())]);

        assert_eq!(feed(&db, &rows, RUN4).await, 3);
        let a = cost(&db, "ra").await;
        close(a.cost_usd.unwrap(), PRICE);
        assert_eq!((a.cost_source.as_deref(), a.account_id.as_deref()), (Some("transcript"), Some("a1")));
        let b = cost(&db, "rb").await;
        assert_eq!((b.cost_usd, b.cost_source.as_deref()), (None, Some("tokens")), "no transcript for B");

        // A later closing line for a costed row writes nothing.
        std::fs::write(&transcript, TRANSCRIPT.lines().take(2).collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(feed(&db, &rows, RUN4).await, 3);
        close(cost(&db, "ra").await.cost_usd.unwrap(), PRICE);

        // A line for a call this drain did not record names no row.
        assert_eq!(feed(&db, &HashMap::new(), RUN4).await, 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
