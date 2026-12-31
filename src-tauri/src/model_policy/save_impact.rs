//! What saving the list of models that are on moves, as the impact dialog lists it
//! before the save (`crate::impact`). [`super::save::save_planned`] builds this plan
//! from the same reads as its writes, in its transaction, so the preview and the
//! save agree: each default it moves, the routing table rows, the sessions that
//! will continue on another model when resumed (`session_selection`), and the
//! schedules whose pinned model it turns off (cleared: they follow their Project).

use std::collections::BTreeSet;

use sqlx::{Row, SqliteConnection};
use tauri::State;

use super::resolve::Catalog;
use super::save::{DefaultChange, DefaultSlots};
use super::{intersect, is_disabled, EnabledModels, SETTING};
use crate::db::Db;
use crate::impact::{ImpactAction, ImpactItem, ImpactKind, ImpactPlan};
use crate::runs::routing::update::Change;

pub const OP: &str = "save_enabled_models";

const ENGINES: [&str; 2] = ["claude", "codex"];

/// One moved default: a setting, or a project's default of one engine.
pub(super) fn default_item(change: &DefaultChange) -> ImpactItem {
    let (action, verb) = if change.to.is_empty() {
        (ImpactAction::Clear, "clear")
    } else {
        (ImpactAction::Move { from: change.from.clone(), to: change.to.clone() }, "move")
    };
    let item = match (&change.project_id, change.place.strip_prefix("project.default_model_")) {
        (Some(id), Some(engine)) => {
            ImpactItem::new(ImpactKind::Project, format!("{id}:{engine}"), change.project_name.clone().unwrap_or_default(), action)
                .project(id)
                .detail(format!("impactModel.{verb}.project_{engine}"))
        }
        _ => ImpactItem::new(ImpactKind::Setting, &change.place, &change.place, action)
            .detail(format!("impactModel.{verb}.{}", change.place)),
    };
    item.param("from", &change.from)
}

/// A session of a project on a model, counted by project, engine and model.
pub(super) struct SessionGroup {
    project_id: String,
    name: String,
    engine: String,
    model: String,
    n: i64,
}

/// Sessions not in the Trash nor archived, by project (`only` = one project), in
/// project name order. Conductor workers are left out: the runtime guard moves them
/// and says so in the run log (CG-07).
pub(super) async fn session_groups(conn: &mut SqliteConnection, only: Option<&str>) -> Result<Vec<SessionGroup>, String> {
    let rows = sqlx::query(
        "SELECT r.project_id, p.name, r.engine, TRIM(r.model) AS model, COUNT(*) AS n \
         FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.deleted_at IS NULL AND r.archived_at IS NULL AND p.deleted_at IS NULL \
           AND COALESCE(r.role, '') != 'worker' AND TRIM(COALESCE(r.model, '')) != '' \
           AND (? IS NULL OR r.project_id = ?) \
         GROUP BY r.project_id, r.engine, TRIM(r.model) \
         ORDER BY p.name COLLATE NOCASE, r.project_id",
    )
    .bind(only)
    .bind(only)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|r| SessionGroup {
            project_id: r.get("project_id"),
            name: r.get("name"),
            engine: r.get("engine"),
            model: r.get("model"),
            n: r.get("n"),
        })
        .collect())
}

/// One notice per project whose sessions run a model that is on before and off
/// after (`lists` gives both for a project); one already off is not this save's doing.
pub(super) fn session_items(groups: &[SessionGroup], lists: impl Fn(&str) -> (EnabledModels, EnabledModels)) -> Vec<ImpactItem> {
    let mut out: Vec<(&SessionGroup, i64, BTreeSet<&str>)> = Vec::new();
    for g in groups {
        let (before, after) = lists(&g.project_id);
        if is_disabled(&g.engine, &g.model, &before) || !is_disabled(&g.engine, &g.model, &after) {
            continue;
        }
        match out.iter_mut().find(|(first, ..)| first.project_id == g.project_id) {
            Some((_, n, models)) => {
                *n += g.n;
                models.insert(g.model.as_str());
            }
            None => out.push((g, g.n, BTreeSet::from([g.model.as_str()]))),
        }
    }
    out.into_iter()
        .map(|(g, n, models)| {
            let action = ImpactAction::Notice { reason_key: "impactModel.sessionsReason".into() };
            ImpactItem::new(ImpactKind::Run, format!("sessions:{}", g.project_id), &g.name, action)
                .project(&g.project_id)
                .detail("impactModel.sessions")
                .param("n", n.to_string())
                .param("models", models.into_iter().collect::<Vec<_>>().join(", "))
        })
        .collect()
}

/// A live schedule's pinned model (`schedules::pins`).
struct PinnedSchedule {
    id: String,
    name: String,
    project_id: String,
    engine: String,
    model: String,
}

