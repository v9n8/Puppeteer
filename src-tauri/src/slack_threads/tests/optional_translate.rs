//! Optional translation (DV-91): a thread with translation off skips the
//! `translating` step; translate-only jobs ("Retry failed translations",
//! switching translation on) make no source call; the job worker gates rows by
//! their source.

use super::*;
use crate::slack_threads::JobMode;

/// A five-message thread, fetched (and translated) once.
async fn five_messages(env: &Env) -> String {
    let page: Vec<Value> = (0..5)
        .map(|i| {
            let ts = if i == 0 { ROOT.to_string() } else { format!("1789877284.00000{i}") };
            env.msg(&ts, "U1", &format!("message number {i}"))
        })
        .collect();
    env.mock.with(|d| {
        d.replies.insert(ROOT.into(), vec![page]);
    });
    let id = env.add(LINK).await;
    env.run(&id).await;
    id
}

async fn statuses(env: &Env, id: &str) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as("SELECT text_raw, translate_status, text_vi FROM slack_messages WHERE thread_id = ? ORDER BY seq")
        .bind(id)
        .fetch_all(&env.db)
        .await
        .unwrap()
}

async fn set_row_translate(env: &Env, id: &str, on: bool) {
    sqlx::query("UPDATE slack_threads SET translate = ? WHERE id = ?")
        .bind(on)
        .bind(id)
        .execute(&env.db)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_thread_with_translation_off_is_never_translated() {
    let env = Env::new("translate-off").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    set_row_translate(&env, &id, false).await;
    env.run(&id).await;

    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code), ("ready", None));
    assert_eq!(env.engine.calls(), 0);
    assert!(!env.events.progress.lock().unwrap().iter().any(|p| p.status == "translating"));
    let msgs = statuses(&env, &id).await;
    assert_eq!(msgs.len(), 3);
    assert!(msgs.iter().all(|(_, s, vi)| s == "pending" && vi.is_none()));
    let v = env.view(&id).await;
    assert!(!v.summary.translate);
    assert_eq!(v.summary.title, "デプロイ失敗 @Bob B `npm run build` :fire:");
}

#[tokio::test]
async fn retry_failed_translates_only_the_failed_messages_without_a_fetch() {
    let env = Env::new("retry-failed").await;
    let id = five_messages(&env).await;
    assert_eq!(env.status(&id).await.0, "ready");
    sqlx::query(
        "UPDATE slack_messages SET translate_status = 'error', translate_error = 'x', text_vi = NULL \
         WHERE thread_id = ? AND text_raw IN ('message number 1', 'message number 2', 'message number 4')",
    )
    .bind(&id)
    .execute(&env.db)
    .await
    .unwrap();
    let before = statuses(&env, &id).await;
    let (calls, requests) = (env.engine.calls(), env.mock.requests("").len());

    env.state.enqueue_mode(&id, false, JobMode::RetryFailed);
    env.run(&id).await;

    assert_eq!(env.mock.requests("").len(), requests, "no Slack call");
    let prompts = env.engine.prompts.lock().unwrap()[calls..].join("\n");
    assert!(env.engine.calls() > calls);
    for n in [1, 2, 4] {
        assert!(prompts.contains(&format!("message number {n}")), "{n} retried");
    }
    for n in [0, 3] {
        assert!(!prompts.contains(&format!("message number {n}")), "{n} not sent");
    }
    let after = statuses(&env, &id).await;
    assert!(after.iter().all(|(_, s, _)| s == "done"), "{after:?}");
    assert_eq!(after[0], before[0], "done rows untouched");
    assert_eq!(after[3], before[3], "done rows untouched");
    assert_eq!(env.status(&id).await.0, "ready");
}

#[tokio::test]
async fn translate_only_jobs_keep_the_fetch_warnings_and_time() {
    let env = Env::new("translate-only").await;
    let id = five_messages(&env).await;
    sqlx::query("UPDATE slack_threads SET warnings = '[\"truncated\",\"translate_partial\"]', fetched_at = 'then' WHERE id = ?")
        .bind(&id)
        .execute(&env.db)
        .await
        .unwrap();
    sqlx::query("UPDATE slack_messages SET translate_status = 'pending', text_vi = NULL WHERE thread_id = ? AND seq = 1")
        .bind(&id)
        .execute(&env.db)
        .await
        .unwrap();
    let requests = env.mock.requests("").len();
    env.state.enqueue_mode(&id, false, JobMode::Translate);
    env.run(&id).await;
    assert_eq!(env.mock.requests("").len(), requests);
    let (status, _, warnings) = env.status(&id).await;
    assert_eq!((status.as_str(), warnings), ("ready", vec!["truncated".to_string()]));
    let at: Option<String> = sqlx::query_scalar("SELECT fetched_at FROM slack_threads WHERE id = ?")
        .bind(&id)
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert_eq!(at.as_deref(), Some("then"));
    assert!(statuses(&env, &id).await.iter().all(|(_, s, _)| s == "done"));
}

