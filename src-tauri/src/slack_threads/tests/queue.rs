//! Queue and job lifecycle: no token, re-import, re-runs, merges, startup recovery, Slack off, search.

use super::*;

#[tokio::test]
async fn no_token_add_goes_straight_to_error() {
    let db = memory_db().await;
    let app_data = temp_dir("notoken");
    let tokens = Tokens::default();
    let st = offline_state(&db, &app_data, &tokens);
    let r = st.add_thread(LINK, Some("p1"), None, false).await.unwrap();
    assert_eq!((r.status, r.fetch_status.as_str()), ("created", "error"));
    assert_eq!(r.error_code.as_deref(), Some("no_token"));
    assert!(st.pop().is_none(), "nothing queued without a token");
    let status = token::token_status(&db, &tokens.lookup()).await.unwrap();
    assert_eq!(status.state, "none");
    // DM / bad link / unknown project never create a row.
    for (url, pid, code) in [
        (
            "https://malme.slack.com/archives/D0B83GHDTFG/p1789877283026359",
            None,
            "dm_unsupported",
        ),
        ("nope", None, "invalid_link"),
        (LINK, Some("missing"), "invalid_project"),
    ] {
        let e = st.add_thread(url, pid, None, false).await.unwrap_err();
        assert_eq!(e.code, code);
    }
    assert_eq!(store::list(&db, None, None).await.unwrap().len(), 1);
    // Tokens that don't look like Slack tokens are ignored; xoxb counts.
    tokens.set(&db, "a", "not-a-token").await;
    assert_eq!(
        token::token_status(&db, &tokens.lookup())
            .await
            .unwrap()
            .state,
        "none"
    );
    tokens.set(&db, "b", "xoxb-1").await;
    tokens.set(&db, "c", "xoxp-2").await;
    let s = token::token_status(&db, &tokens.lookup()).await.unwrap();
    assert_eq!(s.state, "multiple");
    assert_eq!(s.sources.len(), 2);
    assert!(!serde_json::to_string(&s).unwrap().contains("xox"));
    let _ = std::fs::remove_dir_all(&app_data);
}

#[tokio::test]
async fn reimport_keeps_title_project_position() {
    let db = memory_db().await;
    let app_data = temp_dir("reimport");
    let tokens = Tokens::default();
    tokens.set(&db, "s", TOKEN).await;
    let st = offline_state(&db, &app_data, &tokens);
    let a = st.add_thread(LINK, None, None, false).await.unwrap();
    let b = st
        .add_thread(
            "https://malme.slack.com/archives/C0000000002/p1789877283026359",
            None,
            None,
            false,
        )
        .await
        .unwrap();
    // New rows go on top.
    let ids: Vec<_> = store::list(&db, None, None)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(ids, vec![b.id.clone(), a.id.clone()]);
    store::rename(&db, &a.id, "  My thread ").await.unwrap();
    store::set_project(&db, &a.id, Some("p1")).await.unwrap();
    store::reorder(&db, &[a.id.clone(), b.id.clone()])
        .await
        .unwrap();
    while st.pop().is_some() {}

    // Same thread via a reply link + other project + title → all kept.
    let reply = "https://malme.slack.com/archives/C0B83GHDTFG/p1789877300000100?thread_ts=1789877283.026359&cid=C0B83GHDTFG";
    let again = st
        .add_thread(reply, Some("p2"), Some("Other"), true)
        .await
        .unwrap();
    assert_eq!(
        (again.id.as_str(), again.status),
        (a.id.as_str(), "existing")
    );
    let s = store::get_summary(&db, &a.id).await.unwrap();
    assert_eq!((s.title.as_str(), s.title_custom), ("My thread", true));
    assert_eq!(s.project_id.as_deref(), Some("p1"));
    assert_eq!(s.position, 0);
    assert_eq!(s.fetch_status, "pending");
    // Thread without project gets the requested one; title applies when not custom.
    let again = st
        .add_thread(&b_url(), Some("p2"), Some("Named"), true)
        .await
        .unwrap();
    assert_eq!(again.id, b.id);
    let s = store::get_summary(&db, &b.id).await.unwrap();
    assert_eq!(s.project_id.as_deref(), Some("p2"));
    assert_eq!((s.title.as_str(), s.title_custom), ("Named", true));
    assert_eq!(store::list(&db, None, None).await.unwrap().len(), 2);

    // Rename validation.
    assert_eq!(
        store::rename(&db, &a.id, " ").await.unwrap_err().code,
        "invalid_title"
    );
    assert_eq!(
        store::rename(&db, "zz", "x").await.unwrap_err().code,
        "not_found"
    );
    assert_eq!(
        store::set_project(&db, &a.id, Some("nope"))
            .await
            .unwrap_err()
            .code,
        "invalid_project"
    );
    let _ = std::fs::remove_dir_all(&app_data);
}

