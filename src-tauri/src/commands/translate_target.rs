//! Which engine, model and account a translation turn runs on.
//!
//! A selection translated inside a session follows that session: its engine and
//! its account, read from the `runs` row (the client only names the run). Every
//! other caller uses the `translate_engine` setting with that engine's default
//! account. The model is always the engine's translation model
//! (`translate_model` / `translate_codex_model`), never the session's own, so a
//! translation stays fast. One turned off (Settings › Model, and the run's
//! project for a session's translation) is replaced by the shared rule
//! (`model_policy::resolve_allowed`) before the warm session's signature is taken.

use crate::db::Db;
use crate::model_policy::resolve::{Allowed, Catalog};
use crate::model_policy::{self, resolve_allowed, EnabledModels};
use sqlx::Row;

/// Settings needed to spawn / drive the translation sidecar.
#[derive(Clone, Debug)]
pub(super) struct TranslateSettings {
    pub(super) node_path: String,
    pub(super) sidecar_path: String,
    pub(super) codex_sidecar_path: String,
    pub(super) claude_path: String,
    pub(super) codex_path: String,
    /// "claude" | "codex".
    pub(super) engine: String,
    /// The model of `engine` this turn uses.
    pub(super) model: String,
    /// `translate_model`: the Claude translation model.
    pub(super) claude_model: String,
    /// `translate_codex_model`: the Codex translation model.
    pub(super) codex_model: String,
    pub(super) style: String,
    pub(super) default_target: String,
    /// Config dir of the picked Claude account (None = global profile).
    pub(super) claude_config_dir: Option<String>,
    /// `CODEX_HOME` of a picked Codex account (None = the shared `~/.codex` login).
    pub(super) codex_home: Option<String>,
    /// Id of the picked account of `engine`: the quota memory and plan window are per account.
    pub(super) account_id: Option<String>,
    /// An empty Claude model is the CLI's own default rather than [`super::DEFAULT_CLAUDE_MODEL`].
    pub(super) cli_default_model: bool,
}

/// The translate settings a turn runs on: [`read_settings`] with the model moved
/// off one that is turned off (Settings › Model).
pub(super) async fn load_settings(db: &Db) -> Result<TranslateSettings, String> {
    let mut s = read_settings(db).await?;
    allow_model(db, &mut s, None).await;
    Ok(s)
}

/// The translate settings as stored, on the `translate_engine` with its default
/// account. The model is not checked: for callers that read another field, or
/// set their own model or a run's engine on top.
pub(super) async fn read_settings(db: &Db) -> Result<TranslateSettings, String> {
    let rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    let mut s = TranslateSettings {
        node_path: "node".to_string(),
        sidecar_path: String::new(),
        codex_sidecar_path: String::new(),
        claude_path: String::new(),
        codex_path: String::new(),
        engine: "claude".to_string(),
        model: String::new(),
        claude_model: String::new(),
        codex_model: String::new(),
        style: "natural".to_string(),
        default_target: "vi".to_string(),
        claude_config_dir: None,
        codex_home: None,
        account_id: None,
        cli_default_model: false,
    };
    for row in &rows {
        let key: String = row.get("key");
        let value: String = row.get("value");
        match key.as_str() {
            "node_path" => s.node_path = value,
            "sidecar_path" => s.sidecar_path = value,
            "codex_sidecar_path" => s.codex_sidecar_path = value,
            "claude_path" => s.claude_path = value,
            "codex_path" => s.codex_path = value,
            "translate_engine" if !value.trim().is_empty() => s.engine = value,
            "translate_model" => s.claude_model = value,
            "translate_codex_model" => s.codex_model = value,
            "translate_style" if !value.trim().is_empty() => s.style = value,
            "translate_target_lang" if !value.trim().is_empty() => s.default_target = value,
            _ => {}
        }
    }
    // Anything but "codex" has always meant Claude here.
    let engine = if s.engine.trim().eq_ignore_ascii_case("codex") { "codex" } else { "claude" };
    point_engine(db, &mut s, Some(engine), None, None).await?;
    Ok(s)
}

/// The settings of a side task that names its own engine, account and model
/// (`submit_prompt_on`): the translation model is never used, so never checked.
pub(super) async fn side_task_settings(db: &Db, engine: &str, account_id: Option<&str>) -> Result<TranslateSettings, String> {
    let mut s = read_settings(db).await?;
    point_engine(db, &mut s, Some(engine), account_id, None).await?;
    Ok(s)
}

/// Fingerprint of the settings that pin a warm session — a change respawns it.
pub(super) fn signature(s: &TranslateSettings) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        s.engine.trim().to_lowercase(),
        s.model.trim(),
        s.claude_path.trim(),
        s.codex_path.trim(),
        s.claude_config_dir.as_deref().unwrap_or(""),
        s.codex_home.as_deref().unwrap_or(""),
        s.cli_default_model
    )
}

