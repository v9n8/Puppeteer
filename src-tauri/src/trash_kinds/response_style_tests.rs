//! Response styles in the Trash: no read uses one, a restore brings it back
//! (unless a live style took its name), a purge deletes it, and "Restore
//! sample styles" brings back a trashed sample instead of adding a twin.

use super::*;
use crate::commands::response_styles::{self as styles, tests::test_db, ResponseStyle, DEFAULT_STYLE_KEY};
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};

fn names(list: &[ResponseStyle]) -> Vec<&str> {
    list.iter().map(|s| s.name.as_str()).collect()
}

async fn rows(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

/// The global default style and project `p1`'s.
async fn defaults(db: &Db) -> (String, Option<String>) {
    let global: String =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'default_style'")
            .fetch_one(db)
            .await
            .unwrap();
    let project: Option<String> =
        sqlx::query_scalar("SELECT default_style FROM projects WHERE id = 'p1'")
            .fetch_one(db)
            .await
            .unwrap();
    (global, project)
}

#[tokio::test]
async fn a_trashed_style_is_not_listed_nor_resolved_and_comes_back() {
    let db = test_db().await;
    let team = styles::create(&db, Some("p1"), "Team", "", "TEAM TEXT")
        .await
        .unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('default_style', 'concise')")
        .execute(&db)
        .await
        .unwrap();
    assert!(trash(&db, &team.id).await.unwrap());
    assert!(!trash(&db, &team.id).await.unwrap(), "already in the Trash");
    assert!(!trash(&db, "missing").await.unwrap());
    assert!(
        trash(&db, DEFAULT_STYLE_KEY).await.is_err(),
        "\"No style\" is not a row"
    );

    assert!(!names(&styles::list(&db, Some("p1")).await.unwrap()).contains(&"Team"));
    // A session that ran with it falls back to the global default; no edit reaches it.
    let resolved = styles::resolve_run_style(&db, "p1", None, Some(&team.id))
        .await
        .unwrap();
    assert_eq!(resolved.key, "concise");
    assert!(!styles::usable(&db, "p1", &team.id).await);
    assert!(styles::update(&db, &team.id, "Team", "", "x")
        .await
        .is_err());
    // Already in the Trash (another window trashed it): an error, so the caller
    // shows no "moved to the Trash" toast whose Undo restores someone else's delete.
    assert_eq!(
        styles::delete(&db, &team.id).await.unwrap_err(),
        "Response style not found"
    );
    assert_eq!(
        styles::delete(&db, "missing").await.unwrap_err(),
        "Response style not found"
    );

    let listed = list_trash_items_inner(&db).await.unwrap();
    assert_eq!(listed.len(), 1);
    let item = &listed[0];
    assert_eq!(
        (item.kind, item.id.as_str(), item.name.as_str()),
        (TrashKind::ResponseStyle, team.id.as_str(), "Team")
    );
    assert_eq!(
        (
            item.project_id.as_deref(),
            item.project_name.as_deref(),
            item.detail.as_deref()
        ),
        (Some("p1"), Some("a"), None)
    );
    chrono::DateTime::parse_from_rfc3339(&item.deleted_at).unwrap();

    restore_item_inner(&db, TrashKind::ResponseStyle, &team.id)
        .await
        .unwrap();
    assert!(names(&styles::list(&db, Some("p1")).await.unwrap()).contains(&"Team"));
    let resolved = styles::resolve_run_style(&db, "p1", None, Some(&team.id))
        .await
        .unwrap();
    assert_eq!(resolved.key, team.id);
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
    assert_eq!(
        restore(&db, &team.id).await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
}

#[tokio::test]
async fn trashing_a_default_resets_it_and_a_restore_does_not_bring_it_back() {
    let db = test_db().await;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('default_style', 'concise')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE projects SET default_style = 'concise' WHERE id = 'p1'")
        .execute(&db)
        .await
        .unwrap();
    // Cleared (CG-06): the project follows the global default, now empty.
    let reset = (String::new(), None);

    assert!(trash(&db, "concise").await.unwrap());
    assert_eq!(defaults(&db).await, reset);
    restore(&db, "concise").await.unwrap();
    assert_eq!(defaults(&db).await, reset);
}

#[tokio::test]
async fn a_name_held_only_in_the_trash_is_free_and_blocks_its_restore() {
    let db = test_db().await;
    let old = styles::create(&db, None, "Bob's", "", "a").await.unwrap();
    styles::delete(&db, &old.id).await.unwrap();
    // Create and rename onto a name only the Trash holds.
    let new = styles::create(&db, None, "bob's", "", "b").await.unwrap();
    let other = styles::create(&db, None, "Other", "", "c").await.unwrap();
    styles::delete(&db, &other.id).await.unwrap();
    styles::update(&db, &new.id, "OTHER", "", "b")
        .await
        .unwrap();
    styles::update(&db, &new.id, "bob's", "", "b")
        .await
        .unwrap();

    let err = restore(&db, &old.id).await.unwrap_err();
    assert!(err.starts_with("trash_name_taken: 'Bob's' "), "{err}");
    assert_eq!(
        list_trash_items_inner(&db).await.unwrap().len(),
        2,
        "nothing changed"
    );
    // The same name in a project does not block a global style.
    styles::create(&db, Some("p1"), "Other", "", "d")
        .await
        .unwrap();
    restore(&db, &other.id).await.unwrap();
    // Once the live one is in the Trash too, the old one comes back.
    styles::delete(&db, &new.id).await.unwrap();
    restore(&db, &old.id).await.unwrap();
}

#[tokio::test]
async fn purge_deletes_only_a_trashed_style() {
    let db = test_db().await;
    let app_data = std::env::temp_dir();
    let style = styles::create(&db, None, "Short", "", "a").await.unwrap();
    assert_eq!(
        purge(&db, &app_data, &style.id).await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
    assert!(names(&styles::list(&db, None).await.unwrap()).contains(&"Short"));

    assert!(trash(&db, &style.id).await.unwrap());
    let outcome = purge_item_inner(&db, &app_data, TrashKind::ResponseStyle, &style.id)
        .await
        .unwrap();
    assert_eq!(outcome, PurgeOutcome::default());
    let left = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM response_styles WHERE id = ?")
        .bind(&style.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn restore_samples_revives_a_trashed_sample_and_reseeds_a_purged_one() {
    let db = test_db().await;
    let app_data = std::env::temp_dir();
    styles::update(&db, "concise", "Mine", "", "Edited.")
        .await
        .unwrap();
    assert!(trash(&db, "concise").await.unwrap());
    assert!(trash(&db, "code_review").await.unwrap());
    purge(&db, &app_data, "code_review").await.unwrap();

    let restored = styles::restore_builtins(&db).await.unwrap();
    let got = restored
        .iter()
        .map(|s| (s.id.as_str(), s.name.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(got, [("concise", "Mine"), ("code_review", "Code review")]);
    assert_eq!(restored[0].body, "Edited.", "back as it was");
    assert_eq!(
        restored[1].body,
        styles::builtin("code_review").unwrap().body
    );
    assert_eq!(
        rows(&db, "SELECT COUNT(*) FROM response_styles").await,
        3,
        "no twin row"
    );
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
    assert!(styles::restore_builtins(&db).await.unwrap().is_empty());
}
