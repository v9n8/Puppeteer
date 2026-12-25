//! The runtime guard for models turned off: a Conductor worker is moved off a model the
//! user turned off, or one the ready catalog of its account no longer lists
//! (`model_policy::catalog_gate`), instead of being refused, an escalation never
//! steps onto one, and a sub-agent's hook learns which aliases may still run. A
//! session the user opens keeps its refusal (`session_selection::checked_model`,
//! `ensure_allowed`); a resumed one continues on a replacement for its own model
//! (`session_selection::checked_resume_model`).
//!
//! "Off" is read on the run's own list, Settings › Model ∩ the project's
//! (`model_policy::load_enabled_for`), and has two sides for Claude: an id or a
//! scanned alias the list turns off (`model_policy::is_disabled`), and an alias
//! (`haiku`, `opus[1m]`) whose whole family has no id on, which no scan needs to
//! know. A worker on either moves to the same family's newest id on, else the
//! nearest family on (tie → up), else the engine's default; a Codex worker to
//! the nearest slug on (tie → toward the head), keeping its effort when the new
//! slug takes it.
//!
//! The routing record keeps the move in `clamp` (0026): it held only the
//! sub-agent ceiling's `from→to`, it now holds any model the app put in place
//! of the one asked for.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use super::active;
use super::codex_ladder::Rung;
use super::tier::Model;
use crate::commands::models::ModelOption;
use crate::db::Db;
use crate::model_policy::resolve::{family, Catalog, Reason};
use crate::model_policy::{self, catalog_gate, is_disabled, resolve_allowed, EnabledModels};

/// The aliases a sub-agent's `Agent` call can name, low to high.
const ALIASES: [&str; 4] = ["haiku", "sonnet", "opus", "fable"];

/// A Claude alias (not a `claude-*` id) whose family has no id on.
fn alias_family_off(model: &str, enabled: &EnabledModels) -> bool {
    crate::commands::runs::engine_of_model(model).is_none()
        && family(model).is_some_and(|f| !active::family_listed(enabled, f))
}

/// Whether a worker on `model` would run a model that is off (see the module doc).
pub fn is_off(engine: &str, model: &str, enabled: &EnabledModels) -> bool {
    is_disabled(engine, model, enabled) || (engine == "claude" && alias_family_off(model, enabled))
}

/// The model to use instead of `model` (which is off) and why: `same_family` |
/// `nearest_family` | `nearest_slug` | `engine_default` | `none_left`. `None` =
/// let the engine pick.
pub fn replacement(engine: &str, model: &str, enabled: &EnabledModels, catalog: &Catalog) -> (Option<String>, &'static str) {
    let allowed = resolve_allowed(engine, model, enabled, catalog);
    if engine != "claude" || allowed.reason == Reason::SameFamily {
        return (allowed.model, allowed.reason.as_str());
    }
    // A family with nothing on: the nearest family on, through the same rule so an
    // alias of it that points at an off id lands on an id that is on.
    let wanted = family(enabled.resolve_alias(model)).map(|f| match f {
        "haiku" => Model::Haiku,
        "sonnet" => Model::Sonnet,
        // Fable sits above Opus, so the nearest is the highest family on.
        _ => Model::Opus,
    });
    let near = wanted.and_then(|m| active::nearest_family(m, &active::claude_families(enabled)));
    if let Some(near) = near {
        let to = resolve_allowed(engine, near.as_str(), enabled, catalog);
        if matches!(to.reason, Reason::Kept | Reason::SameFamily) {
            return (to.model, "nearest_family");
        }
    }
    if allowed.reason != Reason::Kept {
        return (allowed.model, allowed.reason.as_str());
    }
    // The alias was not off by the list (no scan), only by its family: the
    // engine's default rule on the ids that are on.
    let on: Vec<String> = catalog.ids.iter().filter(|id| !is_disabled(engine, id, enabled)).cloned().collect();
    match crate::commands::models::preferred(&on, &[catalog.reported_default.as_deref()]) {
        Some(m) => (Some(m), Reason::EngineDefault.as_str()),
        None => (None, Reason::NoneLeft.as_str()),
    }
}

/// A worker's model the net replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub from: String,
    pub to: Option<String>,
    pub reason: &'static str,
    /// Codex: the levels the new slug lists (empty: unknown, or Claude).
    pub efforts: Vec<String>,
    /// The CLI no longer lists `from` (not the user's list).
    pub not_in_catalog: bool,
}

