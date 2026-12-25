//! What an operation will do to the things that depend on its target, shown
//! before it runs. Each operation that moves, clears or pauses other records
//! follows one shape, so the user confirms exactly what gets applied:
//!
//! - `plan_<op>(conn: &mut SqliteConnection, target) -> Result<ImpactPlan, String>`
//!   only reads; the `preview_<op>` command returns its plan to the UI.
//! - The write command takes `expected_fingerprint: Option<String>`, opens
//!   `db.begin()`, calls the same `plan_<op>(&mut tx, …)`, then
//!   [`ensure_applicable`]`(&plan, expected.as_deref())?`, applies, commits,
//!   returns the plan and calls [`notify_applied`].
//!
//! A plan that changed between preview and apply (another window, a run that
//! started) fails with `impact_changed:` and writes nothing; the UI previews
//! again.
// No caller until the operations are wired to it; drop once one is.
#![allow(dead_code)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

/// Tauri event sent after an operation that did not come from the desktop UI
/// changed dependent records, so the desktop can tell the user.
pub const APPLIED_EVENT: &str = "impact:applied";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactKind {
    Project,
    Run,
    Schedule,
    Worker,
    Setting,
    Thread,
    Account,
    McpServer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImpactAction {
    /// Re-pointed to another value (labels, not ids).
    Move { from: String, to: String },
    /// Reference cleared: follows the next level.
    Clear,
    /// Link removed, nothing replaces it.
    Unbind,
    /// Automation paused.
    Pause,
    /// Blocks the whole operation (e.g. a live run).
    Refuse { reason_key: String },
    /// Nothing changes, but the user should know.
    Notice { reason_key: String },
}

/// Where the operation came from: only the desktop UI showed the plan first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Desktop,
    Remote,
    Mcp,
    Import,
    Sync,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactItem {
    pub kind: ImpactKind,
    pub id: String,
    pub label: String,
    pub project_id: Option<String>,
    pub action: ImpactAction,
    pub detail_key: Option<String>,
    pub params: BTreeMap<String, String>,
}

impl ImpactItem {
    pub fn new(kind: ImpactKind, id: impl Into<String>, label: impl Into<String>, action: ImpactAction) -> Self {
        Self {
            kind,
            id: id.into(),
            label: label.into(),
            project_id: None,
            action,
            detail_key: None,
            params: BTreeMap::new(),
        }
    }

    pub fn project(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    pub fn detail(mut self, key: impl Into<String>) -> Self {
        self.detail_key = Some(key.into());
        self
    }

    pub fn param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactPlan {
    pub op: String,
    pub target_label: String,
    pub items: Vec<ImpactItem>,
    pub blocked: bool,
    pub fingerprint: String,
    pub restore_note: bool,
}

impl ImpactPlan {
    pub fn new(op: impl Into<String>, target_label: impl Into<String>) -> Self {
        Self {
            op: op.into(),
            target_label: target_label.into(),
            items: Vec::new(),
            blocked: false,
            fingerprint: fingerprint(&[]),
            restore_note: false,
        }
    }

    pub fn push(&mut self, item: ImpactItem) {
        self.items.push(item);
    }

    /// The target goes to the Trash, but restoring it will not undo these items.
    pub fn restore_note(mut self, on: bool) -> Self {
        self.restore_note = on;
        self
    }

    /// Sets `blocked` and `fingerprint` from the items; call after the last push.
    pub fn finish(mut self) -> Self {
        self.blocked = self.items.iter().any(|item| matches!(item.action, ImpactAction::Refuse { .. }));
        self.fingerprint = fingerprint(&self.items);
        self
    }
}

/// Stable hash of the items, independent of their order.
/// Each item as JSON (struct field order, sorted `params`), sorted and joined by
/// newlines, then SHA-256 in lowercase hex. The UI test recomputes it the same way.
pub fn fingerprint(items: &[ImpactItem]) -> String {
    let mut lines: Vec<String> = items
        .iter()
        // Only strings and string-keyed maps: serialising cannot fail.
        .map(|item| serde_json::to_string(item).expect("impact items always serialise"))
        .collect();
    lines.sort();
    hex::encode(Sha256::digest(lines.join("\n").as_bytes()))
}

/// `None` (a caller that never previewed) always passes.
pub fn check_fingerprint(plan: &ImpactPlan, expected: Option<&str>) -> Result<(), String> {
    match expected {
        Some(expected) if expected != plan.fingerprint => {
            Err("impact_changed: the affected items changed since the preview".into())
        }
        _ => Ok(()),
    }
}

/// [`check_fingerprint`], then refuse a blocked plan: the write commands call
/// this inside their transaction before changing anything.
pub fn ensure_applicable(plan: &ImpactPlan, expected: Option<&str>) -> Result<(), String> {
    check_fingerprint(plan, expected)?;
    if !plan.blocked {
        return Ok(());
    }
    let reasons: Vec<&str> = plan
        .items
        .iter()
        .filter_map(|item| match &item.action {
            ImpactAction::Refuse { reason_key } => Some(reason_key.as_str()),
            _ => None,
        })
        .collect();
    Err(format!("impact_blocked: {}", reasons.join(", ")))
}

/// The desktop UI already showed the plan; any other origin gets a toast.
pub fn should_emit(origin: Origin) -> bool {
    origin != Origin::Desktop
}

fn applied_payload(plan: &ImpactPlan) -> serde_json::Value {
    serde_json::json!({
        "op": plan.op,
        "target_label": plan.target_label,
        "count": plan.items.len(),
        "items": plan.items,
    })
}

/// Call after the write committed. Always logs; tells the desktop only when the
/// user did not already confirm the plan there.
pub fn notify_applied(app: &AppHandle, origin: Origin, plan: &ImpactPlan) {
    tracing::info!(event = "impact_applied", op = %plan.op, count = plan.items.len(), origin = ?origin);
    if !should_emit(origin) {
        return;
    }
    if let Err(error) = app.emit(APPLIED_EVENT, applied_payload(plan)) {
        tracing::warn!(event = "impact_applied_emit_failed", op = %plan.op, %error);
    }
}

#[cfg(test)]
mod tests;
