//! Why a schedule did not start, as its list row, run history and failure
//! notice keep it. A coded error (`<code>: <detail>`) is translated by the UI
//! (`backendError.ts`). Any other one (a spawn, file or database error) may
//! quote an id or a path, so it gets the code `schedule_start_failed`: the UI
//! shows a plain sentence, and the raw text is read in the log line the
//! runner writes first (`schedule_fire_failed`, `schedule_run_now_failed`).

/// `error` with a code: its own, else `schedule_start_failed`. A code has an
/// `_` (`session_no_model`, `BUDGET_EXCEEDED`): a bare word before `: `
/// (`Error: …`, `git: …`) is the start of a raw message, not a code.
pub(super) fn coded(error: String) -> String {
    if super::firings::message_code(&error).is_some_and(|code| code.contains('_')) {
        return error;
    }
    format!("schedule_start_failed: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coded_start_error_is_kept_as_it_came() {
        for error in [
            "session_no_model: No model is available for 'claude' on this account.",
            "project_folder_missing: the project folder '/gone' no longer exists.",
            "model_disabled:gpt-5: Model gpt-5 is turned off",
            "BUDGET_EXCEEDED: over the daily budget",
            "schedule_start_failed: the run registry is not ready",
        ] {
            assert_eq!(coded(error.to_string()), error);
        }
    }

    #[test]
    fn an_uncoded_start_error_gets_the_start_failed_code() {
        for error in [
            "the run registry is not ready",
            "Failed to spawn sidecar (/opt/node/bin/node): No such file or directory (os error 2)",
            "Error: spawn ENOENT /x/node",
            "git: fatal: not a git repository: /x/repo/.git",
            "",
        ] {
            let message = coded(error.to_string());
            assert_eq!(message, format!("schedule_start_failed: {error}"));
            assert_eq!(super::super::firings::message_code(&message).as_deref(), Some("schedule_start_failed"), "{message}");
        }
    }
}