impl Moved {
    /// The run-log line (English, like the other `[log:*]` lines).
    pub fn note(&self) -> String {
        let to = self.to.as_deref().unwrap_or("the engine's default model");
        if self.not_in_catalog {
            return format!("[log:info] Model {} is no longer in the CLI's model list, so this worker uses {to}.\n", self.from);
        }
        format!("[log:info] Model {} is turned off, so this worker uses {to}.\n", self.from)
    }

    /// The routing record's `clamp`: `from→to`, `default` when the engine picks.
    pub fn clamp(&self) -> String {
        format!("{}→{}", self.from, self.to.as_deref().unwrap_or("default"))
    }
}

/// Whether the start / resume of a worker on `model` must move it: a model of
/// this engine, not the one it already ran with (kept, like `check_model`), off.
fn must_move(engine: &str, model: &str, previous: Option<&str>, enabled: &EnabledModels) -> bool {
    let other_engine = crate::commands::runs::engine_of_model(model).is_some_and(|e| e != engine);
    !model.is_empty() && previous.map(str::trim) != Some(model) && !other_engine && is_off(engine, model, enabled)
}

/// Pure core of [`for_worker`]: `None` keeps `model`.
pub fn decide(
    engine: &str,
    model: Option<&str>,
    previous: Option<&str>,
    enabled: &EnabledModels,
    catalog: &Catalog,
    listed: &[ModelOption],
) -> Option<Moved> {
    let model = model.map(str::trim).unwrap_or("");
    if !must_move(engine, model, previous, enabled) {
        return None;
    }
    let (to, reason) = replacement(engine, model, enabled, catalog);
    let efforts = match (engine, to.as_deref()) {
        ("codex", Some(slug)) => listed.iter().find(|o| o.value.trim() == slug).map(|o| o.effort_levels.clone()).unwrap_or_default(),
        _ => Vec::new(),
    };
    Some(Moved { from: model.to_string(), to, reason, efforts, not_in_catalog: false })
}

/// Worker run id → the `clamp` of its last start / resume that moved its model,
/// until the routing record takes it. In memory, like `conductor::refused_spawn`:
/// after a restart only the record's note is lost, the run log keeps it.
static CLAMPS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn remember(run_id: &str, clamp: Option<String>) {
    let mut clamps = CLAMPS.lock().unwrap_or_else(|e| e.into_inner());
    match clamp {
        Some(c) => clamps.insert(run_id.to_string(), c),
        None => clamps.remove(run_id),
    };
}

/// The clamp of the worker's last move, once.
pub fn take_clamp(run_id: &str) -> Option<String> {
    CLAMPS.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id)
}

