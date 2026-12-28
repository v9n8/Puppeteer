//! The log filter, chosen before the logger (and the database) exist: `RUST_LOG` when set, else a
//! one-line `log-level` file in the data root (how an installed app, started without a terminal,
//! turns on debug logs), else `info`.

use std::path::Path;
use tracing_subscriber::filter::{EnvFilter, LevelFilter};

/// File name, in the data root.
pub(crate) const FILE: &str = "log-level";
const DEFAULT: &str = "info";

/// The filter, plus a warning to log once the logger is up when a value was ignored.
pub(crate) fn filter_for(root: &Path, env: Option<String>) -> (EnvFilter, Option<String>) {
    if let Some(env) = env.filter(|v| !v.trim().is_empty()) {
        return match EnvFilter::try_new(env.trim()) {
            Ok(filter) => (filter, None),
            Err(e) => (EnvFilter::new(DEFAULT), Some(format!("RUST_LOG is not a log filter ({e}); using {DEFAULT}"))),
        };
    }
    let text = match std::fs::read_to_string(root.join(FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (EnvFilter::new(DEFAULT), None),
        Err(e) => return (EnvFilter::new(DEFAULT), Some(format!("{FILE} cannot be read ({e}); using {DEFAULT}"))),
    };
    // `trim` keeps a UTF-8 BOM (not white space), which Windows PowerShell 5.1 writes.
    let wanted = text.trim_start_matches('\u{feff}').trim();
    if wanted.is_empty() {
        return (EnvFilter::new(DEFAULT), None);
    }
    match from_file(wanted) {
        Some(filter) => (filter, None),
        None => (EnvFilter::new(DEFAULT), Some(format!("{FILE} holds no valid log filter; using {DEFAULT}"))),
    }
}

/// A bare word must be a level: `EnvFilter` reads `verbose` as "only target `verbose`", which
/// would drop every other line. Directives are trimmed because `EnvFilter` keeps the space of
/// `a=debug, info` in the target name, the same silent loss.
fn from_file(wanted: &str) -> Option<EnvFilter> {
    let directives: Vec<&str> = wanted.split(',').map(str::trim).filter(|d| !d.is_empty()).collect();
    let bare_words_are_levels =
        !directives.is_empty() && directives.iter().all(|d| d.contains('=') || d.parse::<LevelFilter>().is_ok());
    bare_words_are_levels.then(|| EnvFilter::try_new(directives.join(",")).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root_with(file: Option<&str>) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-log-level-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(text) = file {
            std::fs::write(dir.join(FILE), text).unwrap();
        }
        dir
    }

    /// The level the filter lets through, and whether a warning came with it.
    fn level(file: Option<&str>, env: Option<&str>) -> (Option<LevelFilter>, bool) {
        let root = root_with(file);
        let (filter, warning) = filter_for(&root, env.map(str::to_string));
        let _ = std::fs::remove_dir_all(&root);
        (filter.max_level_hint(), warning.is_some())
    }

    #[test]
    fn no_file_and_no_env_is_info() {
        assert_eq!(level(None, None), (Some(LevelFilter::INFO), false));
        assert_eq!(level(Some(" \n"), None), (Some(LevelFilter::INFO), false), "a blank file is no file");
    }

    #[test]
    fn the_file_sets_the_level() {
        assert_eq!(level(Some("debug\n"), None), (Some(LevelFilter::DEBUG), false));
        assert_eq!(level(Some("puppeteer=debug,info"), None), (Some(LevelFilter::DEBUG), false));
        assert_eq!(level(Some("puppeteer=debug, info\n"), None), (Some(LevelFilter::DEBUG), false));
        // Windows PowerShell 5.1 and some editors start a UTF-8 file with a BOM.
        assert_eq!(level(Some("\u{feff}debug\n"), None), (Some(LevelFilter::DEBUG), false));
    }

    #[test]
    fn rust_log_wins_over_the_file() {
        assert_eq!(level(Some("debug"), Some("warn")), (Some(LevelFilter::WARN), false));
        assert_eq!(level(Some("debug"), Some("  ")), (Some(LevelFilter::DEBUG), false), "blank RUST_LOG is unset");
    }

    #[test]
    fn a_bad_value_falls_back_to_info_with_a_warning() {
        // `verbose` parses as a target name, which would hide every other line.
        assert_eq!(level(Some("verbose"), None), (Some(LevelFilter::INFO), true));
        assert_eq!(level(Some("puppeteer=loud"), None), (Some(LevelFilter::INFO), true));
        assert_eq!(level(Some(","), None), (Some(LevelFilter::INFO), true), "no directive would log nothing");
        assert_eq!(level(Some("debug"), Some("=")), (Some(LevelFilter::INFO), true));
    }

    #[test]
    fn an_unreadable_file_falls_back_to_info_with_a_warning() {
        let root = root_with(None);
        std::fs::create_dir_all(root.join(FILE)).unwrap();
        let (filter, warning) = filter_for(&root, None);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(filter.max_level_hint(), Some(LevelFilter::INFO));
        assert!(warning.is_some_and(|w| w.contains(FILE)));
    }

    /// The setup closure needs a running app, so the source is checked: a logs folder that cannot
    /// be created is reported on stderr (no subscriber yet), not dropped.
    #[test]
    fn setup_reports_a_logs_dir_it_cannot_create() {
        let lib = include_str!("lib.rs");
        assert!(!lib.contains("let _ = std::fs::create_dir_all(&logs_dir)"));
        assert!(lib.contains("eprintln!(\"event=logs_dir_create_failed"));
    }
}
