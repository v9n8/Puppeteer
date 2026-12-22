//! A truncated fetch keeps what it did not see; two rows of one thread merge
//! into the one that has messages (DV-91).

use super::*;
use crate::slack_threads::fetched::ts_key;
use crate::slack_threads::slack_fetch::MAX_MESSAGES;

const LATE: &str = "1789877900.000000";

#[tokio::test]
async fn a_truncated_fetch_keeps_stored_messages_and_their_files() {
    let env = Env::new("truncated").await;
    let mut late = env.msg(LATE, "U1", "late reply with a file");
    late["files"] = json!([env.file_meta("F9", "late.png", "image/png", 4)]);
    let first = vec![
        env.msg(ROOT, "U1", "root"),
        env.msg("1789877284.000001", "U1", "first reply"),
        late,
    ];
    env.mock.with(|d| {
        d.replies.insert(ROOT.into(), vec![first]);
        d.files.insert("F9".into(), (200, "image/png".into(), b"\x89PNG".to_vec()));
    });
    let id = env.add(LINK).await;
    env.run(&id).await;
    assert_eq!(env.view(&id).await.messages.len(), 3);

    // Now the thread is longer than MAX_MESSAGES: the late reply is past the cut.
    let mut page = vec![env.msg(ROOT, "U1", "root")];
    for i in 1..=MAX_MESSAGES {
        page.push(env.msg(&format!("1789877284.{i:06}"), "U1", &format!("reply {i}")));
    }
    env.mock.with(|d| {
        d.replies.insert(ROOT.into(), vec![page]);
    });
    env.state.refresh(&id).await.unwrap();
    env.run(&id).await;

    let (status, _, warnings) = env.status(&id).await;
    assert_eq!(status, "ready");
    assert!(warnings.contains(&"truncated".to_string()), "{warnings:?}");
    let v = env.view(&id).await;
    assert_eq!(v.messages.len(), MAX_MESSAGES + 1, "1000 fetched + the kept late reply");
    assert!(v.messages.iter().any(|m| m.ts == LATE && m.text_raw == "late reply with a file"));
    let files: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM slack_files WHERE thread_id = ? AND slack_file_id = 'F9'")
            .bind(&id)
            .fetch_one(&env.db)
            .await
            .unwrap();
    assert_eq!(files, 1, "the kept message keeps its file");
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT ts, seq FROM slack_messages WHERE thread_id = ? ORDER BY seq")
            .bind(&id)
            .fetch_all(&env.db)
            .await
            .unwrap();
    for (i, pair) in rows.windows(2).enumerate() {
        assert!(ts_key(&pair[0].0) < ts_key(&pair[1].0), "seq follows ts at {i}");
    }
    assert_eq!(rows.iter().map(|(_, s)| *s).collect::<Vec<_>>(), (0..rows.len() as i64).collect::<Vec<_>>());
    assert_eq!(rows.last().unwrap().0, LATE);
    // Replies are counted on the stored set, so the kept late reply is the last one.
    assert_eq!(v.summary.reply_count, rows.len() as i64 - 1);
    assert_eq!(v.summary.last_reply_ts.as_deref(), Some(LATE));
}

#[test]
fn the_row_with_messages_wins_a_merge() {
    use crate::slack_threads::job::keeps_other;
    // Exactly one has messages: that one, whatever the dates say.
    assert!(keeps_other(false, true, "2026-12-30", "a", "2026-01-01", "b"));
    assert!(!keeps_other(true, false, "2026-01-01", "b", "2026-12-30", "a"));
    // Both or neither: the existing rule (newer, then smaller id).
    assert!(keeps_other(true, true, "2026-01-01", "b", "2026-01-02", "a"));
    assert!(!keeps_other(false, false, "2026-01-02", "b", "2026-01-01", "a"));
    assert!(keeps_other(false, false, "2026-01-01", "b", "2026-01-01", "a"));
}

#[tokio::test]
async fn an_empty_newer_twin_merges_into_the_older_row_with_messages() {
    let env = Env::new("merge-msgs").await;
    env.seed_thread();
    let id = env.add(LINK).await;
    env.run(&id).await;
    sqlx::query("UPDATE slack_threads SET updated_at = '2026-01-01' WHERE id = ?")
        .bind(&id)
        .execute(&env.db)
        .await
        .unwrap();
    let odd = "<https://Malme.slack.com/archives/C0B83GHDTFG/p1789877300000100?thread_ts=1789877283.026359&cid=C0B83GHDTFG>";
    legacy_row(&env, "b-row", Some(odd), None, "2026-12-30").await;

    let end = job::run_job(env.state.ctx(), "b-row").await;
    assert_eq!(end, job::JobEnd::MergedInto(id.clone()));
    let all = store::list(&env.db, None, None).await.unwrap();
    assert_eq!(all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec![id.as_str()]);
    assert_eq!(env.view(&id).await.messages.len(), 3);
}
