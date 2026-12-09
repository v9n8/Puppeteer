//! TR-06: whether a session's last turn was blocked by its plan quota, and
//! when that quota resets. The drain feeds every stream event to [`observe`];
//! at the sidecar's exit `limit_resume` takes the facts ([`take`]) and asks
//! [`detect`] for the reset time. No reset time anywhere means no offer and
//! no arm: the app never guesses one.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use chrono::{DateTime, Utc};
use serde_json::Value;

/// What the stream of one run said about its quota, newest event first.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Observed {
    /// Claude: the newest `rate_limit_event` has status `rejected`.
    pub rejected: bool,
    /// Its `resetsAt`.
    pub rejected_reset: Option<DateTime<Utc>>,
    /// Claude: the turn's error `result` is a usage-limit message.
    pub text_limit: bool,
    /// The `|<epoch>` suffix of that message.
    pub text_reset: Option<DateTime<Utc>>,
    /// Codex: the sidecar marked the failed turn `limit_blocked`.
    pub codex_blocked: bool,
    /// The "Try again at …" time the sidecar parsed (`limit_resets_at`).
    pub codex_reset: Option<DateTime<Utc>>,
}

impl Observed {
    pub fn blocked(&self) -> bool {
        self.rejected || self.text_limit || self.codex_blocked
    }
}

/// The plan window the budget guard reads for the run's account.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Window {
    /// The window is spent: ≥ 100 % or the plan says blocked (not rolled over).
    pub full: bool,
    /// The guard's block tier is reached (`BudgetStatus::is_over`).
    pub is_over: bool,
    pub reset: Option<DateTime<Utc>>,
}

type Facts = Mutex<HashMap<String, Observed>>;

fn facts() -> &'static Facts {
    static FACTS: OnceLock<Facts> = OnceLock::new();
    FACTS.get_or_init(Default::default)
}

/// Feed one stream event of `run_id`. Only `rate_limit_event` and `result`
/// change anything; every other line returns before taking the lock.
pub fn observe(run_id: &str, engine: &str, v: &Value) {
    let kind = v.get("type").and_then(Value::as_str);
    if kind != Some("rate_limit_event") && kind != Some("result") {
        return;
    }
    let mut map = facts().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(run_id.to_string()).or_default();
    apply(entry, engine, v);
}

/// The facts of `run_id`, forgotten here.
pub fn take(run_id: &str) -> Option<Observed> {
    facts().lock().unwrap_or_else(|e| e.into_inner()).remove(run_id)
}

/// [`observe`] on one run's facts (pure, for tests).
pub fn apply(o: &mut Observed, engine: &str, v: &Value) {
    match v.get("type").and_then(Value::as_str) {
        Some("rate_limit_event") => {
            let Some(info) = v.get("rate_limit_info").and_then(Value::as_object) else { return };
            let status = info.get("status").and_then(Value::as_str).unwrap_or_default();
            // A later `allowed` (or warning) event lifts an earlier rejection.
            o.rejected = status.to_ascii_lowercase().contains("reject");
            o.rejected_reset = if o.rejected {
                info.get("resetsAt").or_else(|| info.get("resets_at")).and_then(instant)
            } else {
                None
            };
        }
        Some("result") => {
            let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            if !is_error {
                // A turn that ended well: whatever blocked an earlier one is gone.
                *o = Observed::default();
                return;
            }
            if engine == "codex" {
                o.codex_blocked = v.get("limit_blocked").and_then(Value::as_bool).unwrap_or(false);
                o.codex_reset = v.get("limit_resets_at").and_then(instant);
            } else {
                let text = result_text(v);
                o.text_limit = is_usage_limit_text(&text);
                o.text_reset = if o.text_limit { epoch_suffix(&text) } else { None };
            }
        }
        _ => {}
    }
}

/// The reset instant of a blocked turn, or `None` (not blocked, or blocked
/// with no time anywhere). Claude: the rejected event's `resetsAt`, then the
/// message's epoch, then the spent window. Codex: the spent window first, then
/// the parsed "Try again at". A session `quota_stop` stopped: its over window.
pub fn detect(o: &Observed, engine: &str, end_reason: Option<&str>, window: Option<&Window>) -> Option<DateTime<Utc>> {
    let spent = window.filter(|w| w.full).and_then(|w| w.reset);
    let found = if engine == "codex" {
        o.codex_blocked.then(|| spent.or(o.codex_reset)).flatten()
    } else if o.rejected {
        o.rejected_reset.or(o.text_reset).or(spent)
    } else if o.text_limit {
        o.text_reset.or(spent)
    } else {
        None
    };
    found.or_else(|| {
        (end_reason == Some(crate::runs::quota_stop::END_REASON))
            .then(|| window.filter(|w| w.is_over || w.full).and_then(|w| w.reset))
            .flatten()
    })
}

/// The text of an error `result`: its `result` string, else its `errors`.
fn result_text(v: &Value) -> String {
    if let Some(s) = v.get("result").and_then(Value::as_str) {
        return s.to_string();
    }
    v.get("errors")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn is_usage_limit_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("usage limit reached") || lower.contains("hit your limit")
}

/// `…|1760000000`: the reset as epoch seconds after the last `|`.
fn epoch_suffix(text: &str) -> Option<DateTime<Utc>> {
    let tail = text.rsplit_once('|')?.1.trim();
    if tail.len() != 10 || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    DateTime::from_timestamp(tail.parse().ok()?, 0)
}

/// An instant given as epoch seconds / milliseconds or an RFC 3339 string.
fn instant(v: &Value) -> Option<DateTime<Utc>> {
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc));
    }
    let raw = v.as_i64().or_else(|| v.as_f64().map(|n| n as i64))?;
    let ms = if raw > 1_000_000_000_000 { raw } else { raw * 1000 };
    DateTime::from_timestamp_millis(ms)
}
