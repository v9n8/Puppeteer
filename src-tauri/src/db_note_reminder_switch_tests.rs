//! Migration `0074_note_reminder_switch_to_lead.sql`: the retired "Note deadline reminders"
//! switch becomes the reminder lead `off` when it was off, and its row goes in every case.

use crate::commands::note_reminders::{LEAD_OFF, LEAD_SETTING};
use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

const FILE: &str = "0074_note_reminder_switch_to_lead.sql";
const SWITCH: &str = "feature.productivity.note_reminders";

/// Run the migrations whose file names pass `keep` from a copy of the folder.
async fn migrate(pool: &super::Db, keep: impl Fn(&str) -> bool) {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if keep(&name) {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(pool).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// All settings rows, sorted by key.
async fn settings(db: &super::Db) -> Vec<(String, String)> {
    sqlx::query_as("SELECT key, value FROM settings ORDER BY key").fetch_all(db).await.unwrap()
}

/// A database right before the migration holding `rows`, then migrated through it only (a later
/// migration must not decide what this one is tested for). Returns the rows before and after.
async fn upgraded(rows: &[(&str, &str)]) -> (Vec<(String, String)>, super::Db) {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    migrate(&pool, |name| name < FILE).await;
    for (key, value) in rows {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(key)
            .bind(value)
            .execute(&pool)
            .await
            .unwrap();
    }
    let before = settings(&pool).await;
    migrate(&pool, |name| name <= FILE).await;
    (before, pool)
}

async fn setting(db: &super::Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

#[tokio::test]
async fn a_switch_that_was_off_turns_the_lead_off() {
    for off in ["false", " false ", "false\n", "\tfalse\r\n"] {
        let (_, db) = upgraded(&[(SWITCH, off), (LEAD_SETTING, "60")]).await;
        assert_eq!(setting(&db, LEAD_SETTING).await.as_deref(), Some(LEAD_OFF), "{off:?}");
        assert_eq!(setting(&db, SWITCH).await, None, "{off:?}");
    }
}

#[tokio::test]
async fn a_switch_that_was_off_adds_the_lead_when_none_was_saved() {
    let (_, db) = upgraded(&[(SWITCH, "false")]).await;
    assert_eq!(setting(&db, LEAD_SETTING).await.as_deref(), Some(LEAD_OFF));
    assert_eq!(setting(&db, SWITCH).await, None);
}

#[tokio::test]
async fn a_switch_that_was_on_keeps_the_lead_and_goes() {
    for on in ["true", "0", "FALSE", ""] {
        let (_, db) = upgraded(&[(SWITCH, on), (LEAD_SETTING, "60")]).await;
        assert_eq!(setting(&db, LEAD_SETTING).await.as_deref(), Some("60"), "{on:?}");
        assert_eq!(setting(&db, SWITCH).await, None, "{on:?}");
    }
}

#[tokio::test]
async fn without_the_switch_the_settings_are_unchanged() {
    let (before, db) = upgraded(&[("theme", "dark"), (LEAD_SETTING, "30")]).await;
    assert_eq!(settings(&db).await, before);
    let (before, db) = upgraded(&[]).await;
    assert_eq!(settings(&db).await, before);
}
