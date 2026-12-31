//! One file per check: the check itself, its fix when it has one
//! (`plan_fix` / `apply_fix`, dispatched by `fixes.rs`), and its tests.
//! Message and fix keys are written out in each file so the UI's i18n test can
//! find them (`configHealth.issue.<variant>`, `configHealth.fix.<kind>`).
//! Trashed projects (`deleted_at`) are skipped: they cannot run.

use sqlx::SqliteConnection;

use super::Check;
use crate::commands::models::ModelCaches;
use crate::impact::{ImpactAction, ImpactItem, ImpactKind, ImpactPlan};
use crate::model_policy::{self, EnabledModels};

pub mod account_default_unhealthy;
pub mod account_project_pin_missing;
pub mod account_run_pin_missing;
pub mod cloud_project_unbound;
pub mod dangling_project_ref;
pub mod effort_project_unsupported;
pub mod engine_project_override_unavailable;
pub mod git_project_default_ambiguous;
pub mod mcp_command_missing;
pub mod mcp_source_gone;
pub mod model_project_default_unlisted;
pub mod model_project_list_empty;
pub mod project_folder_missing;
pub mod schedule_engine_unavailable;
pub mod schedule_paused;
pub mod style_default_missing;

pub(crate) const ENGINES: [&str; 2] = ["claude", "codex"];

pub(crate) fn registry() -> Vec<Box<dyn Check>> {
    vec![
        Box::new(account_project_pin_missing::AccountProjectPinMissing),
        Box::new(account_run_pin_missing::AccountRunPinMissing),
        Box::new(account_default_unhealthy::AccountDefaultUnhealthy),
        Box::new(git_project_default_ambiguous::GitProjectDefaultAmbiguous),
        Box::new(cloud_project_unbound::CloudProjectUnbound),
        Box::new(model_project_default_unlisted::ModelProjectDefaultUnlisted),
        Box::new(model_project_list_empty::ModelProjectListEmpty),
        Box::new(engine_project_override_unavailable::EngineProjectOverrideUnavailable),
        Box::new(style_default_missing::StyleDefaultMissing),
        Box::new(effort_project_unsupported::EffortProjectUnsupported),
        Box::new(project_folder_missing::ProjectFolderMissing),
        Box::new(schedule_paused::SchedulePaused),
        Box::new(schedule_engine_unavailable::ScheduleEngineUnavailable),
        Box::new(mcp_command_missing::McpCommandMissing),
        Box::new(mcp_source_gone::McpSourceGone),
        Box::new(dangling_project_ref::DanglingProjectRef),
    ]
}

/// `engine` when it is one of [`ENGINES`]; table and column names are built
/// from the returned literal only.
pub(crate) fn engine(raw: &str) -> Option<&'static str> {
    ENGINES.iter().copied().find(|e| *e == raw)
}

/// `"<id>:<qualifier>"` keys (one project, one engine / provider).
pub(crate) fn split_key(key: &str) -> Option<(&str, &str)> {
    key.split_once(':').filter(|(id, q)| !id.is_empty() && !q.is_empty())
}

/// Route of a project settings section (`src/lib/projectSections.ts`).
pub(crate) fn project_route(project_id: &str, section: &str) -> String {
    format!("/projects/{project_id}/settings?section={section}")
}

pub(crate) fn db_error(error: sqlx::Error) -> String {
    error.to_string()
}

/// Live projects with at least `min` linked accounts in `link_table` whose
/// default (`projects.<default_column>`, `project_git_accounts`) is unset or
/// outside that set: `(id, name, linked count)`. Names come from literals only.
pub(crate) async fn projects_without_link_default(
    db: &crate::db::Db,
    link_table: &str,
    default_column: &str,
    min: i64,
) -> Result<Vec<(String, String, i64)>, String> {
    sqlx::query_as(&format!(
        "SELECT p.id, p.name, (SELECT COUNT(*) FROM {link_table} l WHERE l.project_id = p.id) AS n \
         FROM projects p WHERE p.deleted_at IS NULL \
         AND (SELECT COUNT(*) FROM {link_table} l WHERE l.project_id = p.id) >= ? \
         AND (p.{default_column} IS NULL OR p.{default_column} NOT IN \
              (SELECT l.account_id FROM {link_table} l WHERE l.project_id = p.id)) \
         ORDER BY p.name"
    ))
    .bind(min)
    .fetch_all(db)
    .await
    .map_err(db_error)
}

