//! App-wide configuration health: a fixed list of checks, each finding settings
//! that point at something gone (a deleted account, a model no longer listed, a
//! missing folder…). Nothing is stored: every scan recomputes the list, and only
//! the machine-local marks (`config_health_seen`, `config_health_dismissed`,
//! `config_health_seen_seeded`) are written. A scan runs on demand, after data
//! changes ([`request_scan`], debounced) and on the timers of [`triggers`]; each
//! one ends with the [`CHANGED_EVENT`] the UI listens to.
//!
//! - One file per check under [`checks`]; [`registry`] fixes their order.
//! - A check that fails becomes one `health_check_failed` issue; the others still run.
//! - Fixes follow the impact shape (`crate::impact`): `preview_config_health_fix`
//!   returns the plan, `config_health_fix` re-plans inside its transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

use crate::db::Db;
use crate::impact::ImpactPlan;

pub mod checks;
pub mod commands;
mod fixes;
mod marks;
pub mod triggers;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

/// Tauri event sent after every scan, with the counts the UI badges show.
pub const CHANGED_EVENT: &str = "config_health:changed";
/// Issue ids the user has already been shown (JSON string array).
pub const SEEN_KEY: &str = "config_health_seen";
/// Warn / info issue ids the user chose to hide (JSON string array).
pub const DISMISSED_KEY: &str = "config_health_dismissed";
/// "1" once the first scan has counted the warn / info issues already there as
/// seen, so widening the popup to every severity does not show them all at once.
pub const SEEDED_KEY: &str = "config_health_seen_seeded";

/// The issue a check that returned `Err` turns into.
const FAILED_CHECK: &str = "health_check_failed";
const FAILED_MESSAGE: &str = "configHealth.issue.health_check_failed";

