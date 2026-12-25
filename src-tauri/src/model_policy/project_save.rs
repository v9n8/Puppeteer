//! Saving a project's own list of models (Project › Model, V3-64). A default the
//! new list turns off moves to the first model on in both lists, by the rule the
//! global save uses ([`super::save::reassign_defaults`]), instead of the save being
//! refused; the impact dialog lists the moves first (`crate::impact`).
//! `session_defaults::validate` still refuses an explicit pick of a model that is off.

use sqlx::SqliteConnection;
use tauri::State;

use super::save::{self, DefaultChange, DefaultSlots, ProjectModels};
use super::save_impact::{default_item, session_groups, session_items};
use super::{intersect, is_disabled, load_enabled, EnabledModels};
use crate::commands::projects::Project;
use crate::commands::session_defaults::check_enabled_models;
use crate::db::Db;
use crate::impact::{self, ImpactAction, ImpactItem, ImpactKind, ImpactPlan, Origin};

pub const OP: &str = "save_project_enabled_models";

/// The plan, and what the save writes for it.
struct Planned {
    plan: ImpactPlan,
    changes: Vec<DefaultChange>,
    globals: [String; 2],
    list: Option<EnabledModels>,
}

/// `value` = the project's new list (`None` = follows Settings › Model); `global`
/// = Settings' list with its alias map.
async fn plan_project(
    conn: &mut SqliteConnection,
    global: &EnabledModels,
    project_id: &str,
    value: Option<EnabledModels>,
) -> Result<Planned, String> {
    let list = value.map(check_enabled_models).transpose()?;
    let slots = save::read_slots(conn).await?;
    let Some(project) = slots.projects.iter().find(|p| p.id == project_id) else {
        return Err("Project not found".into());
    };
    let next = ProjectModels { enabled: list.clone(), ..project.clone() };
    // No global slot is set here, so every change is one of this project's defaults.
    let changes = save::reassign_defaults(&DefaultSlots { projects: vec![next], ..Default::default() }, global);
    let after = intersect(global, list.as_ref());
    let mut plan = ImpactPlan::new(OP, &project.name);
    for change in &changes {
        plan.push(default_item(change));
    }
    // A project with no default of its own after the save starts on the global one:
    // the new list turning that off refuses its new sessions until one side changes.
    for (engine, own, global_model) in [
        ("claude", &project.claude, &slots.claude_model),
        ("codex", &project.codex, &slots.codex_model),
    ] {
        let column = format!("project.default_model_{engine}");
        let own_after = changes.iter().find(|c| c.place == column).map_or(own.as_deref().unwrap_or(""), |c| c.to.as_str());
        let global_model = global_model.trim();
        if own_after.trim().is_empty() && !global_model.is_empty() && is_disabled(engine, global_model, &after) {
            let action = ImpactAction::Notice { reason_key: "impactModel.followedOffReason".into() };
            plan.push(
                ImpactItem::new(ImpactKind::Project, format!("{project_id}:follows_{engine}"), &project.name, action)
                    .project(project_id)
                    .detail("impactModel.followedOff")
                    .param("model", global_model),
            );
        }
    }
    let before = intersect(global, project.enabled.as_ref());
    for item in session_items(&session_groups(conn, Some(project_id)).await?, |_| (before.clone(), after.clone())) {
        plan.push(item);
    }
    let globals = save::global_models_after(&slots, &[]);
    Ok(Planned { plan: plan.finish(), changes, globals, list })
}

pub(crate) async fn preview(db: &Db, project_id: &str, value: Option<EnabledModels>) -> Result<ImpactPlan, String> {
    let global = load_enabled(db).await;
    let mut conn = db.acquire().await.map_err(|e| e.to_string())?;
    plan_project(&mut conn, &global, project_id, value).await.map(|p| p.plan)
}

/// Write the list and the moves of its plan in one transaction, or nothing when the
/// plan no longer matches `expected` (`impact_changed:`).
pub(crate) async fn save(
    db: &Db,
    project_id: &str,
    value: Option<EnabledModels>,
    expected: Option<&str>,
) -> Result<ImpactPlan, String> {
    // Through the pool, before the transaction (the alias map reads the catalog).
    let global = load_enabled(db).await;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let planned = plan_project(&mut tx, &global, project_id, value).await?;
    impact::ensure_applicable(&planned.plan, expected)?;
    sqlx::query("UPDATE projects SET enabled_models = ? WHERE id = ?")
        .bind(planned.list.as_ref().map(EnabledModels::to_json))
        .bind(project_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    for change in &planned.changes {
        save::write_change(&mut tx, change, &planned.globals).await.map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    tracing::info!(event = "project_enabled_models_saved", project_id, moved = planned.changes.len());
    Ok(planned.plan)
}

/// What Project › Model "Save" would move, for the impact dialog (desktop only).
#[tauri::command]
pub async fn preview_save_project_enabled_models(
    db: State<'_, Db>,
    project_id: String,
    value: Option<EnabledModels>,
) -> Result<ImpactPlan, String> {
    preview(db.inner(), &project_id, value).await
}

/// Project › Model "Save", after the dialog; `expected_fingerprint` is its plan's.
#[tauri::command]
pub async fn save_project_enabled_models(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    project_id: String,
    value: Option<EnabledModels>,
    expected_fingerprint: Option<String>,
) -> Result<Project, String> {
    let plan = save(db.inner(), &project_id, value, expected_fingerprint.as_deref()).await?;
    // The project's list changed: a paired phone gets it again.
    super::notify_changed(&app);
    impact::notify_applied(&app, Origin::Desktop, &plan);
    crate::commands::projects::project_by_id(db.inner(), &project_id).await
}

#[cfg(test)]
#[path = "project_save_tests.rs"]
mod tests;
