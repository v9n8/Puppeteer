//! Tauri commands of Settings › Routing, and the 👍 / 👎 of the result cards.

use std::collections::HashMap;

use serde::Serialize;
use tauri::{Emitter, State};

use super::calibration::{self, AccountK};
use super::cost::{self, TierCost};
use super::feedback::{self, Rating};
use super::report::{self, Report};
use super::update::manual::{self, Reset, RoutingTable, Saved};
use super::update::{self, Notice, Policies, Recomputed};
use crate::db::Db;

/// The routing report of the last 7 or 30 days.
#[tauri::command]
pub async fn get_routing_report(db: State<'_, Db>, days: u32) -> Result<Report, String> {
    report::load(db.inner(), days).await
}

/// One report line's cost per accepted result, keyed like `report::Group`
/// (engine, task kind, model label, effort) so the table joins the two.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GroupCost {
    pub engine: String,
    pub task_kind: String,
    pub model: String,
    pub effort: String,
    pub chains: u32,
    pub resolved: u32,
    pub accepted: u32,
    /// Measured list-price USD of the resolved chains.
    pub cost_usd: f64,
    pub cost_per_accepted: Option<f64>,
    /// Rounds of the resolved chains per accepted result; 1.0 = right first time.
    pub rounds_per_accepted: Option<f64>,
    pub coverage_pct: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RoutingCosts {
    pub groups: Vec<GroupCost>,
    pub calibration: Vec<AccountK>,
}

/// The report lines' costs, in a stable order (engine, kind, model, effort).
fn group_lines(costs: HashMap<(String, String, String, String), TierCost>) -> Vec<GroupCost> {
    let mut lines: Vec<GroupCost> = costs
        .into_iter()
        .map(|((engine, task_kind, model, effort), c)| GroupCost {
            engine,
            task_kind,
            model,
            effort,
            chains: c.chains,
            resolved: c.resolved,
            accepted: c.accepted,
            cost_usd: c.cost_usd,
            cost_per_accepted: c.cost_per_accepted(),
            rounds_per_accepted: (c.accepted > 0).then(|| f64::from(c.rows) / f64::from(c.accepted)),
            coverage_pct: c.coverage_pct(),
        })
        .collect();
    lines.sort_by(|a, b| (&a.engine, &a.task_kind, &a.model, &a.effort).cmp(&(&b.engine, &b.task_kind, &b.model, &b.effort)));
    lines
}

/// The cost per accepted result of each report line of the last 7 or 30
/// days (the report's window), and every account's plan-window calibration.
#[tauri::command]
pub async fn get_routing_costs(db: State<'_, Db>, days: u32) -> Result<RoutingCosts, String> {
    if !report::PERIODS.contains(&days) {
        return Err(format!("days must be one of {:?}", report::PERIODS));
    }
    let now = chrono::Utc::now();
    let since = (now - chrono::Duration::days(i64::from(days))).to_rfc3339();
    let rows = cost::load(db.inner(), &since).await?;
    Ok(RoutingCosts {
        groups: group_lines(cost::group_costs(&rows)),
        calibration: calibration::load(db.inner(), now).await?,
    })
}

/// "Update now": recompute the policy, skipping the once-a-day gates.
#[tauri::command]
pub async fn recompute_routing_policy(app: tauri::AppHandle) -> Result<Recomputed, String> {
    update::recompute_and_notify(&app, true).await
}

/// "Go back to this version": the new version's number, and the windows reload.
#[tauri::command]
pub async fn revert_routing_policy(app: tauri::AppHandle, db: State<'_, Db>, version: i64) -> Result<i64, String> {
    let created = update::revert(db.inner(), version).await?;
    announce(&app, created);
    Ok(created)
}

/// Every policy version, newest first, and the pending proposal.
#[tauri::command]
pub async fn list_routing_policies(db: State<'_, Db>) -> Result<Policies, String> {
    update::list(db.inner()).await
}

/// The automatic version not yet announced, once.
#[tauri::command]
pub async fn take_routing_notice(db: State<'_, Db>) -> Result<Option<Notice>, String> {
    update::take_notice(db.inner()).await
}

