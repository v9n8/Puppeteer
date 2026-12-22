//! "Pause notifications" (tray and Settings › Notifications): OS banners are dropped
//! until a deadline. Permission / question banners are never paused: a run is blocked
//! on the user. The decision is plain code with no `#[cfg]`, checked once at the top of
//! `show_notification` before any OS branch, so macOS, Windows and Linux share it and
//! the tests run on every OS.
//!
//! The deadline is a per-machine setting: not in a settings backup and not a remote
//! action, so neither a restored backup nor the phone can silence this desktop.

use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, NaiveTime, TimeZone};
use tauri::{AppHandle, Emitter, State};

use crate::db::Db;

/// Settings key holding the pause deadline (Unix ms; empty / absent = not paused).
pub const PAUSED_UNTIL_KEY: &str = "notifications_paused_until";

/// In-memory copy of [`PAUSED_UNTIL_KEY`], read on every banner: the notifiers are sync
/// and have no DB handle. Loaded at startup by [`load`], kept current by [`apply`].
static PAUSED_UNTIL_MS: AtomicI64 = AtomicI64::new(0);

const HOUR_MS: i64 = 60 * 60 * 1000;
/// "Until 8:00 tomorrow" resumes at this local hour.
const MORNING_HOUR: u32 = 8;

/// Whether a kind of banner may be paused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PausePolicy {
    Pausable,
    /// Permission requests and session questions: the run waits for the user.
    NeverPaused,
}

/// A stored deadline: anything but a positive integer means "not paused".
fn parse_until(raw: &str) -> i64 {
    raw.trim().parse::<i64>().ok().filter(|v| *v > 0).unwrap_or(0)
}

/// True while `until` (Unix ms, 0 = none) is still ahead of `now`; at the deadline
/// banners are back.
fn paused_at(until: i64, now: i64) -> bool {
    until > now
}

/// Whether a banner of `policy` is dropped at `now`.
pub(crate) fn suppressed_at(policy: PausePolicy, until: i64, now: i64) -> bool {
    policy == PausePolicy::Pausable && paused_at(until, now)
}

