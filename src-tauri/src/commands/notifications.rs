//! Native permission notifications with working click-to-open handling.
//!
//! `tauri-plugin-notification`'s `onAction` never fires on desktop: its
//! `desktop.rs` calls `notify_rust::Notification::show()` and throws the handle
//! away, so no click event is ever emitted. We bypass that here and drive
//! `notify-rust` directly, keeping the handle so we can wait for the click and
//! emit an app event carrying the originating `projectId` / `runId`. The
//! frontend listens for that event and routes to the exact waiting run.
//!
//! Every banner ends in `show_notification`, which drops it while notifications
//! are paused (`pause`) unless it is a permission / question.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

pub(crate) mod pause;
mod platform;
mod waiting;

use pause::PausePolicy;

pub(crate) use waiting::withdraw_all;

/// Event emitted when the user clicks a permission or run-finished notification. The payload
/// tells the frontend which run to open. Serialized camelCase for JS.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NotificationClick {
    project_id: String,
    run_id: String,
}

/// Name of the event the frontend listens on.
pub const NOTIFICATION_CLICKED_EVENT: &str = "permission-notification-clicked";

/// Emitted when the user clicks a calendar-reminder notification. Payload tells
/// the frontend which event to open.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReminderClick {
    event_id: String,
}

/// Name of the event the frontend listens on for calendar reminders.
pub const CALENDAR_REMINDER_CLICKED_EVENT: &str = "calendar-reminder-clicked";

/// Emitted when the user clicks a "schedule did not start" notification: the
/// frontend opens the Schedules screen.
pub const SCHEDULE_FAILED_CLICKED_EVENT: &str = "schedule-failed-notification-clicked";

#[cfg(target_os = "macos")]
static SET_APP: std::sync::Once = std::sync::Once::new();

/// Show a native notification whose click (body or "Open" button) raises the
/// main window and then runs `on_click`. Returns immediately; the blocking
/// wait for the user's click runs on a dedicated OS thread. `label` only names
/// the notification in the failure log.
pub(crate) fn show_clickable(
    app: AppHandle,
    title: String,
    body: String,
    label: &'static str,
    on_click: impl FnOnce(&AppHandle) + Send + 'static,
) {
    show_notification(
        app,
        title,
        body,
        label,
        open_button_label(None),
        Some(DEFAULT_SOUND),
        PausePolicy::Pausable,
        on_click,
    );
}

/// [`show_clickable`] that waits until the OS accepted or refused the
/// notification: `Err` when `show()` failed (the click wait still runs on its
/// own thread after an `Ok`).
pub(crate) async fn show_clickable_checked(
    app: AppHandle,
    title: String,
    body: String,
    label: &'static str,
    on_click: impl FnOnce(&AppHandle) + Send + 'static,
) -> Result<(), String> {
    show_clickable_checked_labeled(app, title, body, label, None, on_click).await
}

/// [`show_clickable_checked`] with the macOS "Open" button translated by the
/// caller (`None` or blank = "Open").
pub(crate) async fn show_clickable_checked_labeled(
    app: AppHandle,
    title: String,
    body: String,
    label: &'static str,
    open_label: Option<String>,
    on_click: impl FnOnce(&AppHandle) + Send + 'static,
) -> Result<(), String> {
    let shown = show_notification(
        app,
        title,
        body,
        label,
        open_button_label(open_label),
        Some(DEFAULT_SOUND),
        PausePolicy::Pausable,
        on_click,
    );
    shown.await.unwrap_or_else(|_| Err("notification thread ended".into()))
}

/// macOS's own notification sound: everything except run notifications.
const DEFAULT_SOUND: &str = "default";

