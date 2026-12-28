//! FU-58: a Claude `result` that is an error only because auto mode could not
//! check some actions. The CLI sets `is_error` on a turn that completed when
//! the auto-mode classifier could not review a call (e.g. a PreToolUse hook
//! rewrote a command after the review); such a turn did not fail, so the
//! readers of a result's `is_error` (pre-compact, limit detection, warm park)
//! treat it as ended well. Same rule as `src/lib/autoModeUnchecked.ts`.

use serde_json::Value;

/// The code the CLI puts at the end of each such `errors` entry.
pub const MARKER: &str = "[auto_mode_unchecked]";

/// `subtype` is "success" and every `errors` entry is a string with [`MARKER`].
/// Any other error (or an `error_*` subtype) keeps the turn failed.
pub fn only_auto_mode_unchecked(result: &Value) -> bool {
    result.get("subtype").and_then(Value::as_str) == Some("success")
        && result
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(|e| !e.is_empty() && e.iter().all(|x| x.as_str().is_some_and(|s| s.contains(MARKER))))
}

/// The turn failed: the raw `is_error`, unless only auto-mode skips set it.
pub fn result_failed(result: &Value) -> bool {
    result.get("is_error").and_then(Value::as_bool).unwrap_or(false) && !only_auto_mode_unchecked(result)
}

/// A real CLI text, word for word.
#[cfg(test)]
pub(crate) const SKIP: &str = "Auto mode could not check some actions Claude tried, so they did not run: Bash (2 calls). To run them, try again or use another permission mode. [auto_mode_unchecked]";

/// A Claude `result` flagged `is_error` with these `errors`.
#[cfg(test)]
pub(crate) fn sample(subtype: &str, errors: &[&str]) -> Value {
    serde_json::json!({ "type": "result", "subtype": subtype, "is_error": true, "result": "done", "errors": errors })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_auto_mode_skips_on_a_successful_turn_is_no_failure() {
        let skips = sample("success", &[SKIP]);
        assert!(only_auto_mode_unchecked(&skips));
        assert!(!result_failed(&skips));
        assert!(!result_failed(&sample("success", &[SKIP, SKIP])));
    }

    #[test]
    fn any_other_error_or_an_error_subtype_still_fails() {
        for failed in [
            sample("success", &[SKIP, "API Error: 500"]),
            sample("success", &[SKIP, "  "]),
            sample("error_during_execution", &[SKIP]),
            // Codex (sidecar-codex endTurn): a failure always has an error subtype.
            sample("error_during_execution", &["stream disconnected"]),
            json!({ "type": "result", "subtype": "error_max_turns", "is_error": true }),
            json!({ "type": "result", "subtype": "success", "is_error": true, "errors": [SKIP, { "code": "x" }] }),
        ] {
            assert!(result_failed(&failed), "{failed}");
        }
    }

    #[test]
    fn without_errors_the_raw_is_error_decides() {
        assert!(result_failed(&sample("success", &[])));
        assert!(result_failed(&json!({ "type": "result", "subtype": "success", "is_error": true })));
        assert!(!result_failed(&json!({ "type": "result", "subtype": "success", "is_error": false })));
        assert!(!result_failed(&json!({ "type": "result", "subtype": "interrupted", "is_error": false })));
        assert!(!result_failed(&json!({ "type": "result", "subtype": "success" })));
    }
}
