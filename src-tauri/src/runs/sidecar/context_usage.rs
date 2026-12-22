//! Context measurements use the transcript route without becoming raw SDK events.
use super::*;
use crate::remote::{RemoteBus, RemoteRunEvent};
use serde_json::json;

pub(super) async fn account(
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    row: Option<&str>,
) -> Option<String> {
    let reg = registry.lock().await;
    if reg.generation_of(run_id).is_some_and(|g| g != generation) {
        return None;
    }
    reg.own(run_id, generation)
        .and_then(|h| h.codex_account_id.as_deref())
        .or(row)
        .map(str::to_owned)
}

fn positive(v: &Value) -> Option<u64> {
    v.as_u64()
        .filter(|n| (1..=9_007_199_254_740_991).contains(n))
}

fn id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}

pub(super) fn record(event: &Value, engine: &str, account: Option<&str>) -> Option<Value> {
    if engine != "codex" {
        let mut fields = event.as_object()?.clone();
        fields.insert("type".into(), "context_usage".into());
        fields.insert("engine".into(), engine.into());
        return Some(Value::Object(fields));
    }
    let phase = event["phase"].as_str()?;
    let (count, limit) = match phase {
        "scope" => (None, None),
        "sample" => {
            let count = positive(&event["totalTokens"]);
            let limit = positive(&event["maxTokens"]);
            if count.is_none() && limit.is_none() {
                return None;
            }
            (count, limit)
        }
        _ => return None,
    };
    for key in ["turnId", "model"] {
        if !event.get(key)?.is_null() && id(&event[key]).is_none() {
            return None;
        }
    }
    Some(json!({
        "type": "context_usage", "engine": engine, "accountId": account,
        "threadId": id(&event["threadId"])?, "model": event["model"],
        "streamId": id(&event["streamId"])?, "seq": positive(&event["seq"])?,
        "turnId": event["turnId"], "phase": phase, "totalTokens": count, "maxTokens": limit,
    }))
}

/// What desktop and Remote Control receive live. The log keeps the full record; a Claude
/// record is streamed only when it names its model and window, so MCP tool and memory
/// names stay in the log. Its total (null when unusable) gives the meter a fresh figure
/// after `/compact`, before the next reply.
fn live(record: &Value, engine: &str) -> Option<Value> {
    match engine {
        "codex" => Some(record.clone()),
        "claude" => Some(json!({
            "type": "context_usage", "engine": engine,
            "model": id(&record["model"])?, "maxTokens": positive(&record["maxTokens"])?,
            "totalTokens": positive(&record["totalTokens"]),
        })),
        _ => None,
    }
}

/// App-wide event that also carries a Claude record. A warm park ends the run (and drops the
/// desktop's per-run listeners) before Claude measures its window, so the per-run copy can
/// reach nobody. Tauri-only: Remote Control still gets the one `RemoteBus` publish.
pub(super) const APP_WIDE: &str = "run:context";

/// The `APP_WIDE` payload for a streamed record; Codex measures in-turn, so it gets none.
pub(super) fn app_wide(engine: &str, run_id: &str, live: &Value) -> Option<Value> {
    (engine == "claude").then(|| json!({ "run_id": run_id, "event": live }))
}