/// Point `s` at `engine` (None = `s.engine`): its translation model, moved off
/// one turned off for `project_id` (None = Settings › Model only), and its
/// account. `run_account` / `project_id` are the session's; None picks the
/// engine's default account.
pub(super) async fn apply_engine(
    db: &Db,
    s: &mut TranslateSettings,
    engine: Option<&str>,
    run_account: Option<&str>,
    project_id: Option<&str>,
) -> Result<(), String> {
    point_engine(db, s, engine, run_account, project_id).await?;
    allow_model(db, s, project_id).await;
    Ok(())
}

/// [`apply_engine`] without the model check.
async fn point_engine(
    db: &Db,
    s: &mut TranslateSettings,
    engine: Option<&str>,
    run_account: Option<&str>,
    project_id: Option<&str>,
) -> Result<(), String> {
    let engine = engine.unwrap_or(&s.engine).trim().to_ascii_lowercase();
    match engine.as_str() {
        "claude" => {
            let account = crate::commands::claude_accounts::resolve_runtime_account(db, project_id, run_account).await?;
            s.model = s.claude_model.trim().to_string();
            s.claude_config_dir = account.as_ref().map(|a| a.config_dir.clone());
            s.codex_home = None;
            s.account_id = account.map(|a| a.id);
        }
        "codex" => {
            let account = crate::commands::codex_accounts::resolve_runtime_account(db, project_id, run_account).await?;
            s.model = s.codex_model.trim().to_string();
            s.codex_home = account.as_ref().map(|a| a.home_dir.clone());
            s.claude_config_dir = None;
            s.account_id = account.map(|a| a.id);
        }
        other => return Err(format!("Unknown engine: {other}")),
    }
    s.engine = engine;
    Ok(())
}

/// The model a translation on `engine` asks for: `model`, or the Claude
/// session's default when it is empty and the CLI does not pick.
fn asked<'a>(engine: &str, model: &'a str, cli_default: bool) -> &'a str {
    match model.trim() {
        "" if engine == "claude" && !cli_default => super::DEFAULT_CLAUDE_MODEL,
        m => m,
    }
}

/// The model a translation on `engine` may run instead of `model`.
pub(super) fn translate_model_choice(
    engine: &str,
    model: &str,
    cli_default: bool,
    enabled: &EnabledModels,
    catalog: &Catalog,
) -> Allowed {
    resolve_allowed(engine, asked(engine, model, cli_default), enabled, catalog)
}

/// Move `s.model` off a model that is turned off. Left as it is while it is on, so
/// the warm session's signature does not change.
async fn allow_model(db: &Db, s: &mut TranslateSettings, project_id: Option<&str>) {
    let engine = s.engine.clone();
    let from = asked(&engine, &s.model, s.cli_default_model).to_string();
    if from.is_empty() {
        return;
    }
    let enabled = match project_id {
        Some(p) => model_policy::load_enabled_for(db, p).await,
        None => model_policy::load_enabled(db).await,
    };
    // The catalog is read only when the model is off.
    if !model_policy::is_disabled(&engine, &from, &enabled) {
        return;
    }
    let catalog = model_policy::load_catalog(db, &engine).await;
    let a = translate_model_choice(&engine, &s.model, s.cli_default_model, &enabled, &catalog);
    tracing::info!(event = "translate_model_off", engine = %engine, from = %from, to = ?a.model, reason = a.reason.as_str(), project_id);
    match a.model {
        Some(m) => s.model = m,
        None => {
            s.model.clear();
            // Claude: leave `model` out of the session options (the CLI's default).
            if engine == "claude" {
                s.cli_default_model = true;
            }
        }
    }
}

/// The settings of a call: the run's engine and account when `run_id` names a
/// run, else the translate settings. An unknown run, or a run whose account is
/// gone, falls back to the translate settings rather than failing. The model is
/// checked once, on the settings returned (the run's project list for a run).
pub(super) async fn for_run(db: &Db, run_id: Option<&str>) -> Result<TranslateSettings, String> {
    let settings = read_settings(db).await?;
    let Some(run_id) = run_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(with_global_model(db, settings).await);
    };
    let row = sqlx::query("SELECT engine, project_id, claude_account_id, codex_account_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let Some(row) = row else {
        return Ok(with_global_model(db, settings).await);
    };
    let engine: String = row.get("engine");
    let project_id: Option<String> = row.get("project_id");
    let account: Option<String> =
        row.get(if engine.trim().eq_ignore_ascii_case("codex") { "codex_account_id" } else { "claude_account_id" });
    let mut s = settings.clone();
    match apply_engine(db, &mut s, Some(&engine), account.as_deref(), project_id.as_deref()).await {
        Ok(()) => Ok(s),
        Err(e) => {
            tracing::warn!(event = "translate_run_target_failed", run_id = %run_id, error = %e);
            Ok(with_global_model(db, settings).await)
        }
    }
}

async fn with_global_model(db: &Db, mut s: TranslateSettings) -> TranslateSettings {
    allow_model(db, &mut s, None).await;
    s
}

/// The engine a blocked translation falls back to.
pub(super) fn other_engine(engine: &str) -> &'static str {
    if engine.trim().eq_ignore_ascii_case("codex") {
        "claude"
    } else {
        "codex"
    }
}

#[cfg(test)]
#[path = "translate_target_tests.rs"]
mod tests;