#[tokio::test]
async fn an_unavailable_engine_stops_a_retry_and_a_failed_batch_is_partial() {
    let mut engine = FakeEngine::new();
    engine.unavailable = true;
    let env = Env::with_engine("retry-unavailable", engine).await;
    let id = five_messages(&env).await;
    // The first run already failed as a whole (Unavailable): every message is `error`.
    assert_eq!(env.status(&id).await.1.as_deref(), Some("translate_failed"));
    assert!(statuses(&env, &id).await.iter().all(|(_, s, _)| s == "error"));
    env.state.enqueue_mode(&id, false, JobMode::RetryFailed);
    env.run(&id).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("error", Some("translate_failed")));
    assert_eq!(env.engine.calls(), 0);

    // A job retries each failed message alone once, so the message must be dropped
    // twice (batch + retry) to end the first job as failed.
    let mut engine = FakeEngine::new();
    engine.drop_once = Mutex::new(vec!["message number 2".into(), "message number 2".into()]);
    let env = Env::with_engine("retry-partial", engine).await;
    let id = five_messages(&env).await;
    assert_eq!(env.status(&id).await.2, vec!["translate_partial".to_string()]);
    env.state.enqueue_mode(&id, false, JobMode::RetryFailed);
    env.run(&id).await;
    assert_eq!(env.status(&id).await.2, Vec::<String>::new(), "retried and done");
}

#[tokio::test]
async fn a_queued_full_refresh_is_not_lost_to_a_translate_request() {
    let env = Env::new("modes").await;
    let id = five_messages(&env).await;
    let requests = env.mock.requests("").len();
    env.state.refresh(&id).await.unwrap();
    env.state.enqueue_mode(&id, false, JobMode::RetryFailed);
    env.run(&id).await;
    assert!(env.mock.requests("").len() > requests, "the full fetch ran");
    assert!(JobMode::Full > JobMode::Translate && JobMode::Translate > JobMode::RetryFailed);
}

#[tokio::test]
async fn switching_off_reaches_the_next_job_only() {
    let env = Env::new("switch-off").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    // Queued while on, switched off before it starts: that job skips translation.
    set_row_translate(&env, &id, false).await;
    env.run(&id).await;
    assert_eq!(env.engine.calls(), 0);
    // Switched back on: the next job translates what is pending.
    set_row_translate(&env, &id, true).await;
    env.state.enqueue_mode(&id, false, JobMode::Translate);
    let requests = env.mock.requests("").len();
    env.run(&id).await;
    assert_eq!(env.mock.requests("").len(), requests, "translate-only, no fetch");
    assert!(env.engine.calls() > 0);
    assert!(statuses(&env, &id).await.iter().all(|(_, s, _)| s == "done" || s == "skipped"));
}

#[tokio::test]
async fn rows_of_a_source_without_a_fetcher_end_with_a_coded_error() {
    let env = Env::new("no-fetcher").await;
    // Every known source has a fetcher now; the worker never starts a row of an unknown one,
    // so the job is run directly.
    source_row(&env.db, "d-row", "x-unknown", "X1", None).await;
    crate::slack_threads::job::run_job(env.state.ctx(), "d-row").await;
    assert_eq!(env.status("d-row").await.1.as_deref(), Some("source_unsupported"));
    // Telegram has a source now: without an import to store it asks for the file.
    source_row(&env.db, "t-row", "telegram", "tg:1", None).await;
    set_prop(&env.db, "telegram", true).await;
    env.state.run_one("t-row", false).await;
    assert_eq!(env.status("t-row").await.1.as_deref(), Some("reimport_required"));
    assert!(env.mock.requests("").is_empty());
}

#[tokio::test]
async fn the_worker_leaves_rows_of_an_off_source_pending() {
    let env = Env::new("source-off").await;
    source_row(&env.db, "t-row", "telegram", "tg:1", None).await;
    sqlx::query("UPDATE slack_threads SET fetch_status = 'pending' WHERE id = 't-row'")
        .execute(&env.db)
        .await
        .unwrap();
    env.state.run_one("t-row", false).await;
    assert_eq!(env.status("t-row").await.0, "pending");
    assert!(env.mock.requests("").is_empty());

    // Slack off, Telegram on: resume queues only the Telegram row.
    env.seed_thread();
    let slack = env.add(LINK).await;
    set_slack(&env.db, false).await;
    set_prop(&env.db, "telegram", true).await;
    env.state.pop();
    env.state.queue.lock().unwrap().running.remove(&slack);
    env.state.resume().await;
    let q = env.state.queue.lock().unwrap();
    assert!(q.pending.iter().any(|x| x == "t-row"));
    assert!(!q.pending.iter().any(|x| *x == slack));
}