pub(super) async fn deliver(
    event: &Value,
    engine: &str,
    account: Option<&str>,
    run_id: &str,
    log: &Arc<TokioMutex<LogBuf>>,
    bus: Option<&RemoteBus>,
    desktop: impl FnOnce(&Value),
) {
    let Some(record) = record(event, engine, account) else {
        tracing::warn!(%run_id, "Ignored invalid context measurement");
        return;
    };
    tracing::info!(target: "puppeteer::context_usage", %run_id, usage = %record);
    append_log(log, &format!("{record}\n")).await;
    let Some(live) = live(&record, engine) else {
        return;
    };
    if let Some(bus) = bus {
        bus.publish_stream(|| RemoteRunEvent::Event {
            run_id: run_id.to_owned(),
            event: live.clone(),
        });
    }
    desktop(&live);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(count: u64) -> Value {
        json!({
            "type": "_puppeteer_context_usage", "engine": "other", "accountId": "other",
            "threadId": "th1", "model": "gpt-6.2-sol", "streamId": "s1", "seq": 2,
            "turnId": "t1", "phase": "sample", "totalTokens": count, "maxTokens": 475000,
            "unrelated": {"value": "discard"},
        })
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn account_is_snapshotted_for_the_owning_generation() {
        let registry = crate::runs::new_registry();
        let _out =
            crate::runs::bg_tasks::stop_tests::insert_live(&registry, "r", Default::default())
                .await;
        {
            let mut reg = registry.lock().await;
            let handle = reg.get_mut("r").unwrap();
            handle.generation = 8;
            handle.codex_account_id = Some("resolved".into());
        }
        let resolved = account(&registry, "r", 8, None).await;
        assert_eq!(account(&registry, "r", 8, Some("row")).await, resolved);
        assert_eq!(account(&registry, "r", 7, Some("new")).await, None);
        registry.lock().await.get_mut("r").unwrap().codex_account_id = None;
        assert_eq!(resolved.as_deref(), Some("resolved"));
        assert_eq!(
            account(&registry, "r", 8, Some("row")).await.as_deref(),
            Some("row")
        );
    }

    #[tokio::test]
    async fn log_desktop_and_bus_get_the_same_allowlisted_sample_once() {
        let bus = RemoteBus::new();
        let mut rx = bus.subscribe();
        let log = Arc::new(TokioMutex::new(LogBuf::new()));
        let mut desktop = Vec::new();
        deliver(
            &sample(112660),
            "codex",
            Some("a1"),
            "r",
            &log,
            Some(&bus),
            |v| desktop.push(v.clone()),
        )
        .await;
        let expected = json!({
            "type":"context_usage","engine":"codex","accountId":"a1","threadId":"th1",
            "model":"gpt-6.2-sol","streamId":"s1","seq":2,"turnId":"t1","phase":"sample",
            "totalTokens":112660,"maxTokens":475000
        });
        assert_eq!(log.lock().await.pending(), format!("{expected}\n"));
        assert_eq!(desktop, [expected.clone()]);
        let RemoteRunEvent::Event { run_id, event } = rx.try_recv().unwrap() else {
            panic!("expected transcript")
        };
        assert_eq!(run_id, "r");
        assert_eq!(event, expected);
        assert!(rx.is_empty());

        let claude = json!({"type":"_puppeteer_context_usage","categories":{"tools":7}});
        deliver(&claude, "claude", None, "r", &log, Some(&bus), |_| {
            panic!("log only")
        })
        .await;
        assert!(rx.is_empty());
        let tagged = json!({"type":"context_usage","engine":"claude","categories":{"tools":7}});
        assert_eq!(
            log.lock().await.pending(),
            format!("{expected}\n{tagged}\n")
        );
    }

    #[test]
    fn only_claude_records_go_app_wide() {
        let live = json!({"type":"context_usage","engine":"claude","model":"claude-opus-5-5",
            "maxTokens":400000,"totalTokens":142230});
        assert_eq!(
            app_wide("claude", "r", &live),
            Some(json!({"run_id": "r", "event": live}))
        );
        assert_eq!(app_wide("codex", "r", &live), None);
    }

    fn claude(model: Value, limit: Value) -> Value {
        json!({
            "type": "_puppeteer_context_usage", "model": model, "totalTokens": 142230,
            "maxTokens": limit, "categories": {"autocompact_buffer": 33000},
            "mcpToolCount": 1, "mcpTools": [{"name": "synthetic_tool"}],
            "memoryFiles": {"count": 0, "tokens": 0},
        })
    }

    #[tokio::test]
    async fn claude_window_reaches_log_desktop_and_bus_once() {
        let bus = RemoteBus::new();
        let mut rx = bus.subscribe();
        let log = Arc::new(TokioMutex::new(LogBuf::new()));
        let mut desktop = Vec::new();
        let event = claude(json!("claude-opus-5-5"), json!(400000));
        // An unusable total still streams the window, with a null total.
        let mut fractional = event.clone();
        fractional["totalTokens"] = json!(1.5);
        for event in [&event, &fractional] {
            deliver(event, "claude", None, "r", &log, Some(&bus), |v| {
                desktop.push(v.clone())
            })
            .await;
        }
        // The log line stays the full tagged record; the reserved buffer is not subtracted.
        let full = record(&event, "claude", None).unwrap();
        assert_eq!(full["mcpTools"], json!([{"name": "synthetic_tool"}]));
        let second = record(&fractional, "claude", None).unwrap();
        assert_eq!(log.lock().await.pending(), format!("{full}\n{second}\n"));
        let live = |total: Value| json!({"type":"context_usage","engine":"claude",
            "model":"claude-opus-5-5","maxTokens":400000,"totalTokens":total});
        let expected = [live(json!(142230)), live(json!(null))];
        assert_eq!(desktop, expected);
        for want in expected {
            let RemoteRunEvent::Event { run_id, event } = rx.try_recv().unwrap() else {
                panic!("expected transcript")
            };
            assert_eq!((run_id.as_str(), event), ("r", want));
        }
        assert!(rx.is_empty());
    }

    #[tokio::test]
    async fn claude_records_without_a_usable_window_stay_log_only() {
        let bus = RemoteBus::new();
        let mut rx = bus.subscribe();
        let log = Arc::new(TokioMutex::new(LogBuf::new()));
        let opus = json!("claude-opus-5-5");
        let mut events: Vec<Value> = [
            json!(null),
            json!(0),
            json!(-1),
            json!(1.5),
            json!("400000"),
            json!(9007199254740992_u64),
        ]
        .into_iter()
        .map(|limit| claude(opus.clone(), limit))
        .collect();
        let mut missing = claude(opus, json!(1));
        missing.as_object_mut().unwrap().remove("maxTokens");
        events.push(missing);
        events.push(claude(json!(" "), json!(400000)));
        let mut unnamed = claude(json!(null), json!(400000));
        unnamed.as_object_mut().unwrap().remove("model");
        events.push(unnamed);
        let mut expected = String::new();
        for event in &events {
            deliver(event, "claude", None, "r", &log, Some(&bus), |_| {
                panic!("log only")
            })
            .await;
            expected.push_str(&format!("{}\n", record(event, "claude", None).unwrap()));
        }
        assert!(rx.is_empty());
        assert_eq!(log.lock().await.pending(), expected);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn partial_samples_and_empty_scopes_keep_explicit_nulls() {
        let normalize = |event: &Value| record(event, "codex", None);
        let mut event = sample(0);
        let partial = normalize(&event).unwrap();
        assert_eq!(partial["maxTokens"], 475000);
        assert!(partial["totalTokens"].is_null());
        event["maxTokens"] = json!(9007199254740992_u64);
        assert!(normalize(&event).is_none());
        event["phase"] = json!("scope");
        event["turnId"] = Value::Null;
        event["model"] = Value::Null;
        let scope = normalize(&event).unwrap();
        for key in ["totalTokens", "maxTokens", "turnId", "model", "accountId"] {
            assert_eq!(scope.get(key), Some(&Value::Null));
        }
        event["model"] = json!({"unexpected":true});
        assert!(normalize(&event).is_none());
    }

    #[tokio::test]
    async fn measurements_leave_result_totals_cost_and_guard_unchanged() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let now = chrono::Utc::now();
        let snapshot = json!({
            "captured_at": now.to_rfc3339(), "rate_limits_available": true,
            "windows":{"five_hour":{"utilization":95.0,"resets_at":(now + chrono::Duration::hours(2)).to_rfc3339()}}
        });
        crate::commands::settings::set_setting(&db, "plan_usage_codex", &snapshot.to_string())
            .await
            .unwrap();
        let guard = || crate::commands::stats::guard_status(&db, "codex", None);
        let before = guard().await.unwrap();
        assert_eq!(before.percent, 95);
        for (count, total) in [(112660, 1281731_i64), (92238, 861731)] {
            let measurement = record(&sample(count), "codex", None).unwrap();
            let result = json!({"type":"result","model":"gpt-6.2-sol",
                "usage":{"input_tokens":total-131,"output_tokens":31,"cache_read_input_tokens":100}});
            for run in ["with", "without"] {
                if run == "with" {
                    assert!(
                        !insert_usage_from_result(
                            &db,
                            run,
                            "p",
                            "project",
                            "codex",
                            None,
                            &measurement,
                            "c"
                        )
                        .await
                    );
                }
                assert!(
                    insert_usage_from_result(&db, run, "p", "project", "codex", None, &result, "c")
                        .await
                );
            }
        }
        let rows = sqlx::query_as::<_, (i64, f64)>(
            "SELECT total_tokens, cost_usd FROM run_usage ORDER BY total_tokens DESC, run_id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            [1281731, 1281731, 861731, 861731]
        );
        assert_eq!(rows[0], rows[1]);
        assert_eq!(rows[2], rows[3]);
        assert_eq!(json!(guard().await.unwrap()), json!(before));
    }

    #[tokio::test]
    async fn claude_measurement_is_not_turn_usage() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let measurement = record(
            &claude(json!("claude-opus-5-5"), json!(400000)),
            "claude",
            None,
        )
        .unwrap();
        let result = json!({"type":"result","usage":{"input_tokens":142099,
            "output_tokens":31,"cache_read_input_tokens":100}});
        let insert = |run: &'static str, value: Value| {
            let db = db.clone();
            async move {
                insert_usage_from_result(
                    &db,
                    run,
                    "p",
                    "project",
                    "claude",
                    Some("claude-opus-5-5"),
                    &value,
                    "c",
                )
                .await
            }
        };
        assert!(!insert("with", measurement).await);
        for run in ["with", "without"] {
            assert!(insert(run, result.clone()).await);
        }
        let rows = sqlx::query_as::<_, (String, i64, f64)>(
            "SELECT run_id, total_tokens, cost_usd FROM run_usage ORDER BY run_id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].1, rows[0].2), (rows[1].1, rows[1].2));
        assert_eq!(rows[0].1, 142230);
    }
}