/// The ready catalog of the worker's account (its pick, else the project's, else the
/// default) when that catalog no longer lists `model`; `None` leaves the list rule alone.
async fn dropped_from_catalog(db: &Db, run_id: &str, project_id: &str, engine: &str, model: &str) -> Option<Catalog> {
    let picks = sqlx::query_as::<_, (Option<String>, Option<String>)>("SELECT claude_account_id, codex_account_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await;
    let pick = match picks {
        Ok(row) => row.and_then(|(claude, codex)| if engine == "codex" { codex } else { claude }),
        Err(e) => {
            tracing::warn!(event = "worker_account_unresolved", run_id, engine, error = %e);
            return None;
        }
    };
    let account = match crate::commands::runs::session_selection::resolved_account(db, engine, project_id, pick.as_deref()).await {
        Ok(account) => account,
        Err(e) => {
            // A deleted account pick: the start refuses it later; no proof of anything here.
            tracing::warn!(event = "worker_account_unresolved", run_id, engine, error = %e);
            return None;
        }
    };
    let (catalog, aliases) = catalog_gate::ready_for(db, engine, account.as_deref()).await?;
    catalog_gate::not_listed(engine, model, &aliases, &catalog).then_some(catalog)
}

/// The net of a worker's start / resume, before `ensure_allowed`: returns the
/// model to run and the move, if any. Anything but a worker is returned as is.
/// Reads the lists and the catalog only for a worker with a model.
pub async fn for_worker(
    db: &Db,
    run_id: &str,
    project_id: &str,
    engine: &str,
    is_worker: bool,
    model: Option<String>,
    previous: Option<&str>,
) -> (Option<String>, Option<Moved>) {
    let Some(asked) = model.as_deref().map(str::trim).filter(|m| is_worker && !m.is_empty()) else {
        // A worker on the engine's own pick moved nothing: an older move is not this start's.
        if is_worker {
            remember(run_id, None);
        }
        return (model, None);
    };
    let enabled = model_policy::load_enabled_for(db, project_id).await;
    let moved = if let Some(catalog) = dropped_from_catalog(db, run_id, project_id, engine, asked).await {
        // The CLI cannot run a dropped id, not even the one the worker ran with: no `previous`.
        let listed = if engine == "codex" { crate::commands::models::active_discovered_models(db).await } else { Vec::new() };
        let moved = decide(engine, Some(asked), None, &catalog_gate::within(engine, &enabled, &catalog), &catalog, &listed)
            .map(|m| Moved { not_in_catalog: true, ..m });
        if let Some(m) = &moved {
            tracing::info!(event = "model_not_in_catalog", run_id, engine, from = %m.from, to = ?m.to, reason = m.reason);
        }
        moved
    } else if must_move(engine, asked, previous, &enabled) {
        let catalog = model_policy::load_catalog(db, engine).await;
        let listed = if engine == "codex" { crate::commands::models::active_discovered_models(db).await } else { Vec::new() };
        decide(engine, Some(asked), previous, &enabled, &catalog, &listed)
    } else {
        None
    };
    remember(run_id, moved.as_ref().map(Moved::clamp));
    let Some(moved) = moved else { return (model, None) };
    tracing::info!(event = "worker_model_moved", run_id, engine, from = %moved.from, to = ?moved.to, reason = moved.reason);
    (moved.to.clone(), Some(moved))
}

/// A Codex worker's effort after a move: kept when the new slug takes it, else
/// the nearest level it lists (tie → up).
pub fn effort_after(moved: Option<&Moved>, effort: Option<String>) -> Option<String> {
    match (moved, effort) {
        (Some(m), Some(e)) if !m.efforts.is_empty() && !m.efforts.contains(&e) => active::nearest_effort(&e, &m.efforts).or(Some(e)),
        (_, effort) => effort,
    }
}

/// Write the move of the retry's resume on the retry's routing row.
pub async fn note_retry(db: &Db, retry_row_id: &str, worker_run_id: &str) {
    let Some(clamp) = take_clamp(worker_run_id) else { return };
    if retry_row_id.is_empty() {
        return;
    }
    let result = sqlx::query("UPDATE routing_decisions SET clamp = ? WHERE id = ?").bind(clamp).bind(retry_row_id).execute(db).await;
    if let Err(e) = result {
        tracing::warn!(event = "routing_record_failed", run_id = %worker_run_id, error = %e);
    }
}

/// The list a sub-agent's hook gets (JSON): the aliases whose family has an id
/// on and that do not point at an id that is off. `None` when all of them may run.
pub fn active_aliases(enabled: &EnabledModels) -> Option<String> {
    let usable: Vec<&str> =
        ALIASES.into_iter().filter(|a| active::family_listed(enabled, a) && !is_disabled("claude", a, enabled)).collect();
    (usable.len() < ALIASES.len()).then(|| serde_json::to_string(&usable).unwrap_or_else(|_| "[]".into()))
}

/// The Codex ladder of a retry: the slugs on, and the worker's own, whose levels
/// the ladder steps through first.
pub fn escalation_rungs(listed: Vec<Rung>, own: Option<&str>, enabled: &EnabledModels) -> Vec<Rung> {
    let own = own.map(str::trim);
    listed.into_iter().filter(|r| own == Some(r.slug.as_str()) || !is_disabled("codex", &r.slug, enabled)).collect()
}

/// The list of the run's project, or the global one when the run has none.
pub async fn enabled_for_run(db: &Db, run_id: &str) -> EnabledModels {
    let project: Option<String> = sqlx::query_scalar("SELECT project_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(event = "routing_record_failed", run_id, error = %e);
            None
        });
    match project {
        Some(project_id) => model_policy::load_enabled_for(db, &project_id).await,
        None => model_policy::load_enabled(db).await,
    }
}

#[cfg(test)]
#[path = "runtime_guard_tests.rs"]
mod tests;
