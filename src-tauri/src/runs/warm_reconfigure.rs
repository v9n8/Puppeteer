//! A warm Claude process (`warm_idle`) told to switch model, effort or
//! permission mode before it takes the session's next message (QĐ-11). The
//! sidecar applies the change with the SDK's own setters and answers
//! `_puppeteer_reconfigured`, or refuses (`_puppeteer_reconfigure_refused`)
//! what a running CLI cannot take. A refusal, an error or no answer within
//! [`REPLY_WAIT`] means the process is closed and a new one spawned with the
//! new settings: a turn never runs on the old ones.
//!
//! One change at a time per process, so the waiter is keyed by generation. A
//! reply nobody waits for (late, after the wait ran out) is ignored: that
//! process is already being closed.

use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::sync::oneshot;

use crate::runs::stdin_writer::SidecarInput;

/// How long the resume waits for the sidecar's answer.
pub const REPLY_WAIT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(5) };

pub const APPLIED: &str = "_puppeteer_reconfigured";
pub const REFUSED: &str = "_puppeteer_reconfigure_refused";

/// The settings that differ from the process' spawn; None: unchanged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The SDK permission mode, ceiling-resolved by the resume.
    pub mode: Option<String>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.model.is_none() && self.effort.is_none() && self.mode.is_none()
    }

    /// The stdin line: only the fields that change.
    pub fn line(&self) -> String {
        let mut line = Map::new();
        line.insert("type".into(), json!("reconfigure"));
        for (field, value) in [("model", &self.model), ("effort", &self.effort), ("permissionMode", &self.mode)] {
            if let Some(value) = value {
                line.insert(field.into(), json!(value));
            }
        }
        Value::Object(line).to_string()
    }
}

type Waiters = HashMap<u64, oneshot::Sender<Result<(), String>>>;

fn waiters() -> MutexGuard<'static, Waiters> {
    static WAITERS: OnceLock<StdMutex<Waiters>> = OnceLock::new();
    WAITERS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A change was sent to `generation` and its answer is awaited.
#[cfg(test)]
pub fn pending(generation: u64) -> bool {
    waiters().contains_key(&generation)
}

/// Writes `change` to the process of `generation` and waits for its answer.
/// Ok: applied. Err: refused, not written, or no answer in time.
pub async fn apply(input: &SidecarInput, generation: u64, change: &Change) -> Result<(), String> {
    let (tx, rx) = oneshot::channel();
    // Before the write, so a quick answer finds its waiter.
    waiters().insert(generation, tx);
    let outcome = match input.send(format!("{}\n", change.line())).await {
        Err(e) => Err(e),
        Ok(_) => match tokio::time::timeout(REPLY_WAIT, rx).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err("the answer was dropped".to_string()),
            Err(_) => Err(format!("no answer in {} ms", REPLY_WAIT.as_millis())),
        },
    };
    waiters().remove(&generation);
    outcome
}

/// The drain of `generation` read the sidecar's answer (`kind` is
/// [`APPLIED`] or [`REFUSED`]).
pub fn on_reply(generation: u64, kind: &str, line: &Value) {
    let Some(tx) = waiters().remove(&generation) else {
        tracing::info!(event = "warm_reconfigure_late", generation, kind);
        return;
    };
    let answer = if kind == APPLIED {
        Ok(())
    } else {
        Err(line.get("reason").and_then(Value::as_str).unwrap_or("refused").to_string())
    };
    let _ = tx.send(answer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_carries_only_what_changes() {
        let change = Change { model: Some("sonnet".into()), effort: None, mode: Some("plan".into()) };
        let line: Value = serde_json::from_str(&change.line()).unwrap();
        assert_eq!(line, json!({ "type": "reconfigure", "model": "sonnet", "permissionMode": "plan" }));
        assert!(Change::default().is_empty());
    }

    #[test]
    fn a_reply_nobody_waits_for_is_ignored() {
        on_reply(u64::MAX, APPLIED, &json!({ "type": APPLIED }));
        assert!(!pending(u64::MAX));
    }
}
