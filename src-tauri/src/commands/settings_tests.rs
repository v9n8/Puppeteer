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
fn week_start_is_portable() {
    assert!(is_portable_setting("week_start"));
}

#[tokio::test]
async fn pr_inbox_poll_minutes_is_five_until_it_is_set() {
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_poll_minutes, "5");
    set_setting(&db, crate::pr_inbox::POLL_MINUTES_KEY, "0").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_poll_minutes, "0");
}

/// The poll period follows a backup; the seen sets (review list, My PRs) are this machine's state.
#[test]
fn pr_inbox_poll_minutes_is_portable_but_not_the_seen_set() {
    assert!(is_portable_setting(crate::pr_inbox::POLL_MINUTES_KEY));
    assert!(!is_portable_setting(crate::pr_inbox::SEEN_KEY));
    assert!(!is_portable_setting(crate::pr_inbox::MY_PRS_SEEN_KEY));
}

/// The re-review prompt choice and text follow a backup (DV-61).
#[tokio::test]
async fn pr_inbox_rereview_prompt_is_default_until_set_and_portable() {
    use crate::pr_inbox::rereview::{REREVIEW_PROMPT_KEY, REREVIEW_PROMPT_MODE_KEY};
    let db = db().await;
    let settings = read_settings(&db).await.unwrap();
    assert_eq!((settings.pr_inbox_rereview_prompt_mode.as_str(), settings.pr_inbox_rereview_prompt.as_str()), ("default", ""));
    set_setting(&db, REREVIEW_PROMPT_MODE_KEY, "custom").await.unwrap();
    set_setting(&db, REREVIEW_PROMPT_KEY, "Again").await.unwrap();
    let settings = read_settings(&db).await.unwrap();
    assert_eq!((settings.pr_inbox_rereview_prompt_mode.as_str(), settings.pr_inbox_rereview_prompt.as_str()), ("custom", "Again"));
    assert!(is_portable_setting(REREVIEW_PROMPT_MODE_KEY));
    assert!(is_portable_setting(REREVIEW_PROMPT_KEY));
}

/// Auto-Done is off until switched on, and follows a backup (TU-12).
#[tokio::test]
async fn pr_inbox_auto_done_is_off_until_set_and_portable() {
    use crate::pr_inbox::auto_done::AUTO_DONE_KEY;
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_auto_done, "false");
    set_setting(&db, AUTO_DONE_KEY, "true").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().pr_inbox_auto_done, "true");
    assert!(is_portable_setting(AUTO_DONE_KEY));
}

/// The shown calendars name account ids, which a backup import may change: machine state.
#[tokio::test]
async fn calendar_shown_calendars_is_empty_until_set_and_not_portable() {
    use crate::commands::gcalendar::SHOWN_CALENDARS_KEY;
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().calendar_shown_calendars, "");
    set_setting(&db, SHOWN_CALENDARS_KEY, r#"["a|work"]"#).await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().calendar_shown_calendars, r#"["a|work"]"#);
    assert!(!is_portable_setting(SHOWN_CALENDARS_KEY));
}

/// Declined events are hidden until switched off, and the choice follows a backup.
#[tokio::test]
async fn calendar_hide_declined_is_on_until_set_and_portable() {
    use crate::commands::gcalendar::rsvp::HIDE_DECLINED_KEY;
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().calendar_hide_declined, "1");
    set_setting(&db, HIDE_DECLINED_KEY, "0").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().calendar_hide_declined, "0");
    assert!(is_portable_setting(HIDE_DECLINED_KEY));
}

