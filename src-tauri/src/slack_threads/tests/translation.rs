//! Translation: partial / total failure, re-translate, engine errors.

use super::*;

#[tokio::test]
async fn translation_partial_and_total_failure() {
    let mut engine = FakeEngine::new();
    engine.drop = vec!["Looking".into()];
    let env = Env::with_engine("partial", engine).await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let (s, _, w) = env.status(&id).await;
    assert_eq!(
        (s.as_str(), w),
        ("ready", vec!["translate_partial".to_string()])
    );
    let v = env.view(&id).await;
    assert_eq!(v.messages[1].translate_status, "error");
    assert_eq!(
        v.messages[1].translate_error.as_deref(),
        Some("missing_block")
    );
    assert!(v.messages[1].text_vi.is_none());

    let mut engine = FakeEngine::new();
    engine.unavailable = true;
    let env = Env::with_engine("allfail", engine).await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let (s, code, _) = env.status(&id).await;
    assert_eq!(
        (s.as_str(), code.as_deref()),
        ("error", Some("translate_failed"))
    );
    // Originals stay readable, the title is derived from the original parent
    // and original-text search still works (B-4).
    let v = env.view(&id).await;
    assert_eq!(v.messages.len(), 3);
    assert_eq!(
        v.summary.title,
        "デプロイ失敗 @Bob B `npm run build` :fire:"
    );
    assert_eq!(
        store::list(&env.db, None, Some("looking into"))
            .await
            .unwrap()
            .len(),
        1
    );
    let detail: Option<String> =
        sqlx::query_scalar("SELECT fetch_error FROM slack_threads WHERE id = ?")
            .bind(&id)
            .fetch_one(&env.db)
            .await
            .unwrap();
    assert_eq!(detail.as_deref(), Some("no engine"));
}

#[tokio::test]
async fn retranslate_redoes_every_message_and_keeps_old_text_on_failure() {
    let env = Env::new("retr").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let calls = env.engine.calls();
    let before = env.view(&id).await;
    let translated = before
        .messages
        .iter()
        .filter(|m| m.translate_status == "done")
        .count();
    assert!(translated > 0);

    // Fail one message in both the batch and its retry.
    *env.engine.drop_once.lock().unwrap() = vec!["Looking".into(), "Looking".into()];
    env.state.retranslate(&id).await.unwrap();
    env.run(&id).await;
    assert!(env.engine.calls() > calls);
    let first = env.engine.prompts.lock().unwrap()[calls].clone();
    assert_eq!(first.matches("\n</m>\n").count(), translated);
    let after = env.view(&id).await;
    for (b, a) in before.messages.iter().zip(&after.messages) {
        assert_eq!(a.text_vi, b.text_vi);
    }
    let failed = after
        .messages
        .iter()
        .find(|m| m.text_raw.contains("Looking"))
        .unwrap();
    assert_eq!(failed.translate_status, "error");
    assert!(failed.text_vi.is_some());

    assert_eq!(
        env.state.retranslate("nope").await.unwrap_err().code,
        "not_found"
    );
}

#[test]
fn engine_errors_are_english() {
    use crate::commands::translate as t;
    assert_eq!(
        english_engine_error(t::ERR_SESSION_ENDED),
        "translation ended unexpectedly"
    );
    assert_eq!(
        english_engine_error(t::ERR_NOTHING_TO_TRANSLATE),
        "nothing to translate"
    );
    assert_eq!(
        english_engine_error(&format!("{}broken pipe", t::ERR_SEND_PREFIX)),
        "failed to send the request: broken pipe"
    );
    assert_eq!(
        english_engine_error("Failed to spawn sidecar (node): x"),
        "Failed to spawn sidecar (node): x"
    );
    assert_eq!(english_engine_error("Lỗi lạ"), "translation engine error");
}
