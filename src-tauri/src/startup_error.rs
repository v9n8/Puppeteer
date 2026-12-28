//! A startup step the app cannot run without (its data folder, its database, its credential broker)
//! failed: tell the user in a native dialog, then exit. Before this an `.expect` panicked and the app
//! vanished without a word (e.g. an older build opening a `data.db` a newer one had migrated).

use std::path::Path;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

/// The dialog's text: what failed, the error, where the database and the logs are.
pub(crate) fn message(what: &str, error: &str, db_path: &Path, logs_dir: &Path) -> String {
    format!(
        "Puppeteer could not {what}.\n\n{error}\n\nDatabase: {}\nLogs: {}",
        db_path.display(),
        logs_dir.display()
    )
}

/// Log the failure, then show it (see `show_and_exit`). The log line comes first, so
/// `puppeteer.log` has it whatever happens to the dialog.
pub(crate) fn fail(
    app: &AppHandle,
    event: &'static str,
    what: &str,
    error: &str,
    db_path: &Path,
    logs_dir: &Path,
) {
    tracing::error!(event, error);
    show_and_exit(app, what, message(what, error, db_path, logs_dir));
}

/// Hide the main window and show `message`; OK (or closing the dialog) exits with code 1.
/// `show` with a callback, not the blocking variant: `setup` runs on the main thread, where a
/// blocking dialog waits on the very event loop that has to draw it. `std::process::exit`, not
/// `app.exit`: `ExitRequested` runs the quit flow, which reads state this failed `setup` never
/// managed.
pub(crate) fn show_and_exit(app: &AppHandle, what: &str, message: String) {
    if let Some(w) = app.get_webview_window("main") {
        if let Err(e) = w.hide() {
            tracing::warn!(event = "startup_error_hide_failed", error = %e);
        }
    }
    app.dialog()
        .message(message)
        .kind(MessageDialogKind::Error)
        .title(format!("Puppeteer could not {what}"))
        .show(|_| std::process::exit(1));
}

/// The step named in the dialog title when the data folder cannot be prepared.
pub(crate) const DATA_FOLDER: &str = "prepare its data folder";

/// The dialog's text for a data folder failure: the error, and the folder when it is known (the
/// data root's own error already names it). No log path: the log lives in that folder.
pub(crate) fn data_folder_message(error: &str, path: Option<&Path>) -> String {
    let mut text = format!("Puppeteer could not {DATA_FOLDER}.\n\n{error}");
    if let Some(path) = path {
        text.push_str(&format!("\n\nFolder: {}", path.display()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{data_folder_message, message};
    use std::path::Path;

    #[test]
    fn the_message_names_the_step_the_error_and_both_paths() {
        let text = message(
            "open its database",
            "migration 9999 was previously applied but is missing",
            Path::new("/d/data.db"),
            Path::new("/d/logs"),
        );
        for part in [
            "open its database",
            "migration 9999 was previously applied but is missing",
            "/d/data.db",
            "/d/logs",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text:?}");
        }
    }

    #[test]
    fn startup_failures_show_a_dialog_instead_of_panicking() {
        let lib = include_str!("lib.rs");
        assert!(!lib.contains(".expect(\"Failed to initialize database\")"));
        assert!(!lib.contains(".expect(\"Failed to start credential broker\")"));
        assert!(lib.matches("startup_error::fail(").count() >= 2, "both failures reach the dialog");
        // Split so this file does not match itself.
        let blocking = concat!("blocking", "_show");
        for src in [lib, include_str!("startup_error.rs")] {
            assert!(!src.contains(blocking), "a blocking dialog on the main thread never draws");
        }
    }

    #[test]
    fn the_data_folder_message_names_the_error_and_the_folder() {
        let text = data_folder_message("File exists (os error 17)", Some(Path::new("/h/.puppeteer-dev/skills")));
        for part in ["prepare its data folder", "File exists (os error 17)", "/h/.puppeteer-dev/skills"] {
            assert!(text.contains(part), "{part:?} missing from {text:?}");
        }
        // The data root's own error already names the folder.
        let text = data_folder_message("/h/.puppeteer-dev: Not a directory (os error 20)", None);
        assert!(text.contains("/h/.puppeteer-dev: Not a directory (os error 20)"), "{text:?}");
        assert!(!text.contains("Folder:"), "{text:?}");
    }

    #[test]
    fn a_data_folder_failure_shows_the_dialog_before_the_database() {
        let lib = include_str!("lib.rs").replace("\r\n", "\n");
        for gone in [
            ".expect(\"Failed to get app data dir\")",
            ".expect(\"Failed to create skills dir\")",
            ".expect(\"Failed to create rules dir\")",
        ] {
            assert!(!lib.contains(gone), "{gone} panics before any dialog");
        }
        let setup = &lib[lib.find(".setup(|app|").expect("setup")..];
        let before_db = &setup[..setup.find("db::init_db(").expect("init_db")];
        assert!(before_db.matches("startup_error::show_and_exit(").count() >= 2, "root and sub-folder failures");
        assert!(before_db.contains("startup_error::DATA_FOLDER"));
    }
}
