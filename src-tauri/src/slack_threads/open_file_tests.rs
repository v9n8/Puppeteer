//! Opening a Slack file by record id: the row lookup behind `open_slack_file`.
//! Uses the test env of `tests.rs`.

use super::*;

#[tokio::test]
async fn file_by_id_finds_the_row_and_its_target() {
    let env = Env::new("open-file").await;
    env.seed_thread();
    legacy_row(&env, "leg-1", Some(LINK), Some(CH), "2026-10-02").await;

    let f = store::file_by_id(&env.db, &env.app_data, "att-leg-1")
        .await
        .unwrap()
        .expect("the legacy file row");
    assert_eq!(f.name, "old.png");
    assert_eq!(
        open_file::open_target(&env.app_data, &f).unwrap(),
        env.app_data.join("slack-threads/leg-1/files/old.png")
    );

    assert!(store::file_by_id(&env.db, &env.app_data, "nope").await.unwrap().is_none());
}