/// [`suppressed_at`] against the stored deadline and the clock.
pub(crate) fn suppressed(policy: PausePolicy) -> bool {
    suppressed_at(policy, PAUSED_UNTIL_MS.load(Ordering::Relaxed), now_ms())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The deadline a preset sets, from `now` in the machine's time zone: `1h`, `3h`,
/// `morning` (the next 08:00 strictly after now: today's before 08:00, else
/// tomorrow's), or `off` (0 = resume).
fn until_for<Tz: TimeZone>(preset: &str, now: &DateTime<Tz>) -> Result<i64, String> {
    let now_ms = now.timestamp_millis();
    match preset {
        "off" => Ok(0),
        "1h" => Ok(now_ms + HOUR_MS),
        "3h" => Ok(now_ms + 3 * HOUR_MS),
        // No 08:00 that day (a time-zone change skipping it): a day from now.
        "morning" => Ok(next_morning(now).unwrap_or(now_ms + 24 * HOUR_MS)),
        other => Err(format!("unknown notification pause preset: {other}")),
    }
}

fn next_morning<Tz: TimeZone>(now: &DateTime<Tz>) -> Option<i64> {
    let local = now.naive_local();
    let morning = NaiveTime::from_hms_opt(MORNING_HOUR, 0, 0)?;
    let day = if local.time() < morning {
        local.date()
    } else {
        local.date().succ_opt()?
    };
    now.timezone()
        .from_local_datetime(&day.and_time(morning))
        .earliest()
        .map(|at| at.timestamp_millis())
}

/// `update_setting` refuses the deadline: a raw write would skip the in-memory copy,
/// so banners would follow one deadline until a restart and another after it.
pub(crate) fn refuse_raw_write(key: &str) -> Result<(), String> {
    if key == PAUSED_UNTIL_KEY {
        return Err(format!("{PAUSED_UNTIL_KEY} is set with set_notifications_pause"));
    }
    Ok(())
}

/// Read the stored deadline into memory (app setup), so a restart keeps the pause.
pub async fn load(db: &Db) {
    let stored: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(PAUSED_UNTIL_KEY)
        .fetch_optional(db)
        .await
        .inspect_err(|e| tracing::warn!(event = "notification_pause_load_failed", error = %e))
        .ok()
        .flatten();
    PAUSED_UNTIL_MS.store(stored.as_deref().map(parse_until).unwrap_or(0), Ordering::Relaxed);
}

/// Pause (or resume, `off`) by preset: store the deadline, update the in-memory copy
/// and tell every window. Returns the deadline (0 = not paused).
pub(crate) async fn apply(app: &AppHandle, db: &Db, preset: &str) -> Result<i64, String> {
    let until = until_for(preset, &chrono::Local::now())?;
    let value = if until > 0 { until.to_string() } else { String::new() };
    crate::commands::settings::set_setting(db, PAUSED_UNTIL_KEY, &value).await?;
    PAUSED_UNTIL_MS.store(until, Ordering::Relaxed);
    if let Err(e) = app.emit("settings:changed", serde_json::json!({ "keys": [PAUSED_UNTIL_KEY] })) {
        tracing::warn!(event = "notification_pause_emit_failed", error = %e);
    }
    Ok(until)
}

/// The active pause deadline (Unix ms), or 0 when banners are not paused.
#[tauri::command]
pub fn get_notifications_paused_until() -> i64 {
    let until = PAUSED_UNTIL_MS.load(Ordering::Relaxed);
    if paused_at(until, now_ms()) {
        until
    } else {
        0
    }
}

/// Pause banners by preset (`1h`, `3h`, `morning`) or resume them (`off`). The time is
/// worked out here so the tray (no webview) and Settings always agree.
#[tauri::command]
pub async fn set_notifications_pause(
    app: AppHandle,
    db: State<'_, Db>,
    preset: String,
) -> Result<i64, String> {
    apply(&app, db.inner(), &preset).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(rfc3339: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(rfc3339).unwrap()
    }

    #[test]
    fn pause_ends_exactly_at_the_deadline() {
        assert!(paused_at(1_000, 999));
        assert!(!paused_at(1_000, 1_000));
        assert!(!paused_at(1_000, 1_001));
        assert!(!paused_at(0, 1));
    }

    #[test]
    fn broken_values_mean_not_paused() {
        for raw in ["", "   ", "abc", "-5", "0", "1.5", "12abc"] {
            assert_eq!(parse_until(raw), 0, "{raw:?}");
        }
        assert_eq!(parse_until(" 1700000000000 "), 1_700_000_000_000);
    }

    #[test]
    fn never_paused_ignores_an_active_pause() {
        assert!(suppressed_at(PausePolicy::Pausable, 2_000, 1_000));
        assert!(!suppressed_at(PausePolicy::NeverPaused, 2_000, 1_000));
        assert!(!suppressed_at(PausePolicy::Pausable, 2_000, 2_000));
    }

    #[test]
    fn morning_is_the_next_8am_local() {
        let cases = [
            ("2026-12-22T07:59:00+07:00", "2026-12-22T08:00:00+07:00"),
            ("2026-12-22T08:00:00+07:00", "2026-12-23T08:00:00+07:00"),
            ("2026-12-22T23:30:00+07:00", "2026-12-23T08:00:00+07:00"),
            ("2026-12-31T09:00:00+07:00", "2027-01-01T08:00:00+07:00"),
        ];
        for (now, expected) in cases {
            assert_eq!(
                until_for("morning", &at(now)),
                Ok(at(expected).timestamp_millis()),
                "{now}"
            );
        }
    }

    #[test]
    fn hour_presets_add_whole_hours() {
        let now = at("2026-12-22T10:15:00+07:00");
        let ms = now.timestamp_millis();
        assert_eq!(until_for("1h", &now), Ok(ms + 3_600_000));
        assert_eq!(until_for("3h", &now), Ok(ms + 3 * 3_600_000));
    }

    #[test]
    fn unknown_preset_is_rejected_and_off_clears() {
        let now = at("2026-12-22T10:15:00+07:00");
        assert_eq!(until_for("off", &now), Ok(0));
        for preset in ["", "2h", "1H", "forever", "1700000000000"] {
            assert!(until_for(preset, &now).is_err(), "{preset:?}");
        }
    }

    #[test]
    fn pause_deadline_stays_on_this_machine() {
        assert!(!crate::commands::settings::is_portable_setting(PAUSED_UNTIL_KEY));
    }

    #[test]
    fn raw_setting_writes_cannot_touch_the_deadline() {
        assert!(refuse_raw_write(PAUSED_UNTIL_KEY).is_err());
        assert_eq!(refuse_raw_write("desktop_notify"), Ok(()));
        // `update_setting` checks it before it writes anything.
        let src = include_str!("../settings.rs");
        let body = &src[src.find("pub async fn update_setting(").unwrap()..];
        let guard = body.find("pause::refuse_raw_write(&key)?").expect("update_setting calls the guard");
        assert!(guard < body.find("set_setting(").unwrap());
    }

    /// Every `.rs` file under `dir`, with its text.
    fn rust_sources(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push((path.clone(), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }

    #[test]
    fn pause_is_not_a_remote_action() {
        use crate::remote::command::{is_allowed_action, ALLOW_LIST};
        // The phone's command gate refuses both commands.
        for command in ["set_notifications_pause", "get_notifications_paused_until"] {
            assert!(!is_allowed_action(command), "{command}");
        }
        // No generic setting writer the phone could aim at the key.
        assert!(!ALLOW_LIST.iter().any(|a| a.contains("setting")), "{ALLOW_LIST:?}");
        // And no remote code writes the key or calls the pause by name.
        let mut sources = Vec::new();
        rust_sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/remote"), &mut sources);
        assert!(!sources.is_empty());
        for (path, text) in sources {
            for name in [PAUSED_UNTIL_KEY, "PAUSED_UNTIL_KEY", "notifications::pause"] {
                assert!(!text.contains(name), "{} names {name}", path.display());
            }
        }
    }
}
