//! Replying to a thread.

use super::*;

#[tokio::test]
async fn post_reply_posts_to_the_thread_and_refreshes() {
    let env = Env::new("post-reply").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;

    let err = env.state.post_reply(&id, "   ").await.unwrap_err();
    assert_eq!(err.code, "empty_reply");
    assert!(env.mock.with(|d| d.posted.is_empty()));

    let s = env
        .state
        .post_reply(&id, "  Thanks, I will check it.  ")
        .await
        .unwrap();
    assert_eq!(s.fetch_status, "pending");
    let posted = env.mock.with(|d| d.posted.clone());
    assert_eq!(
        posted,
        vec![json!({ "channel": CH, "thread_ts": ROOT, "text": "Thanks, I will check it." })]
    );
    let calls = env.mock.requests("/api/chat.postMessage");
    assert_eq!(calls[0].1.as_deref(), Some("Bearer xoxp-secret-1"));

    env.run(&id).await;
    let v = env.view(&id).await;
    assert_eq!(v.messages.len(), 4);
    assert_eq!(v.messages[3].text_raw, "Thanks, I will check it.");
}

#[tokio::test]
async fn post_reply_maps_slack_errors() {
    let env = Env::new("post-reply-err").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    env.mock.with(|d| {
        d.post_error =
            Some(json!({ "ok": false, "error": "missing_scope", "needed": "chat:write" }))
    });
    let err = env.state.post_reply(&id, "hi").await.unwrap_err();
    assert_eq!(
        (err.code.as_str(), err.detail.as_str()),
        ("post_missing_scope", "chat:write")
    );
    env.mock
        .with(|d| d.post_error = Some(json!({ "ok": false, "error": "not_in_channel" })));
    let err = env.state.post_reply(&id, "hi").await.unwrap_err();
    assert_eq!(err.code, "not_in_channel");
    // Nothing was refreshed: the thread stays ready.
    assert_eq!(env.status(&id).await.0, "ready");
}