#[tokio::test]
async fn switching_translation_on_translates_without_a_fetch() {
    use crate::commands::thread_translate::{retry_failed, set_translate};
    let env = Env::new("switch-on").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    set_row_translate(&env, &id, false).await;
    env.run(&id).await;
    assert_eq!(env.engine.calls(), 0);

    // Nothing failed and translation is off: retry does nothing.
    let s = retry_failed(&env.state, &id).await.unwrap();
    assert!(!s.translate);
    assert!(env.state.queue.lock().unwrap().pending.is_empty());

    let requests = env.mock.requests("").len();
    let s = set_translate(&env.state, &id, true).await.unwrap();
    assert!(s.translate);
    env.run(&id).await;
    assert_eq!(env.mock.requests("").len(), requests, "no fetch");
    assert!(env.engine.calls() > 0);
    assert!(statuses(&env, &id).await.iter().all(|(_, st, vi)| st == "done" && vi.is_some()));

    // Off again: one translate-only pass (it re-derives); a thread without failed
    // messages has no retry.
    let s = set_translate(&env.state, &id, false).await.unwrap();
    assert!(!s.translate);
    env.run(&id).await;
    assert_eq!(env.mock.requests("").len(), requests, "still no fetch");
    assert!(env.state.queue.lock().unwrap().pending.is_empty());
    set_translate(&env.state, &id, true).await.unwrap();
    assert!(env.state.queue.lock().unwrap().pending.is_empty(), "nothing left to translate");
    retry_failed(&env.state, &id).await.unwrap();
    assert!(env.state.queue.lock().unwrap().pending.is_empty());
    assert_eq!(
        set_translate(&env.state, "nope", true).await.unwrap_err().code,
        "not_found"
    );
}

#[tokio::test]
async fn translate_defaults_round_trip_and_refuse_unknown_sources() {
    use crate::commands::thread_translate::{set_translate_default, translate_defaults};
    let db = memory_db().await;
    let got: Vec<(String, bool)> =
        translate_defaults(&db).await.into_iter().map(|d| (d.source, d.on)).collect();
    assert_eq!(
        got,
        vec![("slack".into(), true), ("discord".into(), false), ("telegram".into(), false)]
    );
    set_translate_default(&db, "slack", false).await.unwrap();
    set_translate_default(&db, "telegram", true).await.unwrap();
    let got: Vec<bool> = translate_defaults(&db).await.into_iter().map(|d| d.on).collect();
    assert_eq!(got, vec![false, false, true]);
    assert_eq!(
        set_translate_default(&db, "matrix", true).await.unwrap_err().code,
        "invalid_source"
    );
}

const RAW_TITLE: &str = "デプロイ失敗 @Bob B `npm run build` :fire:";

#[tokio::test]
async fn switching_off_re_derives_the_title_and_search_text_from_the_originals() {
    use crate::commands::thread_translate::set_translate;
    let env = Env::new("switch-off-derive").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    assert!(env.view(&id).await.summary.title.starts_with("VI:"));

    set_translate(&env.state, &id, false).await.unwrap();
    env.run(&id).await;
    assert_eq!(env.view(&id).await.summary.title, RAW_TITLE);
    let search: String = sqlx::query_scalar("SELECT search_text FROM slack_threads WHERE id = ?")
        .bind(&id)
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert!(!search.contains("VI:"), "{search}");
}

#[tokio::test]
async fn switching_on_during_a_running_fetch_flags_a_translate_rerun() {
    use crate::commands::thread_translate::set_translate;
    let env = Env::new("switch-on-running").await;
    let id = five_messages(&env).await;
    assert!(statuses(&env, &id).await.iter().all(|(_, s, _)| s == "done"));
    set_row_translate(&env, &id, false).await;
    // A refresh is in flight (it read `translate` off); nothing is untranslated yet.
    env.state.queue.lock().unwrap().running.insert(id.clone());
    set_translate(&env.state, &id, true).await.unwrap();
    let q = env.state.queue.lock().unwrap();
    assert!(q.rerun.contains_key(&id), "the running job gets a re-run");
    assert_eq!(q.modes.get(&id), Some(&JobMode::Translate));
}

