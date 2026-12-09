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
