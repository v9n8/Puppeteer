//! The engine, account and model a session turn runs with, checked on the host
//! for every way in (desktop composer, Remote Control, retries, resumes). A
//! session that started keeps its engine, and a side chat keeps its main
//! session's from creation; a model must be one its account
//! discovered, as filtered for its project (`models::eligible_model_ids`).
//! A resume whose own model is no longer eligible continues on a replacement
//! ([`checked_resume_model`]); a model the user names, other than the run's own,
//! is refused, never swapped.
//! Conductor workers are routed by their Conductor and are not checked here.
//!
//! Every check runs before the caller writes anything, so a refusal leaves the
//! row, the transcript and the shared run selection as they were.

use sqlx::Row;

use crate::db::Db;
use crate::model_policy::resolve::Reason;
use crate::model_policy::{catalog_gate, resolve_allowed, AliasMap, EnabledModels};

/// What a check needs from the run row.
pub(crate) struct RunSelection {
    pub engine: String,
    pub project_id: String,
    pub started: bool,
    /// A side chat: its engine is its main session's from creation.
    side_chat: bool,
    pub is_worker: bool,
    claude_account_id: Option<String>,
    codex_account_id: Option<String>,
}

impl RunSelection {
    /// The run's own account pick for `engine` (None follows project → default).
    pub fn account_pick(&self, engine: &str) -> Option<&str> {
        if engine == "codex" { self.codex_account_id.as_deref() } else { self.claude_account_id.as_deref() }
    }

    /// The engine can no longer change: the session has run, or it is a side chat.
    fn engine_locked(&self) -> bool {
        self.started || self.side_chat
    }
}

pub(crate) async fn load(db: &Db, run_id: &str) -> Result<RunSelection, String> {
    let row = sqlx::query(
        "SELECT engine, project_id, started_at, session_id, side_of_run_id, role, claude_account_id, codex_account_id FROM runs WHERE id = ?",
    )
    .bind(run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    let present = |col: &str| row.get::<Option<String>, _>(col).is_some_and(|v| !v.trim().is_empty());
    Ok(RunSelection {
        engine: row.get::<Option<String>, _>("engine").unwrap_or_default(),
        project_id: row.get("project_id"),
        // A start time or a captured conversation: the session has run.
        started: present("started_at") || present("session_id"),
        side_chat: present("side_of_run_id"),
        is_worker: row.get::<Option<String>, _>("role").as_deref() == Some("worker"),
        claude_account_id: row.get("claude_account_id"),
        codex_account_id: row.get("codex_account_id"),
    })
}

fn wanted(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// A started session or a side chat refuses another engine; a new session may take any.
pub(crate) fn check_engine(run: &RunSelection, requested: Option<&str>) -> Result<(), String> {
    match wanted(requested) {
        Some(engine) if run.engine_locked() && !run.is_worker && engine != run.engine => Err(format!(
            "session_engine_locked: This session runs on '{}'. Start a new session to use another engine.",
            run.engine
        )),
        _ => Ok(()),
    }
}

/// An engine the app can run. A run of an import or old data may name another
/// one, which a start would otherwise launch as Codex ("Codex CLI missing").
pub(crate) fn check_known_engine(engine: &str) -> Result<(), String> {
    if crate::commands::session_defaults::ENGINES.contains(&engine) {
        return Ok(());
    }
    Err(format!("session_engine_unknown: Puppeteer cannot run engine '{engine}'. Use Claude or Codex."))
}

/// The account a turn of `engine` runs on: the run's pick, else the project's,
/// else the default one (None: the native CLI profile). The precedence of the
/// runtime resolution a start and a resume use, read without its side effects
/// (it creates the profile directory); a pick that no longer exists is refused,
/// a project link to a missing account follows the default.
pub(crate) async fn resolved_account(db: &Db, engine: &str, project_id: &str, pick: Option<&str>) -> Result<Option<String>, String> {
    let table = if engine == "codex" { "codex_accounts" } else { "claude_accounts" };
    let exists = |id: String| async move {
        sqlx::query_scalar::<_, String>(&format!("SELECT id FROM {table} WHERE id = ?"))
            .bind(id).fetch_optional(db).await.map_err(|e| e.to_string())
    };
    if let Some(id) = wanted(pick) {
        return match exists(id.to_string()).await? {
            Some(id) => Ok(Some(id)),
            None => Err(format!("session_account_missing: The '{engine}' account saved on this run no longer exists.")),
        };
    }
    // No log here: the resolver of the start that follows reports the fallback once.
    let id = match crate::commands::account_pin::project_pin(db, engine, project_id).await? {
        crate::commands::account_pin::ProjectPin::Live(id) => Some(id),
        _ => sqlx::query_scalar(&format!("SELECT id FROM {table} WHERE is_default = 1 ORDER BY created_at LIMIT 1"))
            .fetch_optional(db).await.map_err(|e| e.to_string())?,
    };
    match id {
        Some(id) => exists(id).await,
        None => Ok(None),
    }
}

fn no_model(engine: &str) -> String {
    format!("session_no_model: No model is available for '{engine}' on this account. Sign in or scan models in Settings › Model.")
}

fn unavailable(model: &str) -> String {
    format!("session_model_unavailable: Model '{model}' is not available for this account and project. Pick another model.")
}

/// The model this turn uses: the pick, else the run's own, else the default
/// order the composer shows (project → app → reported → first eligible). A
/// named model the account did not discover is refused, never swapped (a resume
/// replaces the run's own instead: [`checked_resume_model`]).
pub(crate) async fn model(
    db: &Db,
    engine: &str,
    project_id: &str,
    account: Option<&str>,
    picked: Option<&str>,
    previous: Option<&str>,
) -> Result<String, String> {
    let ids = crate::commands::models::eligible_model_ids(db, engine, Some(project_id), account).await?;
    if ids.is_empty() {
        return Err(no_model(engine));
    }
    match wanted(picked).or(wanted(previous)) {
        Some(m) if ids.iter().any(|id| id == m) => Ok(m.to_string()),
        Some(m) => Err(unavailable(m)),
        None => Ok(crate::commands::models::default_model_id(db, engine, Some(project_id), account)
            .await?
            .unwrap_or_else(|| ids[0].clone())),
    }
}

/// [`model`] for the account a turn of `engine` would use, resolved without
/// side effects, so a start or resume can refuse before it resolves for real.
pub(crate) async fn checked_model(
    db: &Db,
    engine: &str,
    project_id: &str,
    pick: Option<&str>,
    picked: Option<&str>,
    previous: Option<&str>,
) -> Result<String, String> {
    let account = resolved_account(db, engine, project_id, pick).await?;
    model(db, engine, project_id, account.as_deref(), picked, previous).await
}

/// The id a Claude alias (a pin from an import, or a save while the scan maps it) runs
/// as: the one its account's scan maps it to, when that id is eligible. The eligible ids
/// hold scanned ids only, never aliases.
fn mapped_alias<'a>(engine: &str, aliases: &'a AliasMap, ids: &[String], model: &str) -> Option<&'a String> {
    aliases.get(model).filter(|id| engine == "claude" && ids.contains(*id))
}

