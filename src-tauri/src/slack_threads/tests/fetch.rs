//! Fetch: full fetch, incremental refresh, Slack error mapping, pagination, scopes, tokens.

use super::*;

#[tokio::test]
async fn full_fetch_translate_and_view() {
    let env = Env::new("full").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    assert_eq!(env.status(&id).await.0, "pending");
    env.run(&id).await;
    assert_eq!(env.status(&id).await, ("ready".into(), None, vec![]));

    let v = env.view(&id).await;
    assert_eq!(v.messages.len(), 3);
    assert_eq!(v.summary.reply_count, 2);
    assert_eq!(v.summary.workspace.as_deref(), Some("Malme"));
    assert_eq!(
        v.summary.workspace_domain.as_deref(),
        Some("malme.slack.com")
    );
    assert_eq!(v.summary.team_id.as_deref(), Some("T1"));
    assert_eq!(v.summary.channel.as_deref(), Some("ch-c0b83ghdtfg"));
    // auth.test's user_id is remembered per workspace.
    let me: Option<String> =
        sqlx::query_scalar("SELECT user_id FROM slack_identities WHERE team_id = 'T1'")
            .fetch_optional(&env.db)
            .await
            .unwrap();
    assert_eq!(me.as_deref(), Some("U-T1"));
    let parent = &v.messages[0];
    assert_eq!(parent.seq, 0);
    assert_eq!(parent.author_name, "Alice");
    // Placeholders restored byte for byte inside the translation.
    assert_eq!(
        parent.text_vi.as_deref(),
        Some("VI:デプロイ失敗 <@U2> `npm run build` :fire:")
    );
    assert_eq!(parent.translate_status, "done");
    assert_eq!(
        parent.reactions,
        vec![store::SlackReaction {
            name: "+1".into(),
            count: 2
        }]
    );
    assert_eq!(parent.file_ids.len(), 2);
    assert!(v.messages[1]
        .text_vi
        .as_deref()
        .unwrap()
        .contains("```\nerror: <foo>\n```"));
    assert_eq!(
        v.messages[2].edited_ts.as_deref(),
        Some("1789877299.000000")
    );
    // Title from the translated parent; users incl. mentions; Bob falls back to real name.
    assert_eq!(
        v.summary.title,
        "VI:デプロイ失敗 @Bob B `npm run build` :fire:"
    );
    assert_eq!(v.users["U2"].display_name, "Bob B");
    assert!(v.users["U1"]
        .avatar_path
        .as_deref()
        .is_some_and(|p| Path::new(p).is_file()));
    assert_eq!(v.channels[CH], "ch-c0b83ghdtfg");

    // Files under slack-threads/<id>/files/<slack_file_id>/.
    let f1 = v
        .files
        .iter()
        .find(|f| f.slack_file_id.as_deref() == Some("F1"))
        .unwrap();
    assert_eq!(f1.download_status, "done");
    assert!(f1.is_image);
    let expected = env
        .app_data
        .join(format!("slack-threads/{id}/files/F1/shot_one.png"));
    assert_eq!(
        f1.file_path.as_deref(),
        Some(expected.to_string_lossy().as_ref())
    );
    assert_eq!(std::fs::read(&expected).unwrap(), b"\x89PNG");

    // Token on file requests, never on avatars (AC-21).
    for (_, auth) in env.mock.requests("/files/") {
        assert_eq!(auth.as_deref(), Some("Bearer xoxp-secret-1"));
    }
    let avatars = env.mock.requests("/avatars/");
    assert_eq!(avatars.len(), 2);
    assert!(avatars.iter().all(|(_, auth)| auth.is_none()));

    // Progress phases in order (AC-35), final `done`.
    let phases: Vec<String> = env
        .events
        .progress
        .lock()
        .unwrap()
        .iter()
        .map(|p| p.phase.clone())
        .fold(Vec::new(), |mut acc, p| {
            if acc.last() != Some(&p) {
                acc.push(p);
            }
            acc
        });
    assert_eq!(
        phases,
        vec![
            "queued",
            "auth",
            "messages",
            "users",
            "files",
            "translate",
            "done"
        ]
    );
    // Search transcript holds both versions with @names.
    let list = store::list(&env.db, None, Some("bob b")).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].preview,
        "VI:デプロイ失敗 @Bob B `npm run build` :fire:"
    );

    // The token never leaks into events or stored data (AC-20).
    let dump = format!(
        "{:?}{:?}",
        env.events.progress.lock().unwrap(),
        env.events.changed.lock().unwrap()
    );
    assert!(!dump.contains("xoxp-"));
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT COALESCE(fetch_error,'') || search_text || COALESCE(thread_url,'') FROM slack_threads",
    )
    .fetch_all(&env.db)
    .await
    .unwrap();
    assert!(rows.iter().all(|(r,)| !r.contains("xoxp-")));
    for p in env.engine.prompts.lock().unwrap().iter() {
        assert!(!p.contains("xoxp-"));
    }
}

