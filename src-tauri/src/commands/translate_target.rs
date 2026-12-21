//! Which engine, model and account a translation turn runs on.
//!
//! A selection translated inside a session follows that session: its engine and
//! its account, read from the `runs` row (the client only names the run). Every
//! other caller uses the `translate_engine` setting with that engine's default
//! account. The model is always the engine's translation model
//! (`translate_model` / `translate_codex_model`), never the session's own, so a
//! translation stays fast.

use crate::db::Db;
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

/// The translate settings, on the `translate_engine` with its default account.
pub(super) async fn load_settings(db: &Db) -> Result<TranslateSettings, String> {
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
    apply_engine(db, &mut s, Some(engine), None, None).await?;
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

/// Point `s` at `engine` (None = `s.engine`): its translation model and its
/// account. `run_account` / `project_id` are the session's; None picks the
/// engine's default account.
pub(super) async fn apply_engine(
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

/// The settings of a call: the run's engine and account when `run_id` names a
/// run, else the translate settings. An unknown run, or a run whose account is
/// gone, falls back to the translate settings rather than failing.
pub(super) async fn for_run(db: &Db, run_id: Option<&str>) -> Result<TranslateSettings, String> {
    let settings = load_settings(db).await?;
    let Some(run_id) = run_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(settings);
    };
    let row = sqlx::query("SELECT engine, project_id, claude_account_id, codex_account_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let Some(row) = row else {
        return Ok(settings);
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
            Ok(settings)
        }
    }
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
