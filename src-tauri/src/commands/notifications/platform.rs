//! Per-OS rules of the clickable notification, kept free of `#[cfg]` so the tests run on
//! every OS. `notifications.rs` applies them; only the notify-rust calls that exist on one
//! target (`app_id`, `hint`) stay behind `#[cfg]` there. Uses nothing but `std` and
//! notify-rust, so a Windows-only scratch crate can include this file as is.

use notify_rust::NotificationResponse;

/// The notify-rust backend in use: `Xdg` is the freedesktop D-Bus one (Linux and the BSDs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Os {
    Mac,
    Windows,
    Xdg,
}

/// `std::env::consts::OS` → backend.
pub(super) fn os_of(name: &str) -> Os {
    match name {
        "macos" => Os::Mac,
        "windows" => Os::Windows,
        _ => Os::Xdg,
    }
}

/// The action id that makes a click reportable. macOS waits for (and reports) a click only
/// when the notification has a button; a freedesktop server reports a body click only for
/// a "default" action; Windows reports a body click without any, and its button XML is not
/// escaped (a translated label with `'` or `&` would drop the toast), so it gets none.
pub(super) fn click_action(os: Os) -> Option<&'static str> {
    match os {
        Os::Mac => Some("open"),
        Os::Xdg => Some("default"),
        Os::Windows => None,
    }
}

/// Body click or any button opens the target; a close (dismissed, timed out) or a reply
/// does not.
pub(super) fn opens_target(response: &NotificationResponse) -> bool {
    matches!(
        response,
        NotificationResponse::Default | NotificationResponse::Action(_)
    )
}

/// Windows toast sound for the macOS sound `sound_for` picked. Windows has no "Glass" or
/// "Ping" (an unknown name plays nothing), so "needs you" gets the IM sound, every other
/// sound the system default, and no sound stays silent.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn windows_sound(mac: Option<&str>) -> Option<&'static str> {
    match mac? {
        "Glass" => Some("IM"),
        _ => Some("Default"),
    }
}

/// The installed app's AppUserModelID, which the installer's Start-menu shortcut registers so
/// the toast shows "Puppeteer". None (notify-rust then uses PowerShell's id) for a dev build
/// or an exe running from a cargo target dir: no shortcut registered the id there, and
/// Windows may not show a toast for an id it does not know.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn toast_app_id(
    identifier: &str,
    exe_dir: Option<&str>,
    is_dev: bool,
) -> Option<String> {
    if is_dev || runs_from_cargo_target(exe_dir?) {
        return None;
    }
    Some(identifier.to_string())
}

/// `…/target/debug`, `…\target\release` or `…\target\<triple>\release` (the release
/// workflow builds with `--target`), any case and separator.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn runs_from_cargo_target(exe_dir: &str) -> bool {
    let parts: Vec<&str> = exe_dir
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .collect();
    let is = |back: usize, name: &str| {
        parts.len() >= back && parts[parts.len() - back].eq_ignore_ascii_case(name)
    };
    (is(1, "debug") || is(1, "release")) && (is(2, "target") || is(3, "target"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify_rust::CloseReason;

    #[test]
    fn a_body_click_or_any_button_opens_the_target() {
        assert!(
            opens_target(&NotificationResponse::Default),
            "Windows body click"
        );
        assert!(opens_target(&NotificationResponse::Action("open".into())));
        assert!(opens_target(&NotificationResponse::Action(
            "default".into()
        )));
    }

    #[test]
    fn a_close_or_a_reply_opens_nothing() {
        for reason in [
            CloseReason::Expired,
            CloseReason::Dismissed,
            CloseReason::CloseAction,
            CloseReason::Other(0),
        ] {
            assert!(
                !opens_target(&NotificationResponse::Closed(reason)),
                "{reason:?}"
            );
        }
        assert!(!opens_target(&NotificationResponse::Reply("x".into())));
    }

    #[test]
    fn click_action_per_os() {
        assert_eq!(
            click_action(Os::Mac),
            Some("open"),
            "macOS keeps its Open button"
        );
        assert_eq!(click_action(Os::Xdg), Some("default"));
        assert_eq!(click_action(Os::Windows), None);
    }

    #[test]
    fn os_of_maps_the_std_names() {
        assert_eq!(os_of("macos"), Os::Mac);
        assert_eq!(os_of("windows"), Os::Windows);
        assert_eq!(os_of("linux"), Os::Xdg);
        assert_eq!(os_of("freebsd"), Os::Xdg);
    }

    const ID: &str = "io.github.v9n8.puppeteer";

    #[test]
    fn an_installed_exe_uses_the_app_id() {
        for dir in [
            r"C:\Program Files\Puppeteer",
            r"C:\Users\u\AppData\Local\Puppeteer",
            r"C:\Users\u\Downloads\release",
        ] {
            assert_eq!(
                toast_app_id(ID, Some(dir), false).as_deref(),
                Some(ID),
                "{dir}"
            );
        }
    }

    #[test]
    fn a_cargo_target_exe_or_a_dev_build_falls_back() {
        for dir in [
            r"C:\src\Puppeteer\src-tauri\target\debug",
            r"C:\src\Puppeteer\src-tauri\target\release",
            r"C:\src\Puppeteer\src-tauri\Target\Release",
            r"C:\src\Puppeteer\src-tauri\target\x86_64-pc-windows-msvc\release",
            r"C:\src\Puppeteer\src-tauri\target\release\",
            "/home/u/.cache/puppeteer-lanes/target/debug",
        ] {
            assert!(runs_from_cargo_target(dir), "{dir}");
            assert_eq!(toast_app_id(ID, Some(dir), false), None, "{dir}");
        }
        assert_eq!(
            toast_app_id(ID, Some(r"C:\Program Files\Puppeteer"), true),
            None
        );
        assert_eq!(toast_app_id(ID, None, false), None);
    }

    #[test]
    fn windows_sound_keeps_silent_and_the_two_kinds_apart() {
        assert_eq!(windows_sound(None), None);
        assert_eq!(windows_sound(Some("Glass")), Some("IM"));
        assert_eq!(windows_sound(Some("Ping")), Some("Default"));
        assert_eq!(windows_sound(Some("default")), Some("Default"));
    }
}
