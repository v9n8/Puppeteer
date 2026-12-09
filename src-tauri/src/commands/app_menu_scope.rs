//! Which windows carry the app menu bar.
//!
//! macOS has one global menu bar, so the menu is installed app-wide there. On
//! Windows / Linux a menu belongs to a window, and `AppHandle::set_menu` would
//! also hand it to every window created later (pop-outs included), so the menu
//! is set on the main window only and `app.menu()` stays empty.

use tauri::menu::Menu;
use tauri::{AppHandle, Manager, Runtime};

/// Label of the main window, the only one with a menu bar on Windows / Linux.
pub const MAIN_LABEL: &str = "main";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOs {
    Windows,
    Linux,
    MacOs,
}

impl MenuOs {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Whether the window `label` shows the menu bar on `os`.
pub fn menu_for(label: &str, os: MenuOs) -> bool {
    match os {
        MenuOs::MacOs => true,
        MenuOs::Windows | MenuOs::Linux => label == MAIN_LABEL,
    }
}

/// Install `menu`: app-wide on macOS, on the main window only elsewhere.
/// No main window (closed / not yet created): nothing is installed, so nothing
/// can leak to a pop-out; the next rebuild picks it up.
pub fn install<R: Runtime>(app: &AppHandle<R>, menu: Menu<R>) -> Result<(), String> {
    let os = MenuOs::current();
    if os == MenuOs::MacOs {
        app.set_menu(menu).map_err(|e| e.to_string())?;
        return Ok(());
    }
    if let Some(main) = app.get_webview_window(MAIN_LABEL) {
        if menu_for(MAIN_LABEL, os) {
            main.set_menu(menu).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const POP_OUTS: [&str; 14] = [
        "permission", "notes", "file-viewer", "settings", "calendar", "stats", "session",
        "slack", "file-transfer", "remote-desktop", "pr-inbox", "compact", "secret-notes",
        "item",
    ];

    #[test]
    fn main_has_the_menu_on_every_os() {
        for os in [MenuOs::Windows, MenuOs::Linux, MenuOs::MacOs] {
            assert!(menu_for(MAIN_LABEL, os), "{os:?}");
        }
    }

    #[test]
    fn pop_outs_have_no_menu_on_windows_and_linux() {
        for os in [MenuOs::Windows, MenuOs::Linux] {
            for label in POP_OUTS {
                assert!(!menu_for(label, os), "{label} on {os:?}");
            }
        }
    }

    #[test]
    fn macos_menu_is_app_wide() {
        for label in POP_OUTS {
            assert!(menu_for(label, MenuOs::MacOs), "{label}");
        }
    }

    /// Source of `app_menu.rs` without comment lines.
    fn app_menu_code() -> String {
        include_str!("app_menu.rs")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn rebuild_installs_through_the_scope_helper() {
        let code = app_menu_code();
        assert!(!code.contains("app.set_menu("), "bare app.set_menu in app_menu.rs");
        assert!(code.contains("app_menu_scope::install(app, menu)"));
        assert!(!code.contains("\"main\""), "use MAIN_LABEL, not a literal");
    }

    #[test]
    fn app_wide_set_menu_stays_in_the_macos_branch() {
        let src = include_str!("app_menu_scope.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        let calls: Vec<&str> = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//") && l.contains("app.set_menu("))
            .collect();
        assert_eq!(calls.len(), 1, "{calls:?}");
        let before = code.split("app.set_menu(").next().unwrap();
        assert!(before.trim_end().ends_with("if os == MenuOs::MacOs {"));
    }
}