#[tokio::test]
async fn running_job_gets_a_single_rerun() {
    let db = memory_db().await;
    let app_data = temp_dir("rerun");
    let tokens = Tokens::default();
    tokens.set(&db, "s", TOKEN).await;
    let st = offline_state(&db, &app_data, &tokens);
    let r = st.add_thread(LINK, None, None, false).await.unwrap();
    let (id, _) = st.pop().unwrap();
    assert_eq!(id, r.id);
    assert!(st.is_running(&id));
    sqlx::query("UPDATE slack_threads SET fetch_status = 'fetching' WHERE id = ?")
        .bind(&id)
        .execute(&db)
        .await
        .unwrap();
    for _ in 0..3 {
        st.refresh(&id).await.unwrap();
    }
    st.add_thread(LINK, None, None, true).await.unwrap();
    // Still fetching (not reset to pending), nothing queued, one re-run flagged.
    assert_eq!(
        store::get_summary(&db, &id).await.unwrap().fetch_status,
        "fetching"
    );
    {
        let q = st.queue.lock().unwrap();
        assert!(q.pending.is_empty());
        assert_eq!(q.rerun.len(), 1);
        assert_eq!(q.rerun.get(&id), Some(&true));
    }
    let _ = std::fs::remove_dir_all(&app_data);
}

/// A panicking job frees its thread: no stuck `running` mark, an error row, and the
/// next request queues a job again.
#[tokio::test]
async fn a_panicking_job_frees_its_thread() {
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();
    let db = memory_db().await;
    let app_data = temp_dir("panic");
    let tokens = Tokens::default();
    tokens.set(&db, "s", TOKEN).await;
    let st = offline_state(&db, &app_data, &tokens);
    st.add_thread(LINK, None, None, false).await.unwrap();
    let (id, _) = st.pop().unwrap();
    assert!(st.is_running(&id));
    st.refresh(&id).await.unwrap();
    assert!(st.queue.lock().unwrap().rerun.contains_key(&id));

    st.run_guarded(&id, async { panic!("job boom") }).await;
    assert!(!st.is_running(&id));
    {
        let q = st.queue.lock().unwrap();
        assert!(!q.rerun.contains_key(&id) && !q.modes.contains_key(&id) && !q.started.contains_key(&id));
    }
    let s = store::get_summary(&db, &id).await.unwrap();
    assert_eq!((s.fetch_status.as_str(), s.fetch_error_code.as_deref()), ("error", Some("internal")));
    let out = lines.text();
    assert!(out.contains("slack_job_panicked") && out.contains(&id), "{out}");

    st.enqueue(&id, false);
    assert_eq!(st.queue.lock().unwrap().pending, [id.clone()]);
    assert_eq!(st.pop().map(|(i, _)| i), Some(id));
    let _ = std::fs::remove_dir_all(&app_data);
}

/// Equal `updated_at` duplicates pick the same survivor (smaller id),
/// even when both jobs run at once.
#[tokio::test]
async fn equal_timestamp_duplicates_keep_one_row() {
    let env = Env::new("tie").await;
    env.seed_thread();
    let odd = "<https://Malme.slack.com/archives/C0B83GHDTFG/p1789877300000100?thread_ts=1789877283.026359&cid=C0B83GHDTFG>";
    legacy_row(&env, "b-row", Some(odd), None, "2026-10-05").await;
    legacy_row(&env, "a-row", Some(odd), None, "2026-10-05").await;
    let ctx = env.state.ctx().clone();
    let ctx2 = ctx.clone();
    let (ra, rb) = tokio::join!(
        async move { job::run_job(&ctx, "a-row").await },
        async move { job::run_job(&ctx2, "b-row").await },
    );
    let all = store::list(&env.db, None, None).await.unwrap();
    assert_eq!(all.len(), 1, "{ra:?} {rb:?}");
    assert_eq!(all[0].id, "a-row");
    assert_eq!(rb, job::JobEnd::MergedInto("a-row".into()));
}

