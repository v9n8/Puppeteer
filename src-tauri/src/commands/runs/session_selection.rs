//! The engine, account and model a session turn runs with, checked on the host
//! for every way in (desktop composer, Remote Control, retries, resumes). A
//! session that started keeps its engine, and a side chat keeps its main
//! session's from creation; a model must be one its account
//! discovered, as filtered for its project (`models::eligible_model_ids`).
//! Conductor workers are routed by their Conductor and are not checked here.
//!
//! Every check runs before the caller writes anything, so a refusal leaves the
//! row, the transcript and the shared run selection as they were.

use sqlx::Row;

use crate::db::Db;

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

/// The account a turn of `engine` runs on: the run's pick, else the project's,
/// else the default one (None: the native CLI profile). The precedence of the
/// runtime resolution a start and a resume use, read without its side effects
/// (it creates the profile directory); a pick that no longer exists is refused.
pub(crate) async fn resolved_account(db: &Db, engine: &str, project_id: &str, pick: Option<&str>) -> Result<Option<String>, String> {
    let (table, column) = if engine == "codex" { ("codex_accounts", "codex_account_id") } else { ("claude_accounts", "claude_account_id") };
    let exists = |id: String| async move {
        sqlx::query_scalar::<_, String>(&format!("SELECT id FROM {table} WHERE id = ?"))
            .bind(id).fetch_optional(db).await.map_err(|e| e.to_string())
    };
    if let Some(id) = wanted(pick) {
        return match exists(id.to_string()).await? {
            Some(id) => Ok(Some(id)),
            None => Err(format!("The {engine} account saved on this run no longer exists")),
        };
    }
    let project: Option<String> = sqlx::query_scalar(&format!("SELECT {column} FROM projects WHERE id = ?"))
        .bind(project_id).fetch_optional(db).await.map_err(|e| e.to_string())?.flatten();
    let id = match project.filter(|id| !id.trim().is_empty()) {
        Some(id) => Some(id),
        None => sqlx::query_scalar(&format!("SELECT id FROM {table} WHERE is_default = 1 ORDER BY created_at LIMIT 1"))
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
/// named model the account did not discover is refused, never swapped.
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

/// Whether a start or resume was refused by these checks (a retry cannot help:
/// the user has to pick another engine, account or model).
pub(crate) fn is_refusal(error: &str) -> bool {
    ["session_engine_locked:", "session_model_unavailable:", "session_no_model:", "session_account_lacks_model:"]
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
