//! Claude model discovery — the rows the CLI's `/model` picker offers for the default runtime
//! account, read with the Agent SDK's `supportedModels()` (`sidecar/model-list.mjs`). No model
//! call: the script never sends a prompt, so a scan bills nothing.
//!
//! The list is normalized here (pinned ids only, CLI order, no duplicates) and cached per account
//! under `claude_models_cache_by_account`, like the Codex cache: a failed scan keeps the last good
//! list and records the error. The frontend merges the cached ids with its curated table.

use super::lists_sync::{emit_changed, ListKind};
use super::models::{merge_refresh, parse_cache_map, persist_entry, pick_entry, read_setting, ModelCacheEntry, ModelOption};
use crate::db::Db;
use crate::mcp_discovery::probe::ProbeSpawn;
use crate::procs::HideConsole;
use crate::runs::sidecar::{apply_claude_config_dir, augment_command_path, detach_sidecar_process_group};
use serde::Deserialize;
use std::time::Duration;
use tauri::{AppHandle, State};

/// Settings keys that hold the persisted Claude list (local-only, not backed up).
pub(super) const CLAUDE_CACHE_KEY: &str = "claude_models_cache_by_account";
pub(super) const CLAUDE_ACTIVE_KEY: &str = "claude_models_active_account_key";
/// The script gives up after 45 s; this is the app's own ceiling on top.
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const MESSAGE_CAP: usize = 200;
const SOURCE: &str = "supportedModels()";

/// One `model` line of the script.
#[derive(Deserialize)]
struct ModelLine {
    value: Option<String>,
    resolved: Option<String>,
    name: Option<String>,
}

/// The models of the script's stdout, normalized: the `default` row is dropped, a row's id is the
/// id it resolves to (else its value), anything not a pinned `claude-` id (a bare alias) or
/// carrying `[1m]` is dropped, the first row of an id wins, CLI order kept. `Err` when the script reported an error
/// or never finished.
pub fn parse_model_list(stdout: &str) -> Result<Vec<ModelOption>, String> {
    let mut models: Vec<ModelOption> = Vec::new();
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        match value.get("type").and_then(|t| t.as_str()) {
            Some("model") => {
                let Ok(row) = serde_json::from_value::<ModelLine>(value) else { continue };
                let raw = row.value.unwrap_or_default();
                if raw.trim() == "default" {
                    continue;
                }
                let id = row.resolved.filter(|r| !r.trim().is_empty()).unwrap_or(raw).trim().to_string();
                // 1M-context rows stay curated-only (their own wording, placed after the base row).
                if !id.starts_with("claude-") || id.contains("[1m]") || models.iter().any(|m| m.value == id) {
                    continue;
                }
                let label = row.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
                models.push(ModelOption { value: id, label, description: None, effort_levels: Vec::new() });
            }
            Some("done") => return Ok(models),
            Some("error") => {
                let message = value.get("error").and_then(|e| e.as_str()).unwrap_or("the model list failed");
                return Err(message.chars().take(MESSAGE_CAP).collect());
            }
            _ => {}
        }
    }
    Err("the model list ended without an answer".to_string())
}

/// Run the script for one account: `config_dir` of an app account, `None` for global (the env
/// Puppeteer was started with, like a run without an account).
async fn run_model_list(spawn: &ProbeSpawn, config_dir: Option<&str>) -> Result<Vec<ModelOption>, String> {
    let mut cmd = tokio::process::Command::new(&spawn.node);
    cmd.hide_console();
    cmd.arg(&spawn.script).arg(&spawn.cwd).current_dir(&spawn.cwd);
    augment_command_path(&mut cmd);
    if let Some(path) = crate::runs::claude_bin::sdk_override(
        spawn.claude_path.as_deref().unwrap_or_default(),
        &spawn.cwd,
    )? {
        cmd.env("PUPPETEER_CLAUDE_PATH", path);
    }
    crate::runs::host_session_env::scrub(&mut cmd);
    apply_claude_config_dir(&mut cmd, config_dir);
    // The CLI's stderr can echo config; the answer is on stdout.
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| format!("could not start the Claude model list: {e}"))?;
    crate::runs::process_tree::adopt(child.id());
    let _proc = crate::procs::track(crate::procs::ProcSpec::new(crate::procs::ProcKind::Probe, "Claude model list"), child.id());
    let output = tokio::time::timeout(spawn.timeout, child.wait_with_output())
        .await
        .map_err(|_| format!("the Claude model list gave no answer within {} ms", spawn.timeout.as_millis()))?
        .map_err(|e| format!("the Claude model list failed: {e}"))?;
    parse_model_list(&String::from_utf8_lossy(&output.stdout))
}

