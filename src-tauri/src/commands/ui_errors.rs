//! UI errors into the app log: the frontend's error boundaries and global
//! handlers (`src/lib/globalErrors.ts`) report here, so a render error in a
//! release build leaves a line in `<app data>/logs/puppeteer.log.<date>`
//! (the subscriber `lib.rs` installs, on every OS).
//!
//! Local-only: not on the remote allow-list, so a phone controller cannot
//! write into the desktop's log. The frontend already rate-limits and clips;
//! every field is clipped again here so a caller cannot grow the log by much,
//! after its credentials are redacted (`runs::transcript::redact`): an error
//! text can echo a URL with a password or a token.
use serde::Deserialize;
use std::fmt::Write;

/// Upper bound, in bytes, of every field written to the log.
pub(crate) const MAX_FIELD: usize = 4096;

#[derive(Debug, Deserialize)]
pub struct UiErrorReport {
    source: String,
    message: String,
    stack: Option<String>,
    component: Option<String>,
    info: Option<String>,
    route: Option<String>,
    window: Option<String>,
    boundary: Option<String>,
}

/// `s` cut to at most [`MAX_FIELD`] bytes, on a char boundary.
pub(crate) fn clip(s: &str) -> &str {
    if s.len() <= MAX_FIELD {
        return s;
    }
    let mut end = MAX_FIELD;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `s` with credentials redacted, then clipped. Redacting first: a cut through a
/// credential could leave a piece `redact` no longer recognises (a token prefix
/// without its digits).
fn scrub(s: &str) -> String {
    clip(&crate::runs::transcript::redact(s)).to_string()
}

/// One log line: every present field as `name="value"`, Debug-escaped so a
/// newline in a message or stack never starts a new line in the file.
pub(crate) fn render_line(r: &UiErrorReport) -> String {
    let mut line = format!("source={:?} message={:?}", scrub(&r.source), scrub(&r.message));
    let optional = [
        ("component", &r.component),
        ("info", &r.info),
        ("route", &r.route),
        ("window", &r.window),
        ("boundary", &r.boundary),
        ("stack", &r.stack),
    ];
    for (name, value) in optional {
        if let Some(value) = value {
            let _ = write!(line, " {name}={:?}", scrub(value));
        }
    }
    line
}

#[tauri::command]
pub fn log_ui_error(report: UiErrorReport) {
    tracing::error!(target: "puppeteer::ui", "{}", render_line(&report));
}

#[cfg(test)]
#[path = "ui_errors_tests.rs"]
mod tests;