/// [`checked_model`] for a schedule's model pin, which may be a Claude alias (from an
/// import, or a save while the scan maps it): accepted when its firing
/// ([`checked_resume_model`]) runs it, or the id it maps to, without a replacement.
pub(crate) async fn checked_pin(db: &Db, engine: &str, project_id: &str, pick: Option<&str>, model: &str) -> Result<(), String> {
    let account = resolved_account(db, engine, project_id, pick).await?;
    let ids = crate::commands::models::eligible_model_ids(db, engine, Some(project_id), account.as_deref()).await?;
    if ids.is_empty() {
        return Err(no_model(engine));
    }
    if ids.iter().any(|id| id == model) {
        return Ok(());
    }
    let (_, aliases) = catalog_gate::load_for(db, engine, account.as_deref()).await;
    mapped_alias(engine, &aliases, &ids, model).map(|_| ()).ok_or_else(|| unavailable(model))
}

/// A model a resume put in place of the session's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelReplaced {
    pub from: String,
    pub to: String,
}

impl ModelReplaced {
    /// The run-log line (English, like the other `[log:*]` lines).
    pub fn note(&self) -> String {
        format!("[log:info] Model {} is no longer available, so this session continues with {}.\n", self.from, self.to)
    }
}

/// [`checked_model`] for a resume: the session's own model that is no longer
/// eligible (turned off, or gone from its account's catalog) and not picked again
/// is replaced by the one replacement rule (`model_policy::resolve_allowed`), else
/// by the default order of a new session, instead of refused. The composer resends
/// the run's own model as the pick, so that is no choice; another model picked that
/// is not eligible is still `session_model_unavailable`.
pub(crate) async fn checked_resume_model(
    db: &Db,
    engine: &str,
    project_id: &str,
    pick: Option<&str>,
    picked: Option<&str>,
    previous: Option<&str>,
) -> Result<(String, Option<ModelReplaced>), String> {
    let account = resolved_account(db, engine, project_id, pick).await?;
    let account = account.as_deref();
    let previous = wanted(previous);
    let picked = wanted(picked).filter(|p| Some(*p) != previous);
    let Some(previous) = previous.filter(|_| picked.is_none()) else {
        return model(db, engine, project_id, account, picked, previous).await.map(|m| (m, None));
    };
    let ids = crate::commands::models::eligible_model_ids(db, engine, Some(project_id), account).await?;
    if ids.is_empty() {
        return Err(no_model(engine));
    }
    if ids.iter().any(|id| id == previous) {
        return Ok((previous.to_string(), None));
    }
    // Eligible = Settings ∩ project list ∩ the account's catalog, so "off" here covers both.
    let (catalog, aliases) = catalog_gate::load_for(db, engine, account).await;
    if let Some(id) = mapped_alias(engine, &aliases, &ids, previous) {
        return Ok((id.clone(), None));
    }
    let on = match engine {
        "codex" => EnabledModels { codex: Some(ids.clone()), ..Default::default() },
        _ => EnabledModels { claude: Some(ids.clone()), ..Default::default() },
    };
    let allowed = resolve_allowed(engine, previous, &on.with_claude_aliases(aliases), &catalog);
    let reason = allowed.reason;
    let to = match (reason, allowed.model) {
        (Reason::SameFamily | Reason::NearestSlug, Some(m)) => m,
        // Not a value the list governs (a Claude alias the scan did not map): refused as before.
        (Reason::Kept, _) => return Err(unavailable(previous)),
        _ => crate::commands::models::default_model_id(db, engine, Some(project_id), account)
            .await?
            .unwrap_or_else(|| ids[0].clone()),
    };
    tracing::info!(event = "session_model_replaced", engine, project_id, from = previous, to = %to, reason = reason.as_str());
    Ok((to.clone(), Some(ModelReplaced { from: previous.to_string(), to })))
}