/// The run's node / sidecar / CLI settings (shared with the MCP probe), the script beside the
/// sidecar and a fixed folder of the app data as cwd (no project settings apply).
async fn spawn_settings(app: &AppHandle, db: &Db) -> Result<ProbeSpawn, String> {
    let probe = crate::mcp_discovery::probe::spawn_settings(app, db).await?;
    let cwd = crate::data_root::root_dir().map_err(|e| e.to_string())?.join("model-list");
    std::fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;
    Ok(ProbeSpawn { script: probe.script.with_file_name("model-list.mjs"), cwd, timeout: LIST_TIMEOUT, ..probe })
}

/// Read the Claude model list of the default runtime account (the account and env
/// `validate_claude_models` uses) and cache it. Sends no prompt. A failed read keeps the last
/// good list; the error is on the returned entry.
#[tauri::command]
pub async fn discover_claude_models(app: AppHandle, db: State<'_, Db>) -> Result<ModelCacheEntry, String> {
    let db = db.inner();
    let account = crate::commands::claude_accounts::default_runtime_account(db).await?;
    let account_key = account
        .as_ref()
        .map(|a| a.id.clone())
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| "default".to_string());
    let account_label = account
        .as_ref()
        .map(|a| a.label.clone())
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| "Global Claude profile".to_string());
    let config_dir = account.as_ref().map(|a| a.config_dir.clone());

    let outcome = match spawn_settings(&app, db).await {
        Ok(spawn) => run_model_list(&spawn, config_dir.as_deref()).await,
        Err(e) => Err(e),
    };
    let prev = parse_cache_map(read_setting(db, CLAUDE_CACHE_KEY).await.as_deref()).remove(&account_key);
    let entry = merge_refresh(prev, &account_key, &account_label, SOURCE, outcome);
    persist_entry(db, CLAUDE_CACHE_KEY, CLAUDE_ACTIVE_KEY, &account_key, &entry).await?;
    emit_changed(&app, ListKind::ModelCatalog);
    // A paired phone only re-reads the lists on this signal; a failed scan changed nothing.
    if entry.error.is_none() {
        crate::model_policy::notify_changed(&app);
    }
    Ok(entry)
}

