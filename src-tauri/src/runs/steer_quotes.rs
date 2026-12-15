//! Quotes of a steer, held from the write until the engine's verdict.
//!
//! A normal send saves its quotes (`runs::quotes`) at once: its prompt is
//! logged when it goes out. A steer is logged only when the engine takes it
//! (`steer_outcome::on_report`), and may be refused or answered after its
//! sender stopped waiting. So `steer_run` registers the steer's validated
//! quotes here under its effective id before writing it, and the taken report
//! saves them, then logs the record naming the set. A refusal, a failed write
//! or the run's teardown drops them unsaved. Lives in the run's `TurnGate`:
//! a report from another spawn of the run finds nothing here.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::Mutex;

use crate::db::Db;
use crate::runs::generation::RegistryGen;
use crate::runs::quotes::{self, QuoteInput};
use crate::runs::{LogBuf, RunRegistry, TurnGate};

/// A steer's quotes waiting for its verdict, with the database to save them in.
pub(crate) struct PendingQuotes {
    quote_set: String,
    quotes: Vec<QuoteInput>,
    db: Db,
}

#[derive(Default)]
pub struct SteerQuotes {
    /// Steers handed to the sidecar with quotes, by steer id; until their verdict or the run's teardown.
    pending: HashMap<String, PendingQuotes>,
    /// Steer ids whose taken record was logged, and the set it names: a repeat report logs nothing.
    taken: HashMap<String, Option<String>>,
}

impl SteerQuotes {
    /// The set is pending or named by a logged steer of this spawn.
    fn holds_set(&self, set: &str) -> bool {
        self.pending.values().any(|p| p.quote_set == set) || self.taken.values().any(|s| s.as_deref() == Some(set))
    }
}

/// Validated quotes and the set to ask for: None when nothing survives
/// `quotes::kept`. The requested set is kept when it is a UUID with no
/// `run_quotes` row for this run; else a new UUID.
pub(crate) async fn candidate(db: &Db, run_id: &str, requested: Option<&str>, quotes: Vec<QuoteInput>) -> Option<(String, Vec<QuoteInput>)> {
    let kept = quotes::kept(quotes);
    if kept.is_empty() {
        return None;
    }
    let requested = requested.and_then(|s| uuid::Uuid::parse_str(s).ok()).map(|u| u.to_string());
    let set = match requested {
        Some(set) if !set_in_use(db, run_id, &set).await => set,
        _ => uuid::Uuid::new_v4().to_string(),
    };
    Some((set, kept))
}

/// Rows of `set` exist for the run already. A failed read counts as in use.
async fn set_in_use(db: &Db, run_id: &str, set: &str) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT 1 FROM run_quotes WHERE run_id = ? AND quote_set = ? LIMIT 1")
        .bind(run_id)
        .bind(set)
        .fetch_optional(db)
        .await
        .map_or(true, |row| row.is_some())
}

/// Steer id `id` already names a steer of this spawn (quotes pending, or
/// logged as taken): a new steer under it would be taken for that one.
pub(crate) fn id_in_use(gate: &TurnGate, id: &str) -> bool {
    gate.steer_quotes.pending.contains_key(id) || gate.steer_quotes.taken.contains_key(id)
}

/// Under the registry lock, right after `steer_outcome::expect`: holds the
/// quotes of steer `steer_id` until its verdict. A set already pending or
/// named in this gate is replaced by a new one. Returns the set registered.
pub(crate) fn register(gate: &mut TurnGate, steer_id: &str, candidate: (String, Vec<QuoteInput>), db: &Db) -> String {
    let (mut quote_set, quotes) = candidate;
    let held = &mut gate.steer_quotes;
    if held.holds_set(&quote_set) {
        quote_set = uuid::Uuid::new_v4().to_string();
    }
    held.pending.insert(steer_id.to_string(), PendingQuotes { quote_set: quote_set.clone(), quotes, db: db.clone() });
    quote_set
}

