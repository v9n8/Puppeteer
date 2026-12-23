use super::super::tests::test_db;
use super::super::{collect_settings, import_settings, read_bundle, ImportReport, FORMAT, VERSION};
use super::*;
use crate::db::Db;

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn upgraded(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut settings = map(pairs);
    upgrade(&mut settings);
    settings
}

#[test]
fn an_old_switch_that_was_off_becomes_the_lead_off() {
    let off = map(&[(LEAD_SETTING, LEAD_OFF)]);
    assert_eq!(upgraded(&[(NOTE_REMINDERS_SWITCH, "false"), (LEAD_SETTING, "60")]), off);
    assert_eq!(upgraded(&[(NOTE_REMINDERS_SWITCH, " false ")]), off);
    assert_eq!(upgraded(&[(NOTE_REMINDERS_SWITCH, "true"), (LEAD_SETTING, "60")]), map(&[(LEAD_SETTING, "60")]));
    let plain = [("theme", "dark"), (LEAD_SETTING, "30")];
    assert_eq!(upgraded(&plain), map(&plain));
}

/// Writes a backup file holding `settings` and reads it back as an import would.
fn bundle_file(settings: &BTreeMap<String, String>) -> super::super::Bundle {
    let path = std::env::temp_dir().join(format!("puppeteer-retired-{}.json", uuid::Uuid::new_v4()));
    let json = serde_json::json!({ "format": FORMAT, "version": VERSION, "exported_at": "now", "settings": settings });
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    let bundle = read_bundle(&path.to_string_lossy()).unwrap();
    let _ = std::fs::remove_file(&path);
    bundle
}

/// Imports a backup file holding `pairs` into a fresh database.
async fn imported(pairs: &[(&str, &str)]) -> Db {
    let db = test_db().await;
    import_settings(&db, &bundle_file(&map(pairs)), &mut ImportReport::default()).await;
    db
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

#[tokio::test]
async fn importing_an_old_backup_keeps_reminders_off() {
    let db = imported(&[(NOTE_REMINDERS_SWITCH, "false"), (LEAD_SETTING, "60")]).await;
    assert_eq!(setting(&db, LEAD_SETTING).await.as_deref(), Some(LEAD_OFF));
    assert_eq!(setting(&db, NOTE_REMINDERS_SWITCH).await, None);

    let db = imported(&[(NOTE_REMINDERS_SWITCH, "false")]).await;
    assert_eq!(setting(&db, LEAD_SETTING).await.as_deref(), Some(LEAD_OFF));
}

#[tokio::test]
async fn importing_an_old_backup_with_reminders_on_keeps_its_lead() {
    let db = imported(&[(NOTE_REMINDERS_SWITCH, "true"), (LEAD_SETTING, "60")]).await;
    assert_eq!(setting(&db, LEAD_SETTING).await.as_deref(), Some("60"));
    assert_eq!(setting(&db, NOTE_REMINDERS_SWITCH).await, None);
}

#[tokio::test]
async fn the_lead_off_travels_through_a_backup() {
    let source = test_db().await;
    crate::commands::settings::set_setting(&source, LEAD_SETTING, LEAD_OFF).await.unwrap();
    let exported = collect_settings(&source).await.unwrap();
    assert_eq!(exported.get(LEAD_SETTING).map(String::as_str), Some(LEAD_OFF));
    assert!(!exported.contains_key(NOTE_REMINDERS_SWITCH));

    let target = test_db().await;
    import_settings(&target, &bundle_file(&exported), &mut ImportReport::default()).await;
    assert_eq!(setting(&target, LEAD_SETTING).await.as_deref(), Some(LEAD_OFF));
}

/// `pr_inbox.guide_prompt` left the app with its feature: an old backup still
/// imports, the key is skipped and the rest is written.
#[tokio::test]
async fn importing_an_old_backup_skips_the_removed_guide_prompt() {
    let db = imported(&[("pr_inbox.guide_prompt", "Guide me"), ("pr_inbox.rereview_prompt", "Again")]).await;
    assert_eq!(setting(&db, "pr_inbox.guide_prompt").await, None);
    assert_eq!(setting(&db, "pr_inbox.rereview_prompt").await.as_deref(), Some("Again"));
}
