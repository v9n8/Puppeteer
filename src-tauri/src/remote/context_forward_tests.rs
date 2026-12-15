mod context {
    use super::*;
    use serde_json::{json, Value};
    use tokio::time::timeout;

    fn sample(seq: u64, count: u64) -> Value {
        json!({
            "type":"context_usage", "engine":"codex", "accountId":"a1", "threadId":"th1",
            "model":"gpt-6.2-sol", "streamId":"s1", "seq":seq, "turnId":"t1",
            "phase":"sample", "totalTokens":count, "maxTokens":475000
        })
    }

    fn claude_live() -> Value {
        json!({"type":"context_usage", "engine":"claude", "model":"claude-opus-5-5",
            "maxTokens":400000, "totalTokens":88000})
    }

    async fn check_stream(multi: bool) {
        let (host, ctrl) = RoomSession::test_pair();
        let bus = RemoteBus::new();
        let (tx, mut rx) = crate::remote::outbound::channel();
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let allowed = if multi { "r_open" } else { "r_linked" };
        let task = tokio::spawn(forward_loop(
            bus.clone(),
            host,
            "room".into(),
            tx,
            Arc::new(SeqCounter::default()),
            db,
            scope(multi, &["r_linked", "r_open"]),
        ));
        let publish = |run: &str, event: Value| {
            bus.publish(RemoteRunEvent::Event {
                run_id: run.into(),
                event,
            });
        };
        let open = |env: crate::remote::protocol::Envelope| -> Value {
            serde_json::from_slice(&ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap()
        };
        let expected = |event: Value| json!({"kind":"stream","run_id":allowed,"event":event});
        let ready =
            json!({"type":"system","subtype":"init","session_id":"th1","contextStreamId":"s1"});
        timeout(Duration::from_secs(5), async {
            loop {
                publish(allowed, ready.clone());
                if let Ok(Some(env)) = timeout(Duration::from_millis(50), rx.recv()).await {
                    assert_eq!(open(env), expected(ready.clone()));
                    break;
                }
            }
            let forbidden = if multi { "r_closed" } else { "r_open" };
            publish(forbidden, claude_live());
            publish(forbidden, sample(2, 999));
            let done = json!({"type":"result","subtype":"success"});
            let stream = [claude_live(), sample(2, 112660), sample(3, 92238), done];
            for event in stream.clone() {
                publish(allowed, event);
            }
            for event in stream {
                assert_eq!(open(rx.recv().await.unwrap()), expected(event));
            }
        })
        .await
        .expect("ordered stream through result");
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn linked_run_only_even_with_another_subscription() {
        check_stream(false).await;
    }

    #[tokio::test]
    async fn multi_run_transcript_requires_subscription() {
        check_stream(true).await;
    }

    #[tokio::test]
    async fn history_carries_the_same_measurements_in_order() {
        let (host, ctrl) = RoomSession::test_pair();
        let (tx, mut rx) = crate::remote::outbound::channel();
        let path = temp_log("context");
        let claude = json!({"type":"context_usage", "engine":"claude",
            "model":"claude-opus-5-5", "totalTokens":142230, "maxTokens":400000,
            "categories":{"autocompact_buffer":33000}, "mcpToolCount":0, "mcpTools":[],
            "memoryFiles":{"count":0, "tokens":0}});
        let lines = [
            claude.to_string(),
            sample(2, 112660).to_string(),
            sample(3, 92238).to_string(),
            json!({"type":"result","usage":{"input_tokens":861731}}).to_string(),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let sent =
            replay_history(&host, "room", "r_open", &path, &tx, &SeqCounter::default()).await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(sent, lines.len());
        let env = rx.try_recv().unwrap();
        let payload: StreamPayload =
            serde_json::from_slice(&ctrl.open(env.cipher.as_deref().unwrap()).unwrap()).unwrap();
        assert_eq!(
            json!(payload),
            json!({"kind":"history","run_id":"r_open","lines":lines,"done":true})
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn context_settings_remain_permitted_and_audited() {
        use crate::remote::guard;
        assert!(guard::audited_command("update_setting"));
        assert!(!guard::is_local_only_command("update_setting"));
        for key in ["context_limit_override", "context_warn_percent"] {
            assert!(guard::remote_may_set_setting(key));
        }
        assert!(!guard::remote_may_set_setting("extra_args"));
    }
}
