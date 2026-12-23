//! Storing a fetched thread (Slack, Discord or Telegram) while another connection holds the
//! write lock: it waits for that writer instead of ending the refresh with a fetch error.

use super::*;
use crate::slack_threads::fetched::{FetchedMessage, FetchedThread};
use crate::slack_threads::files::RemoteFile;
use crate::slack_threads::job::{Fail, Job};
use crate::slack_threads::link::ThreadLink;
use std::collections::BTreeSet;

#[tokio::test]
async fn storing_a_fetched_thread_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    let app_data = temp_dir("write-lock");
    let state = offline_state(&app.db, &app_data, &Tokens::default());
    source_row(&app.db, "t1", "slack", CH, Some(LINK)).await;
    let file = RemoteFile {
        slack_file_id: "F1".into(),
        message_ts: ROOT.into(),
        name: "a.png".into(),
        title: None,
        mime: None,
        filetype: None,
        size: 3,
        remote_updated: None,
        permalink: None,
        width: None,
        height: None,
        mode: None,
        url: None,
    };
    let fetched = FetchedThread {
        team_id: "T1".into(),
        team_name: "Malme".into(),
        channel_name: None,
        link: ThreadLink {
            host: "malme.slack.com".into(),
            channel_id: CH.into(),
            message_ts: ROOT.into(),
            thread_ts: ROOT.into(),
            canonical_url: LINK.into(),
        },
        messages: vec![FetchedMessage {
            ts: ROOT.into(),
            user_id: Some("U1".into()),
            bot_id: None,
            author_name: None,
            author_icon_url: None,
            subtype: None,
            text: "hello".into(),
            edited_ts: None,
            reactions: vec![],
            files: vec![file],
        }],
        users: vec![],
        users_always: false,
        files_ok: true,
        truncated: false,
        keep_missing: false,
    };
    let mut job = Job {
        ctx: &state.ctx,
        id: "t1".into(),
        status: "fetching",
        phase: "messages",
        warnings: BTreeSet::new(),
        translate_on: false,
    };

    // `Fail` has no `Debug`: show the stored error instead.
    match app.under_concurrent_writer(job.upsert_messages(&fetched, false, false)).await {
        Ok(files) => assert_eq!(files.len(), 1),
        Err(Fail::Error(e)) => panic!("{e}"),
        Err(_) => panic!("the thread row is gone"),
    }
    let file_id: String = sqlx::query_scalar("SELECT id FROM slack_files WHERE thread_id = 't1' AND slack_file_id = 'F1'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    let messages: Vec<(String, String, String)> =
        sqlx::query_as("SELECT ts, text_raw, file_ids FROM slack_messages WHERE thread_id = 't1'")
            .fetch_all(&app.db)
            .await
            .unwrap();
    assert_eq!(messages, vec![(ROOT.to_string(), "hello".to_string(), format!("[\"{file_id}\"]"))]);
    let team: Option<String> = sqlx::query_scalar("SELECT team_id FROM slack_threads WHERE id = 't1'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(team.as_deref(), Some("T1"), "the thread row is updated too");

    drop(state);
    app.close().await;
    let _ = std::fs::remove_dir_all(&app_data);
}