/// The macOS system sound (`/System/Library/Sounds/`) for a run notification's
/// sound kind, which the frontend picks: "needs_you" (a permission / question
/// waits) and "done" (finished, failed, stopped, may be stuck, schedule did not
/// start) sound different so the user can tell them apart by ear; "silent"
/// (the "Sound" switch is off) plays none. Anything else, a missing kind
/// included, keeps the default sound.
fn sound_for(kind: &str) -> Option<&'static str> {
    match kind {
        "needs_you" => Some("Glass"),
        "done" => Some("Ping"),
        "silent" => None,
        _ => Some(DEFAULT_SOUND),
    }
}

/// The macOS "Open" button's text: the frontend sends it translated; missing
/// or blank falls back to English.
fn open_button_label(label: Option<String>) -> String {
    label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "Open".to_string())
}

fn show_notification(
    app: AppHandle,
    title: String,
    body: String,
    label: &'static str,
    open_label: String,
    sound: Option<&'static str>,
    policy: PausePolicy,
    on_click: impl FnOnce(&AppHandle) + Send + 'static,
) -> tokio::sync::oneshot::Receiver<Result<(), String>> {
    let (shown_tx, shown_rx) = tokio::sync::oneshot::channel();
    // Before any OS branch, so the pause holds on every OS. Dropped on purpose, so
    // `Ok`: a caller must not log it as failed or retry it after the pause.
    if pause::suppressed(policy) {
        let _ = shown_tx.send(Ok(()));
        return shown_rx;
    }
    // macOS needs a bundle identifier to own the notification via
    // NSUserNotificationCenter. Dev builds aren't bundled, so we borrow
    // Terminal's identity exactly like tauri-plugin-notification does.
    #[cfg(target_os = "macos")]
    SET_APP.call_once(|| {
        let ident = if tauri::is_dev() {
            "com.apple.Terminal"
        } else {
            "io.github.v9n8.puppeteer"
        };
        let _ = notify_rust::set_application(ident);
    });

    // `wait_for_response` blocks until the user interacts AND, on macOS, requires
    // the main run loop (Tauri's event loop) to keep pumping to receive the
    // delegate callback — so it must run on a background thread, never the main one.
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification.summary(&title).body(&body);
        #[cfg(target_os = "macos")]
        {
            // No sound name = a silent notification.
            if let Some(name) = sound {
                notification.sound_name(name);
            }
        }
        // Without its "Windows PowerShell" fallback id the toast shows "Puppeteer";
        // Windows has no "Glass" / "Ping", so the sound is mapped.
        #[cfg(windows)]
        {
            if let Some(id) = windows_app_id(&app) {
                notification.app_id(id);
            }
            if let Some(name) = platform::windows_sound(sound) {
                notification.sound_name(name);
            }
        }
        // Freedesktop servers play their own sound; only the "Sound" switch being
        // off has to silence it.
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if sound.is_none() {
                notification.hint(notify_rust::Hint::SuppressSound(true));
            }
        }
        // Critical on macOS: NSUserNotificationCenter only *waits for* (and thus
        // reports) a click when the notification "needs a response" — i.e. it has
        // at least one action/close button — so it gets the "Open" button, which
        // makes both that button AND a plain body click deliver an event. Linux
        // gets the "default" action that reports a body click (`click_action`).
        if let Some(id) = platform::click_action(platform::os_of(std::env::consts::OS)) {
            notification.action(id, &open_label);
        }

        match notification.show() {
            Ok(handle) => {
                // Nobody may wait for the answer (the unchecked callers).
                let _ = shown_tx.send(Ok(()));
                let waiting_id = waiting::register(&app, &title, &body);
                // Typed response, not `wait_for_action`: on Windows that one turns a
                // body click into "__closed", so the click would never open anything.
                let waited =
                    handle.wait_for_response(|response: &notify_rust::NotificationResponse| {
                        if platform::opens_target(response) {
                            // Clicking a notification we handle ourselves does NOT
                            // auto-activate a backgrounded app on macOS, so raise the
                            // main window explicitly before routing.
                            if let Some(win) = app.get_webview_window("main") {
                                let _ = win.unminimize();
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                            on_click(&app);
                        }
                    });
                waiting::unregister(waiting_id);
                if let Err(err) = waited {
                    tracing::warn!("failed to wait for {label}: {err}");
                }
            }
            Err(err) => {
                tracing::warn!("failed to show {label}: {err}");
                let _ = shown_tx.send(Err(err.to_string()));
            }
        }
    });
    shown_rx
}