/// Whether a model list can be judged: while it scans or before its first
/// good scan, a missing model proves nothing.
#[derive(Debug, PartialEq)]
pub(crate) enum CatalogState {
    Scanning,
    Absent,
    Ready(Vec<String>),
}

pub(crate) fn catalog_state(caches: &ModelCaches, engine: &str, key: &str) -> CatalogState {
    let map = match engine {
        "claude" => &caches.claude,
        "codex" => &caches.codex,
        _ => return CatalogState::Absent,
    };
    match map.get(key) {
        None => CatalogState::Absent,
        Some(entry) if entry.scanning.is_some() => CatalogState::Scanning,
        Some(entry) if entry.refreshed_at.is_none() => CatalogState::Absent,
        Some(_) => CatalogState::Ready(caches.models(engine, key).into_iter().map(|m| m.value).collect()),
    }
}

/// The catalog a project's runs of `engine` use: its pinned account's, else
/// the engine's active source.
pub(crate) fn catalog_key<'a>(caches: &'a ModelCaches, engine: &str, pinned: Option<&'a str>) -> &'a str {
    match pinned.map(str::trim).filter(|p| !p.is_empty()) {
        Some(pinned) => pinned,
        None if engine == "codex" => &caches.codex_active_key,
        None => &caches.claude_active_key,
    }
}

/// The models a project's runs of `engine` may pick (catalog, minus what
/// Settings › Model and the project's own list turn off), or `None` while that
/// catalog cannot be judged.
pub(crate) fn project_models(
    caches: &ModelCaches,
    global: &EnabledModels,
    own_list: Option<&str>,
    engine: &str,
    pinned: Option<&str>,
) -> Option<Vec<String>> {
    let CatalogState::Ready(ids) = catalog_state(caches, engine, catalog_key(caches, engine, pinned)) else {
        return None;
    };
    let own = own_list.map(|raw| EnabledModels::parse(Some(raw)));
    let enabled = model_policy::intersect(global, own.as_ref());
    Some(ids.into_iter().filter(|id| !model_policy::is_disabled(engine, id, &enabled)).collect())
}

/// Plan of a fix that changes what a project follows: the project, then each
/// enabled schedule of it that follows the same value. `schedule_engine`:
/// schedules of that engine or of the default engine; `None`: only schedules on
/// the default engine (they follow the project's engine).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn project_plan(
    conn: &mut SqliteConnection,
    op: &str,
    project_id: &str,
    project_label: &str,
    from: &str,
    to: &str,
    schedule_engine: Option<&str>,
    params: &[(&str, &str)],
) -> Result<ImpactPlan, String> {
    let item = |kind, id: &str, label: &str| {
        let action = ImpactAction::Move { from: from.to_string(), to: to.to_string() };
        params
            .iter()
            .fold(ImpactItem::new(kind, id, label, action).project(project_id), |item, (k, v)| item.param(*k, *v))
    };
    let mut plan = ImpactPlan::new(op, project_label);
    plan.push(item(ImpactKind::Project, project_id, project_label));
    let schedules: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, name FROM schedules WHERE project_id = ? AND enabled = 1 AND proposed = 0 \
         AND deleted_at IS NULL AND (engine IS NULL OR TRIM(engine) = '' OR engine = ?) ORDER BY name, id",
    )
    .bind(project_id)
    .bind(schedule_engine)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error)?;
    for (id, name) in schedules {
        plan.push(item(ImpactKind::Schedule, &id, &name));
    }
    Ok(plan.finish())
}