/// Calendar reminder choices: "" until set (the frontend reads that as on / 10 / on and can
/// still move the old per-window values in), and they follow a backup.
#[tokio::test]
async fn calendar_reminder_keys_are_empty_until_set_and_portable() {
    let db = db().await;
    let s = read_settings(&db).await.unwrap();
    assert_eq!(
        (s.calendar_reminder_enabled.as_str(), s.calendar_reminder_lead_minutes.as_str(), s.calendar_remind_all_day.as_str()),
        ("", "", "")
    );
    set_setting(&db, "calendar.reminder_enabled", "0").await.unwrap();
    set_setting(&db, "calendar.reminder_lead_minutes", "30").await.unwrap();
    set_setting(&db, "calendar.remind_all_day", "0").await.unwrap();
    let s = read_settings(&db).await.unwrap();
    assert_eq!(
        (s.calendar_reminder_enabled.as_str(), s.calendar_reminder_lead_minutes.as_str(), s.calendar_remind_all_day.as_str()),
        ("0", "30", "0")
    );
    for key in ["calendar.reminder_enabled", "calendar.reminder_lead_minutes", "calendar.remind_all_day"] {
        assert!(is_portable_setting(key), "{key}");
    }
}

/// Whether this machine refused the last calendar reminder is its own state, not a choice.
#[tokio::test]
async fn calendar_reminder_blocked_is_machine_state() {
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().calendar_reminder_blocked, "");
    set_setting(&db, "calendar.reminder_blocked", "1").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().calendar_reminder_blocked, "1");
    assert!(!is_portable_setting("calendar.reminder_blocked"));
}

/// The last calendar names an account id, which a backup import may change: machine state.
#[tokio::test]
async fn calendar_last_calendar_is_empty_until_set_and_not_portable() {
    let db = db().await;
    assert_eq!(read_settings(&db).await.unwrap().calendar_last_calendar, "");
    set_setting(&db, "calendar.last_calendar", "a|work").await.unwrap();
    assert_eq!(read_settings(&db).await.unwrap().calendar_last_calendar, "a|work");
    assert!(!is_portable_setting("calendar.last_calendar"));
}

#[tokio::test]
async fn get_setting_reads_a_key_and_is_none_when_it_is_missing() {
    let db = db().await;
    set_setting(&db, "week_start", "sunday").await.unwrap();
    assert_eq!(get_setting(&db, "week_start").await.as_deref(), Some("sunday"));
    assert_eq!(get_setting(&db, "no_such_key").await, None);
    assert_eq!(try_get_setting(&db, "week_start").await, Ok(Some("sunday".to_string())));
    assert_eq!(try_get_setting(&db, "no_such_key").await, Ok(None));
}

/// A closed pool is unset for `get_setting` but logged; `try_get_setting` keeps the error.
#[tokio::test]
async fn get_setting_logs_a_failed_read_and_try_get_setting_returns_it() {
    let db = db().await;
    set_setting(&db, "week_start", "sunday").await.unwrap();
    db.close().await;
    let (lines, _guard) = crate::log_capture::at(tracing::Level::WARN).with_second_dispatcher().start();
    assert_eq!(get_setting(&db, "week_start").await, None);
    let text = lines.text();
    assert!(text.contains("setting_read_failed") && text.contains("week_start"), "{text}");
    assert!(!text.contains("sunday"), "{text}");
    assert!(try_get_setting(&db, "week_start").await.is_err());
}

/// A start, a schedule and the Conductor never get a padded or unknown engine.
#[tokio::test]
async fn the_default_engine_is_trimmed_and_unknown_means_claude() {
    let db = db().await;
    for (stored, want) in [("codex ", "codex"), (" claude", "claude"), ("gpt", "claude"), ("", "claude")] {
        set_setting(&db, "default_engine", stored).await.unwrap();
        assert_eq!(resolve_default_engine(&db).await, want, "{stored:?}");
        assert_eq!(default_engine_value(Some(stored)), want, "{stored:?}");
    }
    sqlx::query("DELETE FROM settings WHERE key = 'default_engine'").execute(&db).await.unwrap();
    assert_eq!(resolve_default_engine(&db).await, "claude");
    assert_eq!(default_engine_value(None), "claude");
}

/// The start reads the setting through the same rule.
#[test]
fn a_start_reads_the_default_engine_through_the_rule() {
    let start = include_str!("runs/start.rs");
    assert!(start.contains(r#""default_engine" => default_engine = crate::commands::settings::default_engine_value(Some(value.as_str())),"#));
}
