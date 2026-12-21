//! Wall-clock times of a turn, for the chat log's prompt time and answer
//! duration. A stream-json message has no timestamp, so Puppeteer adds them:
//!
//! - a prompt record carries `at` (epoch ms), set when the backend hands the
//!   prompt to the engine (`commands::runs` prompt / steer log lines);
//! - the drain writes one `_puppeteer_turn_end` record right after each
//!   `result`, so the answer's finish time survives a restart.
//!
//! Sessions mirrored from an engine transcript get the same shapes from the
//! transcript's own `timestamp`s; there the end mark also carries the
//! transcript's `duration_ms`, because a mirrored log has no `result`.
//! The `_puppeteer_` prefix keeps engines from ever reading the mark, and every
//! log reader skips a record whose `type` it does not know.

use serde_json::{json, Value};

/// The record `type` of an answer's end mark.
pub const TURN_END: &str = "_puppeteer_turn_end";

/// The fixed clock of tests: tests that compare a logged prompt line with a
/// second builder call must not race a millisecond boundary.
#[cfg(test)]
pub const TEST_NOW_MS: i64 = 1_766_300_000_000;

/// Now, in epoch ms.
#[cfg(not(test))]
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
pub fn now_ms() -> i64 {
    TEST_NOW_MS
}

/// The end mark of an answer that finished at `at_ms` (epoch ms). A mirrored
/// log passes the transcript's own duration; a live run leaves it to the
/// engine's `result`.
pub fn turn_end(at_ms: i64, duration_ms: Option<i64>) -> Value {
    let mut mark = json!({ "type": TURN_END, "at": at_ms });
    if let Some(d) = duration_ms {
        mark["duration_ms"] = Value::from(d);
    }
    mark
}

/// A transcript record's RFC 3339 `timestamp`, in epoch ms.
pub fn timestamp_ms(record: &Value) -> Option<i64> {
    let s = record.get("timestamp")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_mark_carries_the_duration_only_when_given() {
        let live = turn_end(5_000, None);
        assert_eq!(live, json!({ "type": TURN_END, "at": 5_000 }));
        let mirrored = turn_end(5_000, Some(161_000));
        assert_eq!(mirrored["duration_ms"], 161_000);
        assert_eq!(mirrored["at"], 5_000);
    }

    #[test]
    fn timestamps_parse_with_any_offset() {
        let utc = json!({ "timestamp": "2026-12-21T07:32:10.500Z" });
        let ict = json!({ "timestamp": "2026-12-21T14:32:10.500+07:00" });
        assert_eq!(timestamp_ms(&utc), Some(1_797_838_330_500));
        assert_eq!(timestamp_ms(&ict), timestamp_ms(&utc));
        assert_eq!(timestamp_ms(&json!({})), None);
        assert_eq!(timestamp_ms(&json!({ "timestamp": "yesterday" })), None);
        assert_eq!(timestamp_ms(&json!({ "timestamp": 12 })), None);
    }

    #[test]
    fn a_log_reader_skips_the_mark() {
        // The log readers (search, transcript export) only look at `user` /
        // `assistant` records; a mark must never look like one.
        let line = turn_end(9, Some(1)).to_string();
        assert!(!line.contains("\"user\"") && !line.contains("\"assistant\""));
    }

    /// The drain logs the end mark before `on_result` (which logs the turn
    /// timing and may start a queued prompt), so the log reads `result`, end
    /// mark, next prompt; and emits it after the `result` on the same ordered
    /// channel, so the window stamps the result it already has.
    #[test]
    fn the_drain_logs_the_mark_before_on_result_and_emits_it_after_the_result() {
        let src = include_str!("sidecar/drain_line.rs").replace("\r\n", "\n");
        let mark = src.find("crate::runs::turn_marks::turn_end(crate::runs::turn_marks::now_ms(), None)").expect("the drain builds the mark");
        let logged = src[mark..].find("append_log(&log_buf, &format!(\"{}\\n\", end_mark)).await").expect("the drain logs the mark") + mark;
        let on_result = src.find("drain_result::on_result(").expect("on_result");
        assert!(mark < logged && logged < on_result, "the mark is logged before on_result");
        let result_out = src.find("deltas.emit(v, now);").expect("the result goes out");
        let mark_out = src.find("deltas.emit(m, now)").expect("the mark goes out");
        assert!(result_out < mark_out, "the mark goes out after the result");
    }
}
