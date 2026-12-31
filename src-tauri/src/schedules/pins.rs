//! What a schedule runs with besides its prompt: its engine (always set once saved,
//! an identity that never follows a later change of the default) and its own account,
//! model and effort pins (`None` = follow the Project, then the app default).
//!
//! - [`checked`]: a save refuses a pin the engine cannot use (the UI is not trusted).
//! - [`resolve`]: what a firing starts with. A pin that went bad since the save does
//!   not fail the firing: a gone account follows the default, a model no longer
//!   eligible is replaced (`model_policy::resolve_allowed`), and the Session's log
//!   says so. The effort is passed on; the start lowers it with its own note.
//! - [`insert_run`]: the session row a firing opens, on the pinned account.

use super::{Schedule, ScheduleInput};
use crate::commands::runs::session_selection::{self, ModelReplaced};
use crate::db::Db;
use crate::runs::effort_levels;

/// A trimmed, non-blank value.
pub(super) fn wanted(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn owned(value: Option<&str>) -> Option<String> {
    wanted(value).map(str::to_string)
}

fn account_table(engine: &str) -> &'static str {
    if engine == "codex" { "codex_accounts" } else { "claude_accounts" }
}

/// Whether account `id` of `engine` exists.
pub(crate) async fn account_exists(db: &Db, engine: &str, id: &str) -> Result<bool, String> {
    sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {} WHERE id = ?)", account_table(engine)))
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
}

/// What a save stores.
pub(super) struct Checked {
    pub engine: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The engine and pins of `input`, refused when the engine cannot use them. No engine
/// stores the Project's effective one, so a saved schedule never follows the default.
/// The account and model are checked only when the pick changed from `stored`: a kept
/// pin that went bad since is the firing's to handle (and the health check's to show).
/// Reads only, so a refusal writes nothing.
pub(super) async fn checked(db: &Db, input: &ScheduleInput, stored: Option<&Schedule>) -> Result<Checked, String> {
    let engine = match wanted(input.engine.as_deref()) {
        Some(e) => e.to_string(),
        None => crate::commands::session_defaults::default_engine(db, &input.project_id).await,
    };
    let account_id = owned(input.account_id.as_deref());
    let model = owned(input.model.as_deref());
    let effort = owned(input.effort.as_deref());
    let was = |f: fn(&Schedule) -> Option<&str>| stored.and_then(|s| wanted(f(s)));
    let stored_engine = was(|s| s.engine.as_deref());
    let label = effort_levels::engine_label(&engine);
    let account_changed = stored_engine != Some(engine.as_str()) || was(|s| s.account_id.as_deref()) != account_id.as_deref();
    let exists = match account_id.as_deref() {
        Some(id) => account_exists(db, &engine, id).await?,
        None => false,
    };
    let live_account = match account_id.as_deref() {
        Some(id) if exists => Some(id),
        Some(_) if account_changed => {
            return Err(format!(
                "schedule_account_invalid: The {label} account picked for this schedule does not exist. Pick another account or follow the Project."
            ))
        }
        _ => None,
    };
    if let Some(e) = effort.as_deref() {
        if !effort_levels::levels_for(&engine, None, &[]).contains(&e) {
            return Err(format!(
                "schedule_effort_invalid: Effort '{e}' does not work with {label}. Pick another level or follow the Project."
            ));
        }
    }
    let model_changed = account_changed
        || was(|s| Some(s.project_id.as_str())) != Some(input.project_id.as_str())
        || was(|s| s.model.as_deref()) != model.as_deref();
    if let Some(m) = model.as_deref().filter(|_| model_changed) {
        session_selection::checked_model(db, &engine, &input.project_id, live_account, Some(m), None).await?;
    }
    Ok(Checked { engine, account_id, model, effort })
}

/// What a firing starts its Session with.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Resolved {
    /// The pin when its account still exists: written on the run, where the start reads it.
    pub account_id: Option<String>,
    /// The pin names an account that is gone (import, sync): the run follows Project → default.
    pub account_pin_missing: bool,
    /// The start's `model_override`: the pin, or its replacement when no longer eligible.
    pub model: Option<String>,
    pub model_replaced: Option<ModelReplaced>,
    /// The start's `effort_override`, as pinned: the start lowers it with its own note.
    pub effort: Option<String>,
    /// `[log:info]` lines for the Session's log, in order.
    pub notes: Vec<String>,
}

/// The pins of a schedule on `engine` as its firing uses them. Reads only.
pub(crate) async fn resolve(
    db: &Db,
    engine: &str,
    project_id: &str,
    account_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Resolved, String> {
    let mut out = Resolved { effort: owned(effort), ..Resolved::default() };
    if let Some(id) = wanted(account_id) {
        if account_exists(db, engine, id).await? {
            out.account_id = Some(id.to_string());
        } else {
            out.account_pin_missing = true;
            out.notes.push(format!(
                "[log:info] The {} account pinned on this schedule no longer exists, so this session uses the Project's or the default account.\n",
                effort_levels::engine_label(engine)
            ));
        }
    }
    if let Some(m) = wanted(model) {
        // The pin as the run's own model with no new pick: a new start refuses a named
        // model that is not eligible, so it is replaced here, the way a resume does.
        let (to, replaced) =
            session_selection::checked_resume_model(db, engine, project_id, out.account_id.as_deref(), None, Some(m)).await?;
        if let Some(r) = &replaced {
            out.notes.push(r.note());
        }
        out.model = Some(to);
        out.model_replaced = replaced;
    }
    Ok(out)
}

/// The session row of a firing, on the pinned account of `engine`. Through a sub-select,
/// so an account deleted since [`resolve`] leaves the column NULL instead of failing.
pub(crate) async fn insert_run(db: &Db, run_id: &str, project_id: &str, engine: &str, title: &str, pins: &Resolved) -> Result<(), String> {
    let account = pins.account_id.as_deref();
    let (claude, codex) = if engine == "codex" { (None, account) } else { (account, None) };
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, created_at, title, claude_account_id, codex_account_id)
         SELECT ?, ?, 'session', 'fetched', ?, ?, ?,
                (SELECT id FROM claude_accounts WHERE id = ?), (SELECT id FROM codex_accounts WHERE id = ?)",
    )
    .bind(run_id)
    .bind(project_id)
    .bind(engine)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(title)
    .bind(claude)
    .bind(codex)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