/// The toast's AppUserModelID (`platform::toast_app_id`), worked out once.
#[cfg(windows)]
fn windows_app_id(app: &AppHandle) -> Option<&'static str> {
    static ID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let exe_dir = tauri::utils::platform::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.to_string_lossy().into_owned()));
        platform::toast_app_id(
            &app.config().identifier,
            exe_dir.as_deref(),
            tauri::is_dev(),
        )
    })
    .as_deref()
}

/// Show a native notification for a pending permission/question on a run the
/// user isn't currently viewing. A click emits `NOTIFICATION_CLICKED_EVENT`
/// with the originating project/run. `open_label`: the translated "Open";
/// `sound`: the sound kind (`sound_for`).
#[tauri::command]
pub async fn show_permission_notification(
    app: AppHandle,
    title: String,
    body: String,
    project_id: String,
    run_id: String,
    open_label: Option<String>,
    sound: Option<String>,
) -> Result<(), String> {
    show_run_notification(
        app,
        title,
        body,
        RunNotice::Permission,
        open_label,
        sound,
        project_id,
        run_id,
    );
    Ok(())
}

/// Show a native notification that a run finished while the app was in the
/// background. A click emits `NOTIFICATION_CLICKED_EVENT` with the finished
/// project/run, so the frontend opens it exactly like a permission click.
/// `open_label`: the translated "Open"; `sound`: the sound kind (`sound_for`).
#[tauri::command]
pub async fn show_run_finished_notification(
    app: AppHandle,
    title: String,
    body: String,
    project_id: String,
    run_id: String,
    open_label: Option<String>,
    sound: Option<String>,
) -> Result<(), String> {
    show_run_notification(
        app,
        title,
        body,
        RunNotice::Finished,
        open_label,
        sound,
        project_id,
        run_id,
    );
    Ok(())
}

/// A session back from a snooze (TU-11): shown by the due check in
/// `runs::snooze`, which has no webview, so the text comes translated from Rust.
/// A click opens the session like a finished-run banner; the pause drops it.
pub(crate) fn show_snooze_notification(
    app: AppHandle,
    title: String,
    body: String,
    open_label: String,
    project_id: String,
    run_id: String,
) {
    show_run_notification(app, title, body, RunNotice::SnoozeDue, Some(open_label), None, project_id, run_id);
}

/// The run banners: a permission / question waits for the user, a finished
/// (failed, stopped, may be stuck) run or a session back from a snooze does not.
#[derive(Clone, Copy, Debug)]
enum RunNotice {
    Permission,
    Finished,
    SnoozeDue,
}

/// A run banner's name in the failure log, and whether a pause drops it: only the
/// permission / question never is (every engine's prompts arrive as `Permission`).
fn run_notice_label_policy(notice: RunNotice) -> (&'static str, PausePolicy) {
    match notice {
        RunNotice::Permission => ("permission notification", PausePolicy::NeverPaused),
        RunNotice::Finished => ("run finished notification", PausePolicy::Pausable),
        RunNotice::SnoozeDue => ("snooze notification", PausePolicy::Pausable),
    }
}

fn show_run_notification(
    app: AppHandle,
    title: String,
    body: String,
    notice: RunNotice,
    open_label: Option<String>,
    sound: Option<String>,
    project_id: String,
    run_id: String,
) {
    let (label, policy) = run_notice_label_policy(notice);
    show_notification(
        app,
        title,
        body,
        label,
        open_button_label(open_label),
        sound_for(sound.as_deref().unwrap_or_default()),
        policy,
        move |app| {
            let _ = app.emit(
                NOTIFICATION_CLICKED_EVENT,
                NotificationClick { project_id, run_id },
            );
        },
    );
}

