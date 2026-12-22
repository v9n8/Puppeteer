use super::*;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

#[tokio::test]
async fn week_start_is_monday_until_it_is_set() {
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().week_start, "monday");
}

#[tokio::test]
async fn week_start_reads_the_stored_value() {
    let db = db().await;
    set_setting(&db, "week_start", "sunday").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().week_start, "sunday");
}

#[test]
fn week_start_is_portable() {
    assert!(is_portable_setting("week_start"));
}

#[tokio::test]
async fn pr_inbox_poll_minutes_is_five_until_it_is_set() {
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_poll_minutes, "5");
    set_setting(&db, crate::pr_inbox::POLL_MINUTES_KEY, "0").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_poll_minutes, "0");
}

/// The poll period follows a backup; the seen sets (review list, My PRs) are this machine's state.
#[test]
fn pr_inbox_poll_minutes_is_portable_but_not_the_seen_set() {
    assert!(is_portable_setting(crate::pr_inbox::POLL_MINUTES_KEY));
    assert!(!is_portable_setting(crate::pr_inbox::SEEN_KEY));
    assert!(!is_portable_setting(crate::pr_inbox::MY_PRS_SEEN_KEY));
}

/// The re-review prompt choice and text follow a backup (DV-61).
#[tokio::test]
async fn pr_inbox_rereview_prompt_is_default_until_set_and_portable() {
    use crate::pr_inbox::rereview::{REREVIEW_PROMPT_KEY, REREVIEW_PROMPT_MODE_KEY};
    let db = db().await;
    let settings = read_settings(&db).await.unwrap();
    assert_eq!((settings.pr_inbox_rereview_prompt_mode.as_str(), settings.pr_inbox_rereview_prompt.as_str()), ("default", ""));
    set_setting(&db, REREVIEW_PROMPT_MODE_KEY, "custom").await.unwrap();
    set_setting(&db, REREVIEW_PROMPT_KEY, "Again").await.unwrap();
    let settings = read_settings(&db).await.unwrap();
    assert_eq!((settings.pr_inbox_rereview_prompt_mode.as_str(), settings.pr_inbox_rereview_prompt.as_str()), ("custom", "Again"));
    assert!(is_portable_setting(REREVIEW_PROMPT_MODE_KEY));
    assert!(is_portable_setting(REREVIEW_PROMPT_KEY));
}

/// The reading-guide prompt is blank (the default) until set, and follows a backup (TU-13).
#[tokio::test]
async fn pr_inbox_guide_prompt_is_default_until_set_and_portable() {
    use crate::pr_inbox::guide::GUIDE_PROMPT_KEY;
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_guide_prompt, "");
    set_setting(&db, GUIDE_PROMPT_KEY, "Guide me").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_guide_prompt, "Guide me");
    assert!(is_portable_setting(GUIDE_PROMPT_KEY));
}

/// Auto-Done is off until switched on, and follows a backup (TU-12).
#[tokio::test]
async fn pr_inbox_auto_done_is_off_until_set_and_portable() {
    use crate::pr_inbox::auto_done::AUTO_DONE_KEY;
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_auto_done, "false");
    set_setting(&db, AUTO_DONE_KEY, "true").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_auto_done, "true");
    assert!(is_portable_setting(AUTO_DONE_KEY));
}