/// One scan at a time, so the seen / dismissed prune never races a dismiss.
static SCAN_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warn,
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthEntity {
    pub kind: String,
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixAction {
    pub kind: String,
    pub label_key: String,
    pub impact: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthIssue {
    /// `"<check>:<entity id>"`, plus `:<qualifier>` when one entity can carry the
    /// issue more than once (engine, provider); stable across scans.
    pub id: String,
    pub check: String,
    pub severity: Severity,
    pub project_id: Option<String>,
    pub entity: HealthEntity,
    /// `configHealth.issue.<variant>`: the UI reads `.title` and `.impact` under it.
    pub message_key: String,
    pub params: BTreeMap<String, String>,
    pub fix: Option<FixAction>,
    /// Route of the setting to change.
    pub open_target: Option<String>,
}

impl HealthIssue {
    /// An issue of `check` about `entity`; `key` is the part of the id after the check name.
    pub(crate) fn new(check: &str, key: &str, severity: Severity, message_key: &str, entity: HealthEntity) -> Self {
        Self {
            id: format!("{check}:{key}"),
            check: check.to_string(),
            severity,
            project_id: None,
            entity,
            message_key: message_key.to_string(),
            params: BTreeMap::new(),
            fix: None,
            open_target: None,
        }
    }

    pub(crate) fn project(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    pub(crate) fn param(mut self, key: &str, value: impl Into<String>) -> Self {
        self.params.insert(key.to_string(), value.into());
        self
    }

    pub(crate) fn fix(mut self, kind: &str, label_key: &str, impact: bool) -> Self {
        self.fix = Some(FixAction { kind: kind.to_string(), label_key: label_key.to_string(), impact });
        self
    }

    pub(crate) fn open(mut self, target: impl Into<String>) -> Self {
        self.open_target = Some(target.into());
        self
    }
}

impl HealthEntity {
    pub(crate) fn new(kind: &str, id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { kind: kind.to_string(), id: id.into(), label: label.into() }
    }
}

#[async_trait]
pub trait Check: Send + Sync {
    fn name(&self) -> &'static str;
    async fn run(&self, db: &Db) -> Result<Vec<HealthIssue>, String>;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthReport {
    /// Dismissed warn / info issues are left out.
    pub issues: Vec<HealthIssue>,
    /// RFC 3339.
    pub scanned_at: String,
    /// Issues (any severity) the user has not been shown yet (`config_health_mark_seen`).
    pub new_issue_ids: Vec<String>,
}

/// Payload of [`CHANGED_EVENT`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthChanged {
    pub errors: usize,
    pub warns: usize,
    pub infos: usize,
    pub new_issue_ids: Vec<String>,
    /// The user asked for this scan (the UI then shows the result, not a popup).
    pub manual: bool,
}

impl HealthChanged {
    pub(crate) fn of(report: &HealthReport, manual: bool) -> Self {
        let count = |severity| report.issues.iter().filter(|i| i.severity == severity).count();
        Self {
            errors: count(Severity::Error),
            warns: count(Severity::Warn),
            infos: count(Severity::Info),
            new_issue_ids: report.new_issue_ids.clone(),
            manual,
        }
    }
}

/// What `config_health_fix` returns: the plan it applied and the scan after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixResult {
    pub issue_id: String,
    pub applied: ImpactPlan,
    pub report: HealthReport,
}

/// Every check, in the order the UI lists issues of the same severity.
pub fn registry() -> Vec<Box<dyn Check>> {
    checks::registry()
}

pub async fn scan(db: &Db) -> HealthReport {
    scan_with(db, &registry()).await
}

pub(crate) async fn scan_with(db: &Db, checks: &[Box<dyn Check>]) -> HealthReport {
    let started = Instant::now();
    let _guard = SCAN_LOCK.lock().await;
    let mut issues = Vec::new();
    let mut failed = Vec::new();
    for check in checks {
        match check.run(db).await {
            Ok(found) => issues.extend(found),
            Err(error) => {
                tracing::warn!(event = "config_health_check_failed", check = check.name(), %error);
                failed.push(check.name());
                issues.push(failed_issue(check.name(), &error));
            }
        }
    }
    let present: BTreeSet<String> = issues.iter().map(|i| i.id.clone()).collect();
    let mut marks = marks::prune(db, &present, &failed).await;
    issues.retain(|i| i.severity == Severity::Error || !marks.dismissed.contains(&i.id));
    issues.sort_by(|a, b| {
        (a.severity, &a.project_id, &a.check, &a.id).cmp(&(b.severity, &b.project_id, &b.check, &b.id))
    });
    marks::seed(db, &mut marks.seen, &issues).await;
    let new_issue_ids: Vec<String> =
        issues.iter().filter(|i| !marks.seen.contains(&i.id)).map(|i| i.id.clone()).collect();
    let report = HealthReport { issues, scanned_at: chrono::Utc::now().to_rfc3339(), new_issue_ids };
    let changed = HealthChanged::of(&report, false);
    tracing::info!(
        event = "config_health_scan",
        duration_ms = started.elapsed().as_millis() as u64,
        errors = changed.errors,
        warns = changed.warns,
        infos = changed.infos,
        failed = failed.len()
    );
    report
}

fn failed_issue(check: &str, error: &str) -> HealthIssue {
    HealthIssue::new(FAILED_CHECK, check, Severity::Info, FAILED_MESSAGE, HealthEntity::new("health_check", check, check))
        .param("check", check)
        .param("error", error)
}

/// Scan, then tell every window.
pub(crate) async fn scan_and_emit(app: &AppHandle, db: &Db, manual: bool) -> HealthReport {
    let report = scan(db).await;
    if let Err(error) = app.emit(CHANGED_EVENT, HealthChanged::of(&report, manual)) {
        tracing::warn!(event = "config_health_emit_failed", %error);
    }
    report
}

/// Ask for a scan soon (debounced): call after a write that may leave a setting
/// pointing at something gone.
pub fn request_scan(app: &AppHandle, reason: &str) {
    triggers::request(app, reason);
}

/// `(check, key)` of an issue id.
pub(crate) fn parse_id(issue_id: &str) -> Result<(&str, &str), String> {
    issue_id
        .split_once(':')
        .filter(|(check, key)| !check.is_empty() && !key.is_empty())
        .ok_or_else(|| format!("health_issue_invalid: {issue_id}"))
}

pub(crate) fn resolved(issue_id: &str) -> String {
    format!("issue_resolved: {issue_id} is no longer reported")
}

/// Hide a warn / info issue until it goes away. Errors stay.
pub(crate) async fn dismiss(db: &Db, issue_id: &str) -> Result<(), String> {
    let (check_name, key) = parse_id(issue_id)?;
    let checks = registry();
    if check_name == FAILED_CHECK {
        // Recreated by every scan while that check fails; nothing to re-run.
        if !checks.iter().any(|c| c.name() == key) {
            return Err(format!("health_issue_invalid: {issue_id}"));
        }
    } else {
        let check = checks
            .iter()
            .find(|c| c.name() == check_name)
            .ok_or_else(|| format!("health_issue_invalid: {issue_id}"))?;
        let issue = check
            .run(db)
            .await?
            .into_iter()
            .find(|i| i.id == issue_id)
            .ok_or_else(|| resolved(issue_id))?;
        if issue.severity == Severity::Error {
            return Err("health_issue_not_dismissable: errors cannot be dismissed".into());
        }
    }
    let _guard = SCAN_LOCK.lock().await;
    marks::add(db, DISMISSED_KEY, &[issue_id.to_string()]).await
}

/// Remember issues the UI has shown, so they are not "new" again.
pub(crate) async fn mark_seen(db: &Db, ids: &[String]) -> Result<(), String> {
    marks::validate_ids(ids)?;
    let _guard = SCAN_LOCK.lock().await;
    marks::add(db, SEEN_KEY, ids).await
}