#[tokio::test]
async fn refresh_is_incremental() {
    let env = Env::new("incr").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    let calls = env.engine.calls();
    let file_reqs = env.mock.requests("/files/").len();
    let f1 = env
        .app_data
        .join(format!("slack-threads/{id}/files/F1/shot_one.png"));
    let mtime = std::fs::metadata(&f1).unwrap().modified().unwrap();
    let vi_before = env.view(&id).await.messages[1].text_vi.clone();

    // Unchanged thread → 0 batches, no downloads (AC-26, AC-31).
    env.events.progress.lock().unwrap().clear();
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.engine.calls(), calls);
    assert_eq!(env.mock.requests("/files/").len(), file_reqs);
    assert_eq!(std::fs::metadata(&f1).unwrap().modified().unwrap(), mtime);
    assert!(env
        .events
        .progress
        .lock()
        .unwrap()
        .iter()
        .any(|p| p.phase == "translate" && p.total == Some(0)));
    assert_eq!(env.view(&id).await.messages[1].text_vi, vi_before);

    // Edit one message, add a reply, delete a reply, drop F2 (AC-27).
    env.mock.with(|d| {
        let pages = d.replies.get_mut(ROOT).unwrap();
        let msgs = &mut pages[0];
        msgs[0]["files"] = json!([msgs[0]["files"][0].clone()]);
        msgs[2]["text"] = json!("Fixed for real");
        msgs[2]["edited"] = json!({ "ts": "1789877400.000000" });
        msgs.remove(1);
        msgs.push(json!({ "type": "message", "ts": "1789877500.000300", "thread_ts": ROOT, "user": "U2", "text": "Thanks!" }));
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.engine.calls(), calls + 1);
    let last = env.engine.prompts.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.matches("\n</m>\n").count(), 2);
    let v = env.view(&id).await;
    let texts: Vec<_> = v
        .messages
        .iter()
        .map(|m| m.text_vi.clone().unwrap())
        .collect();
    assert_eq!(texts[1], "VI:Fixed for real");
    assert_eq!(texts[2], "VI:Thanks!");
    assert_eq!(v.messages.len(), 3);
    assert_eq!(v.summary.reply_count, 2);
    assert_eq!(v.files.len(), 1);
    assert!(!env
        .app_data
        .join(format!("slack-threads/{id}/files/F2"))
        .exists());
}