/// The cached Claude model list of the active account (else `default`, else any), with no scan
/// triggered — for the Remote Control forwarder, so the controller offers what the desktop does.
/// Empty when nothing was scanned: the controller then shows its curated table.
pub async fn active_models(db: &Db) -> Vec<ModelOption> {
    let map = parse_cache_map(read_setting(db, CLAUDE_CACHE_KEY).await.as_deref());
    let key = read_setting(db, CLAUDE_ACTIVE_KEY).await.filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "default".to_string());
    pick_entry(&map, &key).map(|e| e.models.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `model-list.mjs` printed for a real account (2026-12-10).
    const SCAN: &str = r#"{"type":"model","value":"default","resolved":"claude-opus-5-5","name":"Default (recommended)"}
{"type":"model","value":"opus","resolved":"claude-opus-5-5","name":"Opus 5.5"}
{"type":"model","value":"claude-fable-5-2","resolved":"claude-fable-5-2","name":"Fable 5.2"}
{"type":"model","value":"sonnet","resolved":"claude-sonnet-5-5","name":"Sonnet 5.5"}
{"type":"model","value":"haiku","resolved":"claude-haiku-5-5","name":"Haiku 5.5"}
{"type":"model","value":"fable","resolved":"claude-fable-5-1","name":"Fable 5.1"}
{"type":"model","value":"claude-haiku-4-5-20251001","resolved":"claude-haiku-4-5-20251001","name":"Haiku 4.5"}
{"type":"model","value":"claude-sonnet-5","resolved":"claude-sonnet-5","name":"Sonnet 5"}
{"type":"model","value":"claude-opus-5","resolved":"claude-opus-5","name":"Opus 5"}
{"type":"model","value":"claude-fable-5","resolved":"claude-fable-5","name":"Fable 5"}
{"type":"model","value":"claude-opus-4-8","resolved":"claude-opus-4-8","name":"Opus 4.8"}
{"type":"model","value":"claude-opus-4-7","resolved":"claude-opus-4-7","name":"Opus 4.7"}
{"type":"model","value":"claude-opus-4-6","resolved":"claude-opus-4-6","name":"Opus 4.6"}
{"type":"model","value":"claude-sonnet-4-6","resolved":"claude-sonnet-4-6","name":"Sonnet 4.6"}
{"type":"done","count":14}
"#;

    fn ids(models: &[ModelOption]) -> Vec<&str> {
        models.iter().map(|m| m.value.as_str()).collect()
    }

    #[test]
    fn a_real_scan_gives_the_pinned_ids_in_cli_order() {
        let models = parse_model_list(SCAN).unwrap();
        assert_eq!(
            ids(&models),
            [
                "claude-opus-5-5",
                "claude-fable-5-2",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "claude-fable-5-1",
                "claude-haiku-4-5-20251001",
                "claude-sonnet-5",
                "claude-opus-5",
                "claude-fable-5",
                "claude-opus-4-8",
                "claude-opus-4-7",
                "claude-opus-4-6",
                "claude-sonnet-4-6",
            ]
        );
        // `default` resolves to Opus 5.5 too, but is dropped: the `opus` row names it.
        assert_eq!(models[0].label, "Opus 5.5");
        assert!(models.iter().all(|m| m.description.is_none() && m.effort_levels.is_empty()));
    }

    #[test]
    fn rows_without_a_pinned_id_are_dropped_and_noise_is_ignored() {
        let out = "starting…\n\
            {\"type\":\"model\",\"value\":\"claude-new-1\",\"resolved\":null,\"name\":null}\n\
            {\"type\":\"model\",\"value\":\"sonnet\",\"resolved\":null,\"name\":\"Sonnet\"}\n\
            {not json\n\
            {\"type\":\"other\"}\n\
            {\"type\":\"model\",\"value\":\"claude-new-1\",\"resolved\":\"\",\"name\":\"Again\"}\n\
            {\"type\":\"done\",\"count\":3}\n";
        let models = parse_model_list(out).unwrap();
        assert_eq!(ids(&models), ["claude-new-1"]);
        // No name: the id is the label.
        assert_eq!(models[0].label, "claude-new-1");
    }

    #[test]
    fn one_m_context_ids_are_left_to_the_curated_table() {
        let out = "{\"type\":\"model\",\"value\":\"opus[1m]\",\"resolved\":\"claude-opus-5-5[1m]\",\"name\":\"Opus 5.5 (1M)\"}\n\
            {\"type\":\"model\",\"value\":\"claude-sonnet-6[1m]\",\"resolved\":null,\"name\":null}\n\
            {\"type\":\"model\",\"value\":\"opus\",\"resolved\":\"claude-opus-5-5\",\"name\":\"Opus 5.5\"}\n\
            {\"type\":\"done\",\"count\":3}\n";
        assert_eq!(ids(&parse_model_list(out).unwrap()), ["claude-opus-5-5"]);
    }

    #[test]
    fn an_error_line_or_no_done_line_is_an_error() {
        assert_eq!(parse_model_list("{\"type\":\"error\",\"error\":\"not logged in\"}\n").unwrap_err(), "not logged in");
        let long = format!("{{\"type\":\"error\",\"error\":\"{}\"}}", "x".repeat(500));
        assert_eq!(parse_model_list(&long).unwrap_err().len(), MESSAGE_CAP);
        let cut = "{\"type\":\"model\",\"value\":\"claude-opus-5\",\"resolved\":null,\"name\":\"Opus 5\"}\n";
        assert_eq!(parse_model_list(cut).unwrap_err(), "the model list ended without an answer");
    }

    #[tokio::test]
    async fn the_forwarder_gets_the_active_accounts_list() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").execute(&db).await.unwrap();
        assert!(active_models(&db).await.is_empty());
        let one = |id: &str| Ok(vec![ModelOption { value: id.to_string(), label: id.to_string(), description: None, effort_levels: Vec::new() }]);
        let work = merge_refresh(None, "work", "Work", SOURCE, one("claude-opus-5"));
        let home = merge_refresh(None, "home", "Home", SOURCE, one("claude-sonnet-5"));
        persist_entry(&db, CLAUDE_CACHE_KEY, CLAUDE_ACTIVE_KEY, "work", &work).await.unwrap();
        persist_entry(&db, CLAUDE_CACHE_KEY, CLAUDE_ACTIVE_KEY, "home", &home).await.unwrap();
        // The last scanned account is the active one.
        assert_eq!(ids(&active_models(&db).await), ["claude-sonnet-5"]);
    }

    #[test]
    fn a_failed_scan_keeps_the_last_good_list() {
        let first = merge_refresh(None, "acc", "Work", SOURCE, parse_model_list(SCAN));
        assert_eq!(first.models.len(), 13);
        let refreshed_at = first.refreshed_at.clone();
        assert!(refreshed_at.is_some());
        let failed = merge_refresh(Some(first), "acc", "Work", SOURCE, Err("not logged in".to_string()));
        assert_eq!(failed.models.len(), 13);
        assert_eq!(failed.refreshed_at, refreshed_at);
        assert_eq!(failed.error.as_deref(), Some("not logged in"));
        assert!(failed.error_at.is_some());
    }
}
