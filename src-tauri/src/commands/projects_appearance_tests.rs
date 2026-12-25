use super::*;

async fn db_with_project() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    db
}

async fn update(db: &Db, color: Option<&str>, icon: Option<&str>, hidden: Option<bool>) -> Result<Project, String> {
    update_project_inner(
        db,
        "p1",
        "shop",
        color.map(str::to_string),
        icon.map(str::to_string),
        hidden,
    )
    .await
}

#[tokio::test]
async fn a_new_project_has_the_default_look() {
    let db = db_with_project().await;
    let p = project_by_id(&db, "p1").await.unwrap();
    assert_eq!((p.color, p.icon, p.hidden), (None, None, false));
}

#[tokio::test]
async fn colour_icon_and_hidden_are_saved_and_listed() {
    let db = db_with_project().await;
    let p = update(&db, Some("info"), Some("rocket"), Some(true)).await.unwrap();
    assert_eq!((p.color.as_deref(), p.icon.as_deref(), p.hidden), (Some("info"), Some("rocket"), true));
    // Hidden is not deleted: the list still has it, with its look.
    let listed = list_projects_inner(&db).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].color.as_deref(), listed[0].icon.as_deref(), listed[0].hidden), (Some("info"), Some("rocket"), true));
}

#[tokio::test]
async fn leaving_a_field_out_keeps_it_and_an_empty_string_clears_it() {
    let db = db_with_project().await;
    update(&db, Some("success"), Some("bot"), Some(true)).await.unwrap();
    // A rename (no look fields) keeps the look.
    let p = update(&db, None, None, None).await.unwrap();
    assert_eq!((p.color.as_deref(), p.icon.as_deref(), p.hidden), (Some("success"), Some("bot"), true));
    let p = update(&db, Some(""), None, Some(false)).await.unwrap();
    assert_eq!((p.color.as_deref(), p.icon.as_deref(), p.hidden), (None, Some("bot"), false));
    let p = update(&db, None, Some(""), None).await.unwrap();
    assert_eq!(p.icon, None);
}

#[tokio::test]
async fn values_off_the_allow_lists_are_refused_and_nothing_is_written() {
    let db = db_with_project().await;
    update(&db, Some("info"), Some("rocket"), None).await.unwrap();
    for (color, icon) in [(Some("#ff0000"), None), (Some("red; background: url(x)"), None), (None, Some("folder-x")), (None, Some("🚀"))] {
        let err = update(&db, color, icon, Some(true)).await.unwrap_err();
        assert!(err.starts_with("invalid project"), "{err}");
    }
    let p = project_by_id(&db, "p1").await.unwrap();
    assert_eq!((p.color.as_deref(), p.icon.as_deref(), p.hidden), (Some("info"), Some("rocket"), false));
}
