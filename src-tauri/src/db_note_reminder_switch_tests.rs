//! Migration `0074_note_reminder_switch_to_lead.sql`: the retired "Note deadline reminders"
//! switch becomes the reminder lead `off` when it was off, and its row goes in every case.

use crate::commands::note_reminders::{LEAD_OFF, LEAD_SETTING};
use crate::db::test_support::{db_before, migrate_where};

const FILE: &str = "0074_note_reminder_switch_to_lead.sql";
const SWITCH: &str = "feature.productivity.note_reminders";

/// All settings rows, sorted by key.
async fn settings(db: &super::Db) -> Vec<(String, String)> {
    sqlx::query_as("SELECT key, value FROM settings ORDER BY key").fetch_all(db).await.unwrap()
}

/// A database right before the migration holding `rows`, then migrated through it only (a later
/// migration must not decide what this one is tested for). Returns the rows before and after.
async fn upgraded(rows: &[(&str, &str)]) -> (Vec<(String, String)>, super::Db) {
    let pool = db_before(FILE).await;
    for (key, value) in rows {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(key)
            .bind(value)
            .execute(&pool)
            .await
            .unwrap();
    }
    let before = settings(&pool).await;
    migrate_where(&pool, |name| name <= FILE).await;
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