#[tokio::test]
async fn a_translate_only_pass_keeps_a_fetch_error() {
    use crate::commands::thread_translate::set_translate;
    let env = Env::new("keep-fetch-error").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    set_row_translate(&env, &id, false).await;
    env.run(&id).await;
    sqlx::query(
        "UPDATE slack_threads SET fetch_status = 'error', fetch_error_code = 'no_token', \
         fetch_error = 'no token' WHERE id = ?",
    )
    .bind(&id)
    .execute(&env.db)
    .await
    .unwrap();
    let requests = env.mock.requests("").len();

    set_translate(&env.state, &id, true).await.unwrap();
    assert_eq!(env.status(&id).await.1.as_deref(), Some("no_token"), "queueing keeps it");
    env.run(&id).await;
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("error", Some("no_token")));
    assert_eq!(env.mock.requests("").len(), requests, "no fetch");
    assert!(statuses(&env, &id).await.iter().all(|(_, s, vi)| s == "done" && vi.is_some()));
}

#[tokio::test]
async fn a_job_dropped_while_its_source_is_off_keeps_its_mode() {
    let env = Env::new("dropped-mode").await;
    let id = five_messages(&env).await;
    env.state.enqueue_mode(&id, false, JobMode::RetryFailed);
    set_slack(&env.db, false).await;
    env.run(&id).await;
    assert_eq!(env.state.queue.lock().unwrap().modes.get(&id), Some(&JobMode::RetryFailed));

    sqlx::query("UPDATE slack_threads SET fetch_status = 'pending' WHERE id = ?")
        .bind(&id)
        .execute(&env.db)
        .await
        .unwrap();
    set_slack(&env.db, true).await;
    env.state.resume().await;
    let q = env.state.queue.lock().unwrap();
    assert!(q.pending.iter().any(|x| *x == id));
    assert_eq!(q.modes.get(&id), Some(&JobMode::RetryFailed), "not upgraded to a fetch");
}

#[tokio::test]
async fn a_mode_asked_for_a_row_that_goes_is_dropped() {
    let env = Env::new("stale-mode").await;
    let id = five_messages(&env).await;
    env.state.enqueue_mode(&id, false, JobMode::Translate);
    let (pid, api) = env.state.pop().unwrap();
    env.state.enqueue_mode(&id, false, JobMode::RetryFailed);
    sqlx::query("DELETE FROM slack_threads WHERE id = ?")
        .bind(&id)
        .execute(&env.db)
        .await
        .unwrap();
    env.state.run_one(&pid, api).await;
    let q = env.state.queue.lock().unwrap();
    assert!(!q.modes.contains_key(&id));
    assert!(q.pending.is_empty() && q.rerun.is_empty());
}

async fn fetch_error(env: &Env, id: &str) {
    sqlx::query(
        "UPDATE slack_threads SET fetch_status = 'error', fetch_error_code = 'no_token', \
         fetch_error = 'no token' WHERE id = ?",
    )
    .bind(id)
    .execute(&env.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_translate_rerun_after_a_failed_refresh_keeps_the_fetch_error() {
    use crate::commands::thread_translate::set_translate;
    let env = Env::new("rerun-keeps-error").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    set_row_translate(&env, &id, false).await;
    env.run(&id).await;

    env.state.refresh(&id).await.unwrap();
    let (pid, api) = env.state.pop().unwrap();
    // Switched on while the refresh runs; then the refresh fails without a token.
    set_translate(&env.state, &id, true).await.unwrap();
    sqlx::query("UPDATE mcp_servers SET enabled = 0 WHERE id = 'srv1'")
        .execute(&env.db)
        .await
        .unwrap();
    env.state.run_one(&pid, api).await;
    assert_eq!(env.status(&id).await.1.as_deref(), Some("no_token"), "the re-run is queued with it");
    while let Some((next, api)) = env.state.pop() {
        env.state.run_one(&next, api).await;
    }
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("error", Some("no_token")));
    assert!(statuses(&env, &id).await.iter().all(|(_, s, vi)| s == "done" && vi.is_some()));
}

#[tokio::test]
async fn resume_picks_up_a_translate_pass_of_an_error_row_dropped_while_its_source_was_off() {
    use crate::commands::thread_translate::set_translate;
    let env = Env::new("resume-error-row").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    set_row_translate(&env, &id, false).await;
    env.run(&id).await;
    fetch_error(&env, &id).await;

    set_translate(&env.state, &id, true).await.unwrap();
    set_slack(&env.db, false).await;
    env.run(&id).await;
    assert_eq!(env.engine.calls(), 0, "dropped while Slack was off");
    set_slack(&env.db, true).await;
    env.state.resume().await;
    assert_eq!(env.state.queue.lock().unwrap().modes.get(&id), Some(&JobMode::Translate));
    let requests = env.mock.requests("").len();
    env.run(&id).await;
    assert_eq!(env.mock.requests("").len(), requests, "no fetch");
    let (status, code, _) = env.status(&id).await;
    assert_eq!((status.as_str(), code.as_deref()), ("error", Some("no_token")));
    assert!(statuses(&env, &id).await.iter().all(|(_, s, vi)| s == "done" && vi.is_some()));
}