#[tokio::test]
async fn slack_error_mapping() {
    // missing_scope on history.
    let env = Env::new("errs").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.mock.with(|d| {
        d.replies_error =
            Some(json!({ "ok": false, "error": "missing_scope", "needed": "channels:history" }))
    });
    env.run(&id).await;
    let (s, code, _) = env.status(&id).await;
    assert_eq!(
        (s.as_str(), code.as_deref()),
        ("error", Some("missing_scope"))
    );
    let fe: Option<String> =
        sqlx::query_scalar("SELECT fetch_error FROM slack_threads WHERE id = ?")
            .bind(&id)
            .fetch_one(&env.db)
            .await
            .unwrap();
    assert_eq!(fe.as_deref(), Some("channels:history"));

    // DM scope → dm_unsupported.
    env.mock.with(|d| {
        d.replies_error =
            Some(json!({ "ok": false, "error": "missing_scope", "needed": "mpim:history" }))
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("dm_unsupported"));

    // is_mpim channel → dm_unsupported.
    env.mock.with(|d| {
        d.replies_error = None;
        d.channel_info.insert(
            CH.into(),
            json!({ "ok": true, "channel": { "id": CH, "is_mpim": true } }),
        );
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("dm_unsupported"));

    // channel_not_found.
    env.mock.with(|d| {
        d.channel_info.insert(
            CH.into(),
            json!({ "ok": false, "error": "channel_not_found" }),
        );
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(
        env.status(&id).await.1.as_deref(),
        Some("channel_not_found")
    );

    // 429 twice then OK → ready.
    env.mock.with(|d| {
        d.channel_info.clear();
        d.rate_limit = 2;
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.status(&id).await.0, "ready");

    // 429 forever → rate_limited; previous data kept (AC-16 style).
    env.mock.with(|d| d.rate_limit = usize::MAX);
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("rate_limited"));
    assert_eq!(env.view(&id).await.messages.len(), 3);

    // Revoked token → invalid_auth, data still there.
    env.mock.with(|d| {
        d.rate_limit = 0;
        d.teams.clear();
    });
    env.state.ctx().auth_cache.clear();
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("invalid_auth"));
    assert_eq!(env.view(&id).await.messages.len(), 3);
}

#[tokio::test]
async fn paginated_replies_keep_order() {
    let env = Env::new("pages").await;
    let pages: Vec<Vec<Value>> = (0..3)
        .map(|p| {
            (0..2)
                .map(|i| {
                    let ts = format!("17898772{:02}.000000", 83 + p * 2 + i);
                    let mut m = env.msg(&ts, "U1", &format!("m{}", p * 2 + i));
                    m["thread_ts"] = json!("1789877283.000000");
                    m
                })
                .collect()
        })
        .collect();
    let root = "1789877283.000000";
    env.mock.with(|d| {
        d.replies.insert(root.into(), pages);
    });
    let id = env
        .add("https://malme.slack.com/archives/C0B83GHDTFG/p1789877283000000")
        .await;
    env.run(&id).await;
    let v = env.view(&id).await;
    let raws: Vec<_> = v.messages.iter().map(|m| m.text_raw.clone()).collect();
    assert_eq!(raws, vec!["m0", "m1", "m2", "m3", "m4", "m5"]);
    assert_eq!(env.mock.requests("/api/conversations.replies").len(), 3);
}

#[tokio::test]
async fn missing_scopes_skip_steps_with_warnings() {
    let env = Env::new("scopes").await;
    env.seed_thread();
    env.mock
        .with(|d| d.scopes = Some("channels:history,groups:history,channels:read".into()));
    let id = env.add(LINK).await;
    env.run(&id).await;
    let (s, _, w) = env.status(&id).await;
    assert_eq!(s, "ready");
    assert_eq!(w, vec!["files_scope", "users_scope"]);
    assert!(env.mock.requests("/files/").is_empty());
    assert!(env.mock.requests("/api/users.info").is_empty());
    let v = env.view(&id).await;
    assert!(v
        .files
        .iter()
        .all(|f| f.download_status == "unavailable" && f.file_path.is_none()));
    assert!(v.files.iter().all(|f| f.permalink.is_some()));

    // No channel read scope → name unavailable, channel = id.
    env.mock
        .with(|d| d.scopes = Some("channels:history,files:read,users:read".into()));
    let id2 = env
        .add("https://malme.slack.com/archives/C0B83GHDTFG/p1789877283026359")
        .await;
    assert_eq!(id2, id);
    env.state.ctx().auth_cache.clear();
    env.run(&id).await;
    assert_eq!(env.status(&id).await.2, vec!["channel_name_unavailable"]);
}

#[tokio::test]
async fn token_selection_by_workspace() {
    let env = Env::new("tokens").await;
    env.seed_thread();
    // Second token for another workspace, registered later.
    env.tokens.set(&env.db, "srv2", "xoxp-other").await;
    env.mock.with(|d| {
        d.teams.insert(
            "xoxp-other".into(),
            ("T2".into(), "Acme".into(), "https://acme.slack.com/".into()),
        );
    });
    let id = env.add(LINK).await;
    env.run(&id).await;
    assert_eq!(env.status(&id).await.0, "ready");
    let replies = env.mock.requests("/api/conversations.replies");
    assert!(replies
        .iter()
        .all(|(_, a)| a.as_deref() == Some("Bearer xoxp-secret-1")));

    // A link from a workspace without a token.
    let other = env
        .add("https://nobody.slack.com/archives/C0000000009/p1789877283026359")
        .await;
    env.run(&other).await;
    assert_eq!(
        env.status(&other).await.1.as_deref(),
        Some("no_token_for_workspace")
    );
}

#[tokio::test]
async fn reply_link_without_thread_ts_resolves_to_the_root() {
    let env = Env::new("reply").await;
    env.seed_thread();
    let reply_ts = "1789877290.000100";
    env.mock.with(|d| {
        let reply = d.replies[ROOT][0][1].clone();
        d.replies.insert(reply_ts.into(), vec![vec![reply]]);
    });
    let root_id = env.add(LINK).await;
    env.run(&root_id).await;
    let id = env
        .add("https://malme.slack.com/archives/C0B83GHDTFG/p1789877290000100")
        .await;
    assert_ne!(id, root_id);
    env.run(&id).await;
    // The newer row wins the merge and now carries the root key.
    let all = store::list(&env.db, None, None).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].thread_ts.as_deref(), Some(ROOT));
    assert_eq!(all[0].thread_url.as_deref(), Some(LINK));
    assert_eq!(all[0].reply_count, 2);
}