/// Whether a start or resume was refused by these checks (a retry cannot help:
/// the user has to pick another engine, account or model).
pub(crate) fn is_refusal(error: &str) -> bool {
    [
        "session_engine_locked:",
        "session_model_unavailable:",
        "session_no_model:",
        "session_account_lacks_model:",
        "session_account_missing:",
    ]
    .iter()
    .any(|code| error.starts_with(code))
}

/// A composer selection (desktop `set_run_meta`, a controller's `set_run_meta`
/// or `start_run`) before it is published: engine lock, then the model against
/// the account the run would use for that engine.
pub(crate) async fn check_patch(db: &Db, run_id: &str, engine: Option<&str>, model: Option<&str>) -> Result<(), String> {
    let run = load(db, run_id).await?;
    if run.is_worker {
        return Ok(());
    }
    check_engine(&run, engine)?;
    let Some(model) = wanted(model) else { return Ok(()) };
    let engine = if run.engine_locked() { run.engine.as_str() } else { wanted(engine).unwrap_or(&run.engine) };
    let account = resolved_account(db, engine, &run.project_id, run.account_pick(engine)).await?;
    let ids = crate::commands::models::eligible_model_ids(db, engine, Some(&run.project_id), account.as_deref()).await?;
    if ids.iter().any(|id| id == model) { Ok(()) } else { Err(unavailable(model)) }
}

/// An account switch of a started run keeps its model usable on the new account.
/// A run with no model of its own (the engine's default) has nothing to check
/// here; its next turn takes that account's default ([`model`]).
pub(crate) async fn check_account(db: &Db, run_id: &str, engine: &str, account: Option<&str>) -> Result<(), String> {
    let row = sqlx::query("SELECT project_id, model, role, started_at, session_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let started = ["started_at", "session_id"].iter().any(|c| row.get::<Option<String>, _>(*c).is_some());
    let model: Option<String> = row.get("model");
    let Some(model) = wanted(model.as_deref()).filter(|_| started && row.get::<Option<String>, _>("role").as_deref() != Some("worker")) else {
        return Ok(());
    };
    let project_id: String = row.get("project_id");
    let ids = crate::commands::models::eligible_model_ids(db, engine, Some(&project_id), account).await?;
    if ids.iter().any(|id| id == model) {
        return Ok(());
    }
    Err(format!("session_account_lacks_model: This account cannot run model '{model}'. Pick a model it offers first."))
}

#[cfg(test)]
#[path = "session_selection_tests.rs"]
mod tests;