/// Merging into a row whose job is running only flags a re-run.
#[tokio::test]
async fn merge_into_running_row_flags_rerun() {
    let env = Env::new("mergerun").await;
    env.seed_thread();
    legacy_row(&env, "keep", Some(LINK), Some(CH), "2026-10-09").await;
    let odd = "<https://Malme.slack.com/archives/C0B83GHDTFG/p1789877300000100?thread_ts=1789877283.026359&cid=C0B83GHDTFG>";
    legacy_row(&env, "dup", Some(odd), None, "2026-10-01").await;
    sqlx::query("UPDATE slack_threads SET fetch_status = 'fetching' WHERE id = 'keep'")
        .execute(&env.db)
        .await
        .unwrap();
    // "keep" is being processed by another worker.
    env.state
        .queue
        .lock()
        .unwrap()
        .running
        .insert("keep".into());
    env.state.run_one("dup", false).await;
    let s = store::get_summary(&env.db, "keep").await.unwrap();
    assert_eq!(s.fetch_status, "fetching");
    let q = env.state.queue.lock().unwrap();
    assert!(q.pending.is_empty());
    assert_eq!(q.rerun.get("keep"), Some(&false));
}

#[test]
fn merge_rule_is_deterministic() {
    use super::job::keep_other;
    assert!(keep_other("2026-01-01", "b", "2026-01-02", "a"));
    assert!(!keep_other("2026-01-02", "b", "2026-01-01", "a"));
    assert!(keep_other("2026-01-01", "b", "2026-01-01", "a"));
    assert!(!keep_other("2026-01-01", "a", "2026-01-01", "b"));
}

#[tokio::test]
async fn api_jobs_notify_ui_jobs_do_not() {
    let env = Env::new("notify").await;
    env.seed_thread();
    let id = env
        .state
        .add_thread(LINK, None, None, true)
        .await
        .unwrap()
        .id;
    // Receiving over the API asks the UI to open the thread right away.
    assert_eq!(*env.events.received.lock().unwrap(), vec![id.clone()]);
    env.run(&id).await;
    assert_eq!(
        *env.events.finished.lock().unwrap(),
        vec![(id.clone(), true)]
    );
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.events.finished.lock().unwrap().len(), 1);
    // UI adds / refreshes never open it.
    env.state.add_thread(LINK, None, None, false).await.unwrap();
    assert_eq!(env.events.received.lock().unwrap().len(), 1);
    // Sending the same thread again over the API opens it again.
    env.state.add_thread(LINK, None, None, true).await.unwrap();
    assert_eq!(*env.events.received.lock().unwrap(), vec![id.clone(), id]);
}

