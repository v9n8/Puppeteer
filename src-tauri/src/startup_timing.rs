//! One `info` line per blocking setup step and one for the whole setup, so a slow start
//! shows which step to move off the startup path.

use std::time::Instant;

/// Runs `f` and logs how long it took; `f`'s result comes back untouched (errors included).
pub(crate) fn phase<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let out = f();
    tracing::info!(event = "startup_phase", phase = name, elapsed_ms = elapsed_ms(started));
    out
}

/// The whole setup, from `started` (taken at the top of `setup`).
pub(crate) fn done(started: Instant) {
    tracing::info!(event = "startup_done", elapsed_ms = elapsed_ms(started));
}

/// `u64`: tracing has no `u128` field, and a setup never runs that long.
fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing::Level;

    #[test]
    fn a_phase_returns_its_value_and_logs_its_time() {
        let (lines, _guard) = crate::log_capture::at(Level::INFO).with_second_dispatcher().start();
        assert_eq!(phase("x", || 7), 7);
        let text = lines.text();
        assert!(text.contains("startup_phase"), "{text}");
        assert!(text.contains("phase=\"x\"") || text.contains("phase=x"), "{text}");
        assert!(text.contains("elapsed_ms="), "{text}");
    }

    #[test]
    fn a_phase_hands_back_an_error_untouched() {
        let (lines, _guard) = crate::log_capture::at(Level::INFO).with_second_dispatcher().start();
        let result: Result<(), String> = phase("y", || Err("boom".to_string()));
        assert_eq!(result, Err("boom".to_string()));
        let text = lines.text();
        assert!(text.contains("startup_phase") && text.contains("elapsed_ms="), "a failed step is timed too: {text}");
    }

    #[test]
    fn done_logs_the_total() {
        let (lines, _guard) = crate::log_capture::at(Level::INFO).with_second_dispatcher().start();
        done(Instant::now());
        let text = lines.text();
        assert!(text.contains("startup_done") && text.contains("elapsed_ms="), "{text}");
    }

    /// The setup closure needs a running app, so the source is checked: every blocking
    /// step goes through `phase`, in the order setup has always run them, then `done`.
    #[test]
    fn setup_times_every_blocking_step_in_order() {
        let lib = include_str!("lib.rs").replace("\r\n", "\n");
        let setup = &lib[lib.find(".setup(|app|").expect("setup")..];
        let mut at = 0;
        for name in [
            "init_db",
            "notifications_pause",
            "asset_scope",
            "worktree_sweep",
            "procs_install",
            "aws_sandbox_sync",
            "azure_sandbox_sync",
            "start_broker",
            "start_proxy",
            "legacy_web_pages",
            "inbox_token",
            "inbox_feature",
            "tray_init",
            "autostart_refresh",
        ] {
            let call = format!("startup_timing::phase(\"{name}\"");
            let found = setup[at..].find(&call).unwrap_or_else(|| panic!("{name} is not timed after the step before it"));
            at += found + call.len();
        }
        assert_eq!(setup.matches("startup_timing::phase(").count(), 14, "one wrap per step");
        assert!(setup[at..].contains("startup_timing::done(setup_started);"), "the total comes last");
    }
}
