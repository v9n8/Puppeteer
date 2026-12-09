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
fn week_start_is_portable_and_remote_may_set_it() {
    assert!(is_portable_setting("week_start"));
    assert!(crate::remote::guard::remote_may_set_setting("week_start"));
}

#[test]
fn a_remote_change_is_announced_as_the_windows_listen_for_it() {
    // The windows listen in TS; a renamed event or payload field there would silently stop the refresh.
    let ts = include_str!("../../../src/lib/settingsSync.ts");
    assert!(ts.contains(&format!("SETTINGS_CHANGED = '{SETTINGS_CHANGED}'")), "event name");
    assert!(ts.contains("keys: string[]"), "payload field");
    assert_eq!(settings_changed_payload("week_start"), serde_json::json!({ "keys": ["week_start"] }));
}