/// The current routing table, with the choices that are on now.
#[tauri::command]
pub async fn get_routing_table(db: State<'_, Db>) -> Result<RoutingTable, String> {
    manual::get(db.inner()).await
}

/// Save the user's own table: a `manual` version when it changed, automatic updates off.
#[tauri::command]
pub async fn save_routing_table(app: tauri::AppHandle, db: State<'_, Db>, table: serde_json::Value) -> Result<Saved, String> {
    let saved = manual::save(db.inner(), table).await?;
    if saved.created {
        announce(&app, saved.version);
    }
    Ok(saved)
}

/// "Reset to the app's table": a `reset` version when it differs, automatic updates on.
#[tauri::command]
pub async fn reset_routing_table(app: tauri::AppHandle, db: State<'_, Db>) -> Result<Reset, String> {
    let reset = manual::reset(db.inner()).await?;
    if reset.created {
        announce(&app, reset.version);
    }
    Ok(reset)
}

/// Open windows reload the table and the version log.
pub(crate) fn announce(app: &tauri::AppHandle, version: i64) {
    tracing::info!(event = "routing_policy_updated", version);
    if let Err(e) = app.emit(update::UPDATED_EVENT, serde_json::json!({ "version": version })) {
        tracing::warn!(event = "routing_policy_updated_emit_failed", version, error = %e);
    }
}

/// The ratings a run's result cards show: its ended sub-agents and workers.
#[tauri::command]
pub async fn get_routing_feedback(db: State<'_, Db>, run_id: String) -> Result<Vec<Rating>, String> {
    feedback::of_run(db.inner(), &run_id).await
}

/// 👍 (`1`) / 👎 (`-1`) on one sub-agent or worker of the run; `0` removes it.
#[tauri::command]
pub async fn set_routing_feedback(
    db: State<'_, Db>,
    run_id: String,
    tool_use_id: Option<String>,
    worker_run_id: Option<String>,
    value: i64,
) -> Result<(), String> {
    feedback::set(db.inner(), &run_id, tool_use_id.as_deref(), worker_run_id.as_deref(), value).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(engine: &str, kind: &str, model: &str, effort: &str) -> (String, String, String, String) {
        (engine.into(), kind.into(), model.into(), effort.into())
    }

    #[test]
    fn a_report_line_gets_its_cost_per_accepted_result_and_rounds() {
        let sonnet = TierCost { chains: 11, resolved: 10, accepted: 8, rows: 12, rechecks: 1, cost_usd: 4.0, covered_rows: 13 };
        let codex = TierCost { chains: 2, resolved: 1, rows: 1, ..TierCost::default() };
        let lines = group_lines(HashMap::from([
            (key("codex", "implement", "gpt-5", "high"), codex),
            (key("claude", "test", "sonnet", "medium"), sonnet),
        ]));
        assert_eq!(lines.len(), 2);
        let l = &lines[0];
        assert_eq!((l.engine.as_str(), l.task_kind.as_str(), l.model.as_str(), l.effort.as_str()), ("claude", "test", "sonnet", "medium"));
        assert_eq!((l.chains, l.resolved, l.accepted), (11, 10, 8));
        assert_eq!(l.cost_per_accepted, Some(0.5));
        assert_eq!(l.rounds_per_accepted, Some(1.5));
        assert_eq!(l.coverage_pct, 100);
        let c = &lines[1];
        assert_eq!(c.engine, "codex");
        assert_eq!((c.cost_per_accepted, c.rounds_per_accepted), (None, None), "nothing accepted yet");
        assert_eq!(c.coverage_pct, 0);
    }

    #[test]
    fn going_back_tells_the_windows() {
        let src = include_str!("commands.rs");
        let start = src.find("pub async fn revert_routing_policy").expect("revert command");
        let end = start + src[start..].find("#[tauri::command]").expect("next command");
        let body = &src[start..end];
        assert!(body.contains("app: tauri::AppHandle"), "{body}");
        assert!(body.contains("announce(&app,"), "{body}");
    }

    #[test]
    fn the_phone_cannot_read_or_edit_the_table() {
        use crate::remote::command::is_allowed_action;
        for command in ["get_routing_table", "save_routing_table", "reset_routing_table"] {
            assert!(!is_allowed_action(command), "{command}");
        }
    }
}
