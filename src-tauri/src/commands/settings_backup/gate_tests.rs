use super::super::tests::test_db;
use super::super::{import_settings, FORMAT, VERSION};
use super::*;

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn bundle(settings: BTreeMap<String, String>) -> Bundle {
    serde_json::from_value(serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "exported_at": "now",
        "settings": settings,
    }))
    .unwrap()
}

async fn set(db: &Db, key: &str, value: &str) {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .unwrap();
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

/// What the import does to `settings`: the consent step, then the settings import.
async fn import(db: &Db, settings: &[(&str, &str)], remote: bool, ticked: &[&str]) -> (ImportReport, Vec<String>) {
    let mut bundle = bundle(map(settings));
    let ticked: Vec<String> = ticked.iter().map(|s| s.to_string()).collect();
    let skipped = hold_back(db, &mut bundle.settings, remote, &ticked).await;
    let mut report = ImportReport::default();
    import_settings(db, &bundle, remote, &mut report).await;
    (report, skipped)
}

fn ids(offered: Vec<(String, String)>) -> Vec<String> {
    offered.into_iter().map(|(id, _)| id).collect()
}

#[tokio::test]
async fn offered_lists_gated_features_on_in_the_backup_and_off_here() {
    let db = test_db().await;
    let settings = map(&[
        ("feature.orchestration.schedules", "true"),
        ("inbox_api_enabled", "true"),
        ("feature.library.skills_global", "false"),
        ("feature.productivity.calendar", "true"),
    ]);
    assert_eq!(ids(offered(&db, &settings).await), ["orchestration.schedules", "integrations.inbox_api"]);

    // Already on here: nothing to confirm.
    set(&db, "feature.orchestration.schedules", "true").await;
    assert_eq!(ids(offered(&db, &settings).await), ["integrations.inbox_api"]);

    // An old backup without feature keys offers nothing.
    assert!(offered(&db, &map(&[("theme", "dark")])).await.is_empty());
}

#[tokio::test]
async fn an_import_without_ticks_skips_gated_keys_and_counts_them() {
    let db = test_db().await;
    let (report, skipped) = import(
        &db,
        &[
            ("feature.orchestration.schedules", "true"),
            ("feature.orchestration.dev_servers", "true"),
            ("feature.productivity.calendar", "true"),
        ],
        false,
        &[],
    )
    .await;
    assert_eq!(skipped, ["orchestration.schedules", "orchestration.dev_servers"]);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(setting(&db, "feature.orchestration.schedules").await, None);
    assert_eq!(setting(&db, "feature.orchestration.dev_servers").await, None);
    // Not gated: written as before.
    assert_eq!(setting(&db, "feature.productivity.calendar").await.as_deref(), Some("true"));
}

#[tokio::test]
async fn a_ticked_feature_is_written_and_turns_on() {
    let db = test_db().await;
    let before = crate::features::commands::load(&db).await.unwrap();
    let (_, skipped) = import(
        &db,
        &[("feature.orchestration.schedules", "true"), ("feature.orchestration.dev_servers", "true")],
        false,
        &["orchestration.schedules"],
    )
    .await;
    assert_eq!(skipped, ["orchestration.dev_servers"]);
    assert_eq!(setting(&db, "feature.orchestration.schedules").await.as_deref(), Some("true"));
    // The state `apply_bundle` compares to start the feature's services.
    let after = crate::features::commands::load(&db).await.unwrap();
    assert_ne!(before, after);
    let effective = |tree: &[crate::features::ModuleState]| {
        tree.iter().flat_map(|m| &m.props).find(|p| p.id == "orchestration.schedules").unwrap().effective
    };
    assert!(!effective(&before) && effective(&after));
}

#[tokio::test]
async fn the_legacy_inbox_key_is_gated_by_its_checkbox() {
    let db = test_db().await;
    let (_, skipped) = import(&db, &[("inbox_api_enabled", "true")], false, &[]).await;
    assert_eq!(skipped, ["integrations.inbox_api"]);
    assert_eq!(setting(&db, "inbox_api_enabled").await, None);

    let (_, skipped) = import(&db, &[("inbox_api_enabled", "true")], false, &["integrations.inbox_api"]).await;
    assert!(skipped.is_empty());
    assert_eq!(setting(&db, "inbox_api_enabled").await.as_deref(), Some("true"));
}

#[tokio::test]
async fn a_module_key_on_still_gates_its_props() {
    let db = test_db().await;
    let (_, skipped) =
        import(&db, &[("feature.orchestration", "true"), ("feature.orchestration.schedules", "true")], false, &[]).await;
    assert_eq!(skipped, ["orchestration.schedules"]);
    assert_eq!(setting(&db, "feature.orchestration").await.as_deref(), Some("true"));
    assert_eq!(setting(&db, "feature.orchestration.schedules").await, None);
}

#[tokio::test]
async fn turning_a_gated_feature_off_needs_no_tick() {
    let db = test_db().await;
    set(&db, "feature.orchestration.schedules", "true").await;
    let (_, skipped) = import(&db, &[("feature.orchestration.schedules", "false")], false, &[]).await;
    assert!(skipped.is_empty());
    assert_eq!(setting(&db, "feature.orchestration.schedules").await.as_deref(), Some("false"));
}

#[tokio::test]
async fn a_remote_import_refuses_feature_keys_even_when_ticked() {
    let db = test_db().await;
    let (report, skipped) =
        import(&db, &[("feature.orchestration.schedules", "true")], true, &["orchestration.schedules"]).await;
    // The settings import's own refusal applies, with its warning.
    assert!(skipped.is_empty());
    assert_eq!(setting(&db, "feature.orchestration.schedules").await, None);
    assert_eq!(report.warnings, ["Settings only changeable on this machine were skipped: feature.orchestration.schedules"]);
}

#[tokio::test]
async fn the_report_carries_the_accounts_to_sign_in_in_camel_case() {
    let db = test_db().await;
    sqlx::query(
        "INSERT INTO codex_accounts (id, label, home_dir, status, is_default, created_at) \
         VALUES ('x-1', 'Work', '/h/x-1', 'unknown', 0, 'now')",
    )
    .execute(&db)
    .await
    .unwrap();
    let labels: accounts::Labels = accounts::Labels::of(&serde_json::from_value(serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "exported_at": "now",
        "codex_accounts": [{ "id": "x-1", "label": "Work" }],
    }))
    .unwrap());
    let needs_sign_in = accounts::needs_sign_in(&db, &labels, Path::new("/no-azure"), &mut Vec::new()).await;
    let report = Report { report: ImportReport::default(), skipped_features: vec![], needs_sign_in };
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["skippedFeatures"], serde_json::json!([]));
    assert_eq!(json["needsSignIn"], serde_json::json!([{ "kind": "codex", "id": "x-1", "label": "Work" }]));
}