#[tokio::test]
async fn startup_recover_resets_and_cleans_orphans() {
    let env = Env::new("recover").await;
    for (id, status, code, legacy) in [
        ("a", "fetching", None, 0),
        ("b", "translating", None, 0),
        ("c", "error", Some("network"), 0),
        ("d", "error", Some("thread_not_found"), 0),
        ("e", "error", Some("thread_not_found"), 1),
        ("f", "ready", None, 0),
    ] {
        sqlx::query(
            "INSERT INTO slack_threads (id, created_at, updated_at, fetch_status, fetch_error_code, legacy) \
             VALUES (?, '2026', '2026', ?, ?, ?)",
        )
        .bind(id)
        .bind(status)
        .bind(code)
        .bind(legacy)
        .execute(&env.db)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO slack_legacy_orphans (id) VALUES ('gone'), ('../evil')")
        .execute(&env.db)
        .await
        .unwrap();
    std::fs::create_dir_all(env.app_data.join("slack-threads/gone/files")).unwrap();
    env.state.startup_recover().await;
    let statuses: Vec<(String, String)> =
        sqlx::query_as("SELECT id, fetch_status FROM slack_threads ORDER BY id")
            .fetch_all(&env.db)
            .await
            .unwrap();
    let pending: Vec<_> = statuses
        .iter()
        .filter(|(_, s)| s == "pending")
        .map(|(i, _)| i.as_str())
        .collect();
    assert_eq!(pending, vec!["a", "b", "c", "e"]);
    assert!(!env.app_data.join("slack-threads/gone").exists());
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slack_legacy_orphans")
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
    assert_eq!(env.state.queue.lock().unwrap().pending.len(), 4);
}

/// Writes that fail at startup are logged with their error, and recovery goes on.
#[tokio::test]
async fn startup_recover_logs_failed_writes() {
    let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();
    let env = Env::new("recover-fail").await;
    sqlx::query(
        "INSERT INTO slack_threads (id, created_at, updated_at, fetch_status, legacy) VALUES \
         ('a', '2026', '2026', 'fetching', 0), ('e', '2026', '2026', 'error', 1)",
    )
    .execute(&env.db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO slack_legacy_orphans (id) VALUES ('gone')")
        .execute(&env.db)
        .await
        .unwrap();
    for sql in [
        "CREATE TRIGGER no_update BEFORE UPDATE ON slack_threads BEGIN SELECT RAISE(ABORT, 'update boom'); END",
        "CREATE TRIGGER no_delete BEFORE DELETE ON slack_legacy_orphans BEGIN SELECT RAISE(ABORT, 'delete boom'); END",
    ] {
        sqlx::query(sql).execute(&env.db).await.unwrap();
    }
    std::fs::create_dir_all(env.app_data.join("slack-threads/gone")).unwrap();

    env.state.startup_recover().await;
    let out = lines.text();
    for needle in [
        "slack_recover_unfinished_reset_failed",
        "slack_recover_error_retry_failed",
        "slack_recover_orphan_delete_failed",
        "update boom",
        "delete boom",
    ] {
        assert!(out.contains(needle), "{needle}: {out}");
    }
    // Later steps still ran: the orphan's folder is gone even though its row stayed.
    assert!(!env.app_data.join("slack-threads/gone").exists());
}

#[tokio::test]
async fn slack_off_queues_nothing_at_startup_until_turned_back_on() {
    let env = Env::new("recover-off").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.state.queue.lock().unwrap().pending.clear();
    set_slack(&env.db, false).await;

    env.state.startup_recover().await;
    assert!(env.state.queue.lock().unwrap().pending.is_empty());
    // The hook's path while off: still nothing.
    env.state.resume().await;
    assert!(env.state.queue.lock().unwrap().pending.is_empty());
    assert_eq!(env.status(&id).await.0, "pending");

    set_slack(&env.db, true).await;
    env.state.resume().await;
    assert_eq!(env.state.queue.lock().unwrap().pending, [id.clone()]);
    env.run(&id).await;
    assert_eq!(env.status(&id).await.0, "ready");
}

#[tokio::test]
async fn queued_job_makes_no_network_call_while_slack_is_off() {
    let env = Env::new("run-off").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    set_slack(&env.db, false).await;

    env.run(&id).await;
    assert_eq!(env.status(&id).await.0, "pending", "left for resume");
    assert!(env.mock.requests("").is_empty(), "no Slack call");
    assert!(!env.state.is_running(&id));

    set_slack(&env.db, true).await;
    env.state.resume().await;
    env.run(&id).await;
    assert_eq!(env.status(&id).await.0, "ready");
    assert!(!env.mock.requests("").is_empty());
}

#[tokio::test]
async fn search_is_unicode_case_insensitive() {
    let env = Env::new("search").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    store::rename(&env.db, &id, "Triển khai ＡＢＣ")
        .await
        .unwrap();
    for q in ["TRIỂN", "triển", "ａｂｃ", "デプロイ", "vi:fixed"] {
        assert_eq!(
            store::list(&env.db, None, Some(q)).await.unwrap().len(),
            1,
            "{q}"
        );
    }
    assert!(store::list(&env.db, None, Some("zzz"))
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        store::list(&env.db, Some("p1"), None).await.unwrap().len(),
        0
    );

    // New-reply badge: seen → new reply → refresh → 1 new.
    store::mark_seen(&env.db, &id).await.unwrap();
    assert_eq!(store::get_summary(&env.db, &id).await.unwrap().new_count, 0);
    env.mock.with(|d| {
        d.replies.get_mut(ROOT).unwrap()[0].push(json!({
            "type": "message", "ts": "1789877600.000000", "thread_ts": ROOT, "user": "U1", "text": "new"
        }));
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;
    let s = store::get_summary(&env.db, &id).await.unwrap();
    assert_eq!(s.new_count, 1);
    assert_eq!(s.title, "Triển khai ＡＢＣ");
    assert_eq!(s.last_reply_at.as_deref(), Some("2026-09-20T04:13:20.000Z"));
}
