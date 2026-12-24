//! Captures this thread's tracing output in a buffer, for tests of what a code path logs.
//! `set_default` is thread-local: use it in a sync test or a current-thread tokio test.

use std::sync::{Arc, Mutex};
use tracing::Level;

/// Everything written while the capture's guard lives.
#[derive(Clone, Default)]
pub(crate) struct Lines(pub(crate) Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Lines {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Restores the previous default when dropped; the second dispatcher, if any, goes after it.
pub(crate) struct Guard {
    _default: tracing::subscriber::DefaultGuard,
    _second: Option<tracing::Dispatch>,
}

#[derive(Clone, Copy)]
pub(crate) struct Capture {
    max: Level,
    keep_fmt_ansi: bool,
    second_dispatcher: bool,
}

/// Events of this thread at `max` and above, ANSI off, no second dispatcher.
pub(crate) fn at(max: Level) -> Capture {
    Capture { max, keep_fmt_ansi: false, second_dispatcher: false }
}

impl Capture {
    /// Keeps fmt's own ANSI default (on unless `NO_COLOR` is set) instead of turning it off.
    pub(crate) fn keep_fmt_ansi(self) -> Capture {
        Capture { keep_fmt_ansi: true, ..self }
    }

    /// With one registered dispatcher, tracing sizes a callsite's interest by the default of
    /// the thread that hits it first, so a parallel test with no subscriber could switch the
    /// callsite off for good. A second registered dispatcher makes interest the union of all
    /// of them, and the rebuild drops an "off" cached before this capture started.
    pub(crate) fn with_second_dispatcher(self) -> Capture {
        Capture { second_dispatcher: true, ..self }
    }

    pub(crate) fn start(self) -> (Lines, Guard) {
        let lines = Lines::default();
        let writer = lines.clone();
        let builder = tracing_subscriber::fmt().with_max_level(self.max).with_writer(move || writer.clone());
        let builder = if self.keep_fmt_ansi { builder } else { builder.with_ansi(false) };
        let second = self.second_dispatcher.then(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
        let default = tracing::subscriber::set_default(builder.finish());
        if second.is_some() {
            tracing::callsite::rebuild_interest_cache();
        }
        (lines, Guard { _default: default, _second: second })
    }
}