/// Drops the quotes of steer `steer_id`, which will not be logged: refused, or never written.
pub(crate) fn forget(gate: &mut TurnGate, steer_id: &str) {
    gate.steer_quotes.pending.remove(steer_id);
}

/// What a taken report logged.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Logged {
    /// Steer already logged: nothing written.
    Repeat,
    /// The record was logged, naming this set (None: no quotes saved).
    Line(Option<String>),
}

/// Logs the record of a steer the engine took (report of the drain of
/// `generation`), once per id: claims the id and takes its quotes under the
/// lock, saves them with no lock held, then pushes the record — naming the set
/// only when rows were saved — to the log and to the open windows.
pub(crate) async fn log_taken(
    registry: &RunRegistry,
    run_id: &str,
    generation: u64,
    log_buf: &Arc<Mutex<LogBuf>>,
    id: Option<&str>,
    report: &Value,
) -> Logged {
    let pending = {
        let mut reg = registry.lock().await;
        match (id, reg.own_mut(run_id, generation)) {
            (Some(id), Some(handle)) => {
                let held = &mut handle.turn_gate.steer_quotes;
                if held.taken.contains_key(id) {
                    return Logged::Repeat;
                }
                held.taken.insert(id.to_string(), None);
                held.pending.remove(id)
            }
            _ => None,
        }
    };
    let set = match pending {
        Some(p) => save(run_id, id.unwrap_or_default(), p).await,
        None => None,
    };
    let line = steered_record(report, set.as_deref());
    log_buf.lock().await.push_str(&line);
    crate::runs::live_records::push_prompt(run_id, &line);
    Logged::Line(set)
}

/// Saves a taken steer's quotes; the set when rows were saved. A failure costs
/// the cards, not the steer: it is logged as plain text and stays taken, and
/// nothing is written to the engine again.
async fn save(run_id: &str, steer_id: &str, p: PendingQuotes) -> Option<String> {
    let error = match quotes::save(&p.db, run_id, &p.quote_set, p.quotes).await {
        Ok(n) if n > 0 => return Some(p.quote_set),
        Ok(_) => "no rows saved".to_string(),
        Err(e) => e,
    };
    tracing::warn!(event = "steer_quotes_save_failed", run_id = %run_id, steer_id = %steer_id, quote_set = %p.quote_set, error = %error);
    None
}

/// Records the set the taken record of `steer_id` names, for its sender.
pub(crate) fn note_named(gate: &mut TurnGate, steer_id: &str, set: Option<String>) {
    gate.steer_quotes.taken.insert(steer_id.to_string(), set);
}

/// The set the taken record of `steer_id` names (read by `steer_run` after `Taken`).
pub(crate) async fn named(registry: &RunRegistry, run_id: &str, generation: u64, steer_id: &str) -> Option<String> {
    let reg = registry.lock().await;
    reg.own(run_id, generation)?.turn_gate.steer_quotes.taken.get(steer_id).cloned().flatten()
}

/// The log record of a taken steer (`steered_log_line`), with the steer's id
/// when the report has one and the quote set when rows were saved for it.
pub(crate) fn steered_record(report: &Value, quote_set: Option<&str>) -> String {
    let line = crate::commands::runs::steered_log_line(report);
    let Ok(mut v) = serde_json::from_str::<Value>(line.trim_end()) else { return line };
    if let Some(id) = report.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        v["steer_id"] = Value::from(id);
    }
    if let Some(set) = quote_set {
        v["quote_set"] = Value::from(set);
    }
    format!("{v}\n")
}

#[cfg(test)]
#[path = "steer_quotes_tests.rs"]
pub(crate) mod tests;
#[cfg(test)]
#[path = "steer_quotes_late_tests.rs"]
mod late_tests;
#[cfg(test)]
#[path = "fork_steer_quotes_tests.rs"]
mod fork_tests;
