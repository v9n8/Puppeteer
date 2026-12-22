//! Legacy snapshot rows (migration 0041).

use super::*;

#[tokio::test]
async fn legacy_refetch_replaces_snapshot() {
    let env = Env::new("legacy").await;
    env.seed_thread();
    legacy_row(&env, "leg-1", Some(LINK), Some(CH), "2026-10-02").await;
    let v = env.view("leg-1").await;
    assert!(v.summary.legacy);
    assert_eq!(v.legacy_content.as_deref(), Some("# Old body"));
    assert_eq!(
        v.files[0]
            .file_path
            .as_deref()
            .map(Path::new)
            .map(Path::is_file),
        Some(true)
    );

    env.state.startup_recover().await;
    env.run("leg-1").await;
    let s = env.status("leg-1").await;
    assert_eq!(s.0, "ready");
    let v = env.view("leg-1").await;
    assert!(!v.summary.legacy);
    assert!(v.legacy_content.is_none());
    assert_eq!(v.summary.title, "Title leg-1");
    assert_eq!(v.summary.project_id.as_deref(), Some("p1"));
    assert_eq!(v.summary.position, 5);
    assert!(v.files.iter().all(|f| f.slack_file_id.is_some()));
    assert!(!env
        .app_data
        .join("slack-threads/leg-1/files/old.png")
        .exists());
    assert!(env
        .app_data
        .join("slack-threads/leg-1/files/F1/shot_one.png")
        .exists());
}

#[tokio::test]
async fn legacy_without_url_stays_viewable() {
    let env = Env::new("legacy-nourl").await;
    legacy_row(&env, "leg-2", None, None, "2026-10-02").await;
    assert_eq!(
        env.state.refresh("leg-2").await.unwrap_err().code,
        "legacy_no_url"
    );
    env.state.startup_recover().await;
    env.run("leg-2").await;
    assert_eq!(
        env.status("leg-2").await.1.as_deref(),
        Some("legacy_no_url")
    );
    let v = env.view("leg-2").await;
    assert_eq!(v.legacy_content.as_deref(), Some("# Old body"));
    assert_eq!(v.files.len(), 1);
    assert!(env
        .app_data
        .join("slack-threads/leg-2/files/old.png")
        .exists());
}

#[tokio::test]
async fn duplicate_legacy_rows_are_merged_into_the_newest() {
    let env = Env::new("merge").await;
    env.seed_thread();
    // Older row with an SQL-parsable key, newer one whose URL only the full
    // parser understands (query string) → channel_id NULL.
    legacy_row(&env, "old-row", Some(LINK), Some(CH), "2026-10-01").await;
    let odd = "<https://Malme.slack.com/archives/C0B83GHDTFG/p1789877300000100?thread_ts=1789877283.026359&cid=C0B83GHDTFG>";
    legacy_row(&env, "new-row", Some(odd), None, "2026-10-05").await;
    env.state.startup_recover().await;
    env.run("old-row").await;
    // old-row's job found the newer twin first? Either way one row survives.
    let all = store::list(&env.db, None, None).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, "new-row");
    assert_eq!(all[0].title, "Title new-row");
    assert_eq!(all[0].fetch_status, "ready");
    assert!(!env.app_data.join("slack-threads/old-row").exists());
    assert!(env
        .events
        .changed
        .lock()
        .unwrap()
        .contains(&("old-row".to_string(), "deleted".to_string())));
}