/// Live schedules of live projects with a model pin, in project then schedule name order.
async fn pinned_schedules(conn: &mut SqliteConnection) -> Result<Vec<PinnedSchedule>, String> {
    let rows = sqlx::query(
        "SELECT s.id, s.name, s.project_id, s.engine, TRIM(s.model) AS model \
         FROM schedules s JOIN projects p ON p.id = s.project_id \
         WHERE s.deleted_at IS NULL AND p.deleted_at IS NULL AND s.engine IN ('claude', 'codex') \
           AND TRIM(COALESCE(s.model, '')) != '' \
         ORDER BY p.name COLLATE NOCASE, s.project_id, s.name COLLATE NOCASE, s.id",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|r| PinnedSchedule {
            id: r.get("id"),
            name: r.get("name"),
            project_id: r.get("project_id"),
            engine: r.get("engine"),
            model: r.get("model"),
        })
        .collect())
}

/// One `Clear` per schedule whose pinned model is on before and off after for its
/// project (`lists`), as for sessions.
fn schedule_items(rows: &[PinnedSchedule], lists: impl Fn(&str) -> (EnabledModels, EnabledModels)) -> Vec<ImpactItem> {
    rows.iter()
        .filter(|s| {
            let (before, after) = lists(&s.project_id);
            !is_disabled(&s.engine, &s.model, &before) && is_disabled(&s.engine, &s.model, &after)
        })
        .map(|s| {
            ImpactItem::new(ImpactKind::Schedule, &s.id, &s.name, ImpactAction::Clear)
                .project(&s.project_id)
                .detail("impactModel.clear.schedule")
                .param("from", &s.model)
        })
        .collect()
}

/// In the save's transaction: the model pins its plan clears.
pub(super) async fn clear_schedule_models(conn: &mut SqliteConnection, plan: &ImpactPlan) -> Result<(), String> {
    for item in plan.items.iter().filter(|i| i.kind == ImpactKind::Schedule && i.action == ImpactAction::Clear) {
        sqlx::query("UPDATE schedules SET model = NULL WHERE id = ?")
            .bind(&item.id)
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The models this save turns off, for the dialog title: per engine, those of the
/// old list (every model the catalog lists when it had none) that `new` turns off.
/// An alias is named by the id it runs.
pub(super) fn turned_off(old: &EnabledModels, new: &EnabledModels, catalogs: &[Catalog; 2]) -> String {
    let mut off = BTreeSet::new();
    for (engine, catalog) in ENGINES.iter().zip(catalogs) {
        let candidates = old.list(engine).unwrap_or(catalog.ids.as_slice());
        for id in candidates {
            if !is_disabled(engine, id, old) && is_disabled(engine, id, new) {
                off.insert(if *engine == "claude" { new.resolve_alias(id) } else { id.trim() });
            }
        }
    }
    off.into_iter().collect::<Vec<_>>().join(", ")
}

/// The plan of saving `enabled` (with its alias map): `changes` and `routing` are
/// what the save writes, `slots` what it read, all in `conn`'s transaction.
pub(super) async fn plan(
    conn: &mut SqliteConnection,
    enabled: &EnabledModels,
    slots: &DefaultSlots,
    changes: &[DefaultChange],
    routing: &[Change],
    catalogs: &[Catalog; 2],
) -> Result<ImpactPlan, String> {
    let stored: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(SETTING)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    let old = EnabledModels::parse(stored.as_deref()).with_claude_aliases(enabled.claude_aliases.clone());
    let mut target = turned_off(&old, enabled, catalogs);
    if target.is_empty() {
        target = changes.first().map(|c| c.from.clone()).unwrap_or_default();
    }
    let mut plan = ImpactPlan::new(OP, target);
    for change in changes {
        plan.push(default_item(change));
    }
    if !routing.is_empty() {
        let action = ImpactAction::Notice { reason_key: "impactModel.routingReason".into() };
        plan.push(
            ImpactItem::new(ImpactKind::Setting, "routing_table", "routing_table", action)
                .detail("impactModel.routing")
                .param("n", routing.len().to_string()),
        );
    }
    let groups = session_groups(conn, None).await?;
    let lists = |project_id: &str| {
        let own = slots.projects.iter().find(|p| p.id == project_id).and_then(|p| p.enabled.as_ref());
        (intersect(&old, own), intersect(enabled, own))
    };
    for item in session_items(&groups, &lists) {
        plan.push(item);
    }
    for item in schedule_items(&pinned_schedules(conn).await?, lists) {
        plan.push(item);
    }
    Ok(plan.finish())
}

/// What Settings › Model "Save" would move, for the impact dialog (desktop only).
#[tauri::command]
pub async fn preview_save_enabled_models(db: State<'_, Db>, value: String) -> Result<ImpactPlan, String> {
    super::save::save_planned(db.inner(), &value, true, None).await.map(|(_, plan)| plan)
}

#[cfg(test)]
#[path = "save_impact_tests.rs"]
mod tests;
