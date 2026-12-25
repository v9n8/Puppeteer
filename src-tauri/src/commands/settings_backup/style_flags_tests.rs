//! Response styles in a backup and the Trash: an export leaves a trashed style out, an import
//! brings back the one with its id unless a live style has its name, and the import tells the
//! Trash screen when it brought something back.

use super::super::{
    collect_response_styles, collect_session_defaults, import_project_style, import_response_style,
    StyleRefEntry, Upsert,
};
use super::*;
use crate::commands::response_styles::{self as styles, tests::test_db};

async fn trashed(db: &Db, id: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM response_styles WHERE id = ? AND deleted_at IS NOT NULL",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .unwrap()
        > 0
}

#[tokio::test]
async fn an_export_leaves_out_a_trashed_style_and_a_default_naming_it() {
    let db = test_db().await;
    let team = styles::create(&db, Some("p1"), "Team", "", "x")
        .await
        .unwrap();
    styles::delete(&db, &team.id).await.unwrap();
    styles::delete(&db, "concise").await.unwrap();
    let names = collect_response_styles(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect::<Vec<_>>();
    assert_eq!(names, ["Explain for a junior", "Code review"]);

    // A project default left on a trashed style (the trash resets it; set by hand here).
    sqlx::query("UPDATE projects SET default_style = ? WHERE id = 'p1'")
        .bind(&team.id)
        .execute(&db)
        .await
        .unwrap();
    let defaults = collect_session_defaults(&db, "p1").await.unwrap();
    assert!(defaults.and_then(|d| d.style).is_none());
}

#[tokio::test]
async fn an_import_brings_back_the_trashed_style_with_its_id_unless_a_live_one_has_its_name() {
    let db = test_db().await;
    let entry = collect_response_styles(&db)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.id == "concise")
        .unwrap();
    styles::delete(&db, "concise").await.unwrap();
    assert_eq!(trashed_count(&db).await, 1);

    // A live style took its name: merged into that one, the sample stays in the Trash.
    let mine = styles::create(&db, None, "concise", "", "Mine")
        .await
        .unwrap();
    assert_eq!(
        import_response_style(&db, &entry).await.unwrap(),
        Upsert::Updated
    );
    assert!(trashed(&db, "concise").await);
    let body: String = sqlx::query_scalar("SELECT body FROM response_styles WHERE id = ?")
        .bind(&mine.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(body, entry.body);

    // No live one: the sample comes back, as the backup has it.
    styles::delete(&db, &mine.id).await.unwrap();
    assert_eq!(
        import_response_style(&db, &entry).await.unwrap(),
        Upsert::Updated
    );
    assert!(!trashed(&db, "concise").await);
    assert_eq!(
        trashed_count(&db).await,
        1,
        "only the user's style is left in the Trash"
    );
    assert_eq!(
        import_response_style(&db, &entry).await.unwrap(),
        Upsert::Unchanged
    );
}

#[tokio::test]
async fn a_project_default_does_not_land_on_a_trashed_style() {
    let db = test_db().await;
    let team = styles::create(&db, Some("p1"), "Team", "", "x")
        .await
        .unwrap();
    styles::delete(&db, &team.id).await.unwrap();
    let by_id = StyleRefEntry {
        key: team.id.clone(),
        name: None,
        project: true,
    };
    assert!(import_project_style(&db, "p1", &by_id).await.is_err());
    let by_name = StyleRefEntry {
        key: "elsewhere".into(),
        name: Some("Team".into()),
        project: true,
    };
    assert!(import_project_style(&db, "p1", &by_name).await.is_err());
}

#[test]
fn an_import_that_brings_a_style_or_flag_back_emits_trash_changed() {
    // A Windows checkout has CRLF line endings.
    let src = include_str!("../settings_backup.rs").replace("\r\n", "\n");
    let apply = &src[src.find("async fn apply_bundle(").unwrap()..];
    let apply = &apply[..apply.find("\n}\n").unwrap()];
    let before = apply
        .find("let trashed_styles_flags = style_flags::trashed_count(db).await;")
        .unwrap();
    let flags = apply
        .find("session_flags_backup::import(db, &bundle.session_flags")
        .unwrap();
    let styles = apply.find("import_response_style(db, entry)").unwrap();
    let project_styles = apply.find("import_project_style(db, id, style)").unwrap();
    let after = apply
        .find("if style_flags::trashed_count(db).await != trashed_styles_flags {\n        crate::commands::trash::emit_changed(app);")
        .unwrap();
    assert!(before < flags && flags < styles && styles < project_styles && project_styles < after);
}