/// Show a native calendar-reminder notification for an upcoming event. A click
/// emits `CALENDAR_REMINDER_CLICKED_EVENT` with the event id so the frontend can
/// open that event's detail drawer.
#[tauri::command]
pub async fn show_calendar_reminder(
    app: AppHandle,
    title: String,
    body: String,
    event_id: String,
) -> Result<(), String> {
    show_clickable(app, title, body, "calendar reminder", move |app| {
        let _ = app.emit(CALENDAR_REMINDER_CLICKED_EVENT, ReminderClick { event_id });
    });
    Ok(())
}

/// Show a native notification that a schedule came due but could not start
/// its session (`schedules::runner::FAILED_EVENT`). There is no run to open,
/// so a click emits `SCHEDULE_FAILED_CLICKED_EVENT` and the frontend opens the
/// Schedules screen. `open_label`: the translated "Open"; `sound`: the sound
/// kind (`sound_for`).
#[tauri::command]
pub async fn show_schedule_failed_notification(
    app: AppHandle,
    title: String,
    body: String,
    open_label: Option<String>,
    sound: Option<String>,
) -> Result<(), String> {
    show_notification(
        app,
        title,
        body,
        "schedule failed notification",
        open_button_label(open_label),
        sound_for(sound.as_deref().unwrap_or_default()),
        PausePolicy::Pausable,
        |app| {
            let _ = app.emit(SCHEDULE_FAILED_CLICKED_EVENT, ());
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{open_button_label, platform, run_notice_label_policy, sound_for, PausePolicy, RunNotice};

    #[test]
    fn permission_notices_are_never_paused() {
        assert_eq!(run_notice_label_policy(RunNotice::Permission).1, PausePolicy::NeverPaused);
        assert_eq!(run_notice_label_policy(RunNotice::Finished).1, PausePolicy::Pausable);
    }

    /// TU-11: a session back from a snooze is a banner the pause drops; the run
    /// still turns unread (the due check does that before the banner).
    #[test]
    fn a_snooze_banner_is_dropped_by_the_pause() {
        assert_eq!(run_notice_label_policy(RunNotice::SnoozeDue).1, PausePolicy::Pausable);
        assert!(super::pause::suppressed_at(PausePolicy::Pausable, 2_000, 1_000));
        assert!(!super::pause::suppressed_at(PausePolicy::Pausable, 1_000, 2_000));
    }

    #[test]
    fn open_button_uses_the_translated_label() {
        assert_eq!(open_button_label(Some("Mở".into())), "Mở");
        assert_eq!(open_button_label(Some("  Open  ".into())), "Open");
    }

    #[test]
    fn open_button_falls_back_to_english() {
        assert_eq!(open_button_label(None), "Open");
        assert_eq!(open_button_label(Some("   ".into())), "Open");
    }

    #[test]
    fn needs_you_and_done_play_different_sounds() {
        assert_eq!(sound_for("needs_you"), Some("Glass"));
        assert_eq!(sound_for("done"), Some("Ping"));
        assert_ne!(sound_for("needs_you"), sound_for("done"));
    }

    #[test]
    fn silent_plays_no_sound() {
        assert_eq!(sound_for("silent"), None);
    }

    #[test]
    fn a_missing_or_unknown_kind_keeps_the_default_sound() {
        assert_eq!(sound_for(""), Some("default"));
        assert_eq!(sound_for("loud"), Some("default"));
    }

    #[test]
    fn windows_tells_needs_you_from_done_and_keeps_silent() {
        let needs_you = platform::windows_sound(sound_for("needs_you"));
        assert_eq!(needs_you, Some("IM"));
        assert_ne!(needs_you, platform::windows_sound(sound_for("done")));
        assert_eq!(platform::windows_sound(sound_for("silent")), None);
    }
}
