//! Panics into puppeteer.log: the release build has no console on Windows (main.rs:2), and a
//! panicking background loop otherwise stops a feature without a trace.

/// Logs every panic, then runs the hook that was there before (stderr as before).
pub fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(info);
        previous(info);
    }));
}

fn log(info: &std::panic::PanicHookInfo<'_>) {
    let message = info.payload_as_str().unwrap_or("non-string panic payload");
    let location = info.location().map(ToString::to_string).unwrap_or_default();
    let thread = std::thread::current();
    // force_capture: panics are rare, and RUST_BACKTRACE is unset in the app.
    let backtrace = std::backtrace::Backtrace::force_capture();
    // The message can echo a value with a secret in it (an `unwrap` on an error with a URL).
    tracing::error!(
        event = "panic",
        message = %crate::runs::transcript::redact(message),
        %location,
        thread = thread.name().unwrap_or("unnamed"),
        %backtrace,
    );
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tracing::Level;

    static PREVIOUS_RAN: AtomicBool = AtomicBool::new(false);
    // The URL password stands for a secret an `unwrap` on an error can echo.
    const MARKER: &str = "boom https://u:hunter2@example.com/x";

    #[test]
    fn a_panic_is_logged_and_the_previous_hook_still_runs() {
        let saved: Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync> = Arc::from(std::panic::take_hook());
        let forward = saved.clone();
        // The hook is process-global: a parallel test's panic must still reach the saved hook.
        std::panic::set_hook(Box::new(move |info| {
            if info.payload_as_str() == Some(MARKER) {
                PREVIOUS_RAN.store(true, Ordering::SeqCst);
            }
            forward(info);
        }));
        let (lines, guard) = crate::log_capture::at(Level::ERROR).with_second_dispatcher().start();
        super::install();
        let caught = std::panic::catch_unwind(|| panic!("{MARKER}"));
        drop(guard);
        // Restore before asserting: a failed assert would otherwise leave our hooks installed.
        drop(std::panic::take_hook());
        std::panic::set_hook(Box::new(move |info| saved(info)));

        assert!(caught.is_err());
        let text = lines.text();
        assert!(text.contains("ERROR") && text.contains("event=\"panic\""), "{text}");
        assert!(text.contains("boom https://[redacted]@example.com/x") && !text.contains("hunter2"), "{text}");
        assert!(text.contains("panic_log.rs"), "location: {text}");
        assert!(text.contains("thread=\"") && text.contains("backtrace="), "{text}");
        assert!(PREVIOUS_RAN.load(Ordering::SeqCst));
    }
}
