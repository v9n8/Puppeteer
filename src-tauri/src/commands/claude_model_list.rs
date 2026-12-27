//! Claude model discovery — the rows the CLI's `/model` picker offers for the selected runtime
//! account, read with the Agent SDK's `supportedModels()` (`sidecar/model-list.mjs`). No model
//! call: the script never sends a prompt, so a scan bills nothing.
//!
//! The list is normalized here (pinned ids only, CLI order, no duplicates) and cached per account
//! under `claude_models_cache_by_account`, like the Codex cache: a failed scan keeps the last good
//! list and records the error.

use super::lists_sync::{emit_changed, ListKind};
use super::models::{output_or_kill_group, refresh, Discovery, ModelCacheEntry, ModelOption};
use crate::db::Db;
use crate::mcp_discovery::probe::ProbeSpawn;
use crate::model_policy::AliasMap;
use crate::procs::HideConsole;
use crate::runs::sidecar::{apply_claude_config_dir, augment_command_path, detach_sidecar_process_group};
use serde::Deserialize;
use std::time::Duration;
use tauri::{AppHandle, State};

/// Settings keys that hold the persisted Claude list (not backed up).
pub(super) const CLAUDE_CACHE_KEY: &str = "claude_models_cache_by_account";
/// The script gives up after 45 s; this is the app's own ceiling on top.
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const MESSAGE_CAP: usize = 200;

/// One `model` line of the script.
#[derive(Deserialize)]
struct ModelLine {
    value: Option<String>,
    resolved: Option<String>,
    name: Option<String>,
}

/// Keep full pinned IDs in CLI order, including explicit context variants, and the
/// id each alias resolves to (`haiku` → `claude-haiku-5-5`, `default` included).
fn parse_model_list(stdout: &str) -> Result<Discovery, String> {
    let mut reported_default = None;
    let mut aliases = AliasMap::new();
    let mut models: Vec<ModelOption> = Vec::new();
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        match value.get("type").and_then(|t| t.as_str()) {
            Some("model") => {
                let Ok(row) = serde_json::from_value::<ModelLine>(value) else { continue };
                let raw = row.value.unwrap_or_default();
                // The model policy turns an alias off with the id it runs (first line wins, CLI order).
                let alias = raw.trim();
                if let Some(id) = row.resolved.as_deref().map(str::trim).filter(|r| !r.is_empty() && !alias.is_empty() && *r != alias) {
                    aliases.entry(alias.to_owned()).or_insert_with(|| id.to_owned());
                }
                if alias == "default" {
                    reported_default = row.resolved.map(|s| s.trim().to_owned());
                    continue;
                }
                let id = row.resolved.filter(|r| !r.trim().is_empty()).unwrap_or(raw).trim().to_string();
                if !id.starts_with("claude-") || models.iter().any(|m| m.value == id) {
                    continue;
                }
                let label = row.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
                models.push(ModelOption { value: id, label, description: None, effort_levels: Vec::new(), context_window: None });
            }
            Some("done") => return Ok(Discovery { models, reported_default, aliases }),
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
async fn run_model_list(spawn: &ProbeSpawn, config_dir: Option<&str>) -> Result<Discovery, String> {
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
    let output = output_or_kill_group(child, spawn.timeout)
        .await
        .ok_or_else(|| format!("the Claude model list gave no answer within {} ms", spawn.timeout.as_millis()))?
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

pub(super) async fn discover(app: &AppHandle, db: &Db, config_dir: Option<&str>) -> Result<Discovery, String> {
    run_model_list(&spawn_settings(app, db).await?, config_dir).await
}

#[tauri::command]
pub async fn discover_claude_models(
    app: AppHandle, db: State<'_, Db>, account_id: Option<String>,
) -> Result<ModelCacheEntry, String> {
    let entry = refresh(&app, db.inner(), "claude", account_id.as_deref()).await?;
    emit_changed(&app, ListKind::ModelCatalog);
    Ok(entry)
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
        let scan = parse_model_list(SCAN).unwrap();
        assert_eq!(scan.reported_default.as_deref(), Some("claude-opus-5-5"));
        let models = &scan.models;
        assert_eq!(
            ids(models),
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
        // Every alias keeps the id it runs; a pinned id is no alias.
        let aliases: Vec<_> = scan.aliases.iter().map(|(a, id)| (a.as_str(), id.as_str())).collect();
        assert_eq!(
            aliases,
            [
                ("default", "claude-opus-5-5"),
                ("fable", "claude-fable-5-1"),
                ("haiku", "claude-haiku-5-5"),
                ("opus", "claude-opus-5-5"),
                ("sonnet", "claude-sonnet-5-5"),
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
        let scan = parse_model_list(out).unwrap();
        // `sonnet` resolved to nothing: no alias is kept.
        assert!(scan.aliases.is_empty(), "{:?}", scan.aliases);
        let models = scan.models;
        assert_eq!(ids(&models), ["claude-new-1"]);
        // No name: the id is the label.
        assert_eq!(models[0].label, "claude-new-1");
    }

    #[test]
    fn one_m_context_ids_are_distinct_discovery_rows() {
        let out = "{\"type\":\"model\",\"value\":\"opus[1m]\",\"resolved\":\"claude-opus-5-5[1m]\",\"name\":\"Opus 5.5 (1M)\"}\n\
            {\"type\":\"model\",\"value\":\"claude-sonnet-6[1m]\",\"resolved\":null,\"name\":null}\n\
            {\"type\":\"model\",\"value\":\"opus\",\"resolved\":\"claude-opus-5-5\",\"name\":\"Opus 5.5\"}\n\
            {\"type\":\"done\",\"count\":3}\n";
        let scan = parse_model_list(out).unwrap();
        assert_eq!(ids(&scan.models), ["claude-opus-5-5[1m]", "claude-sonnet-6[1m]", "claude-opus-5-5"]);
        // The 1M alias is its own entry, like its id.
        let aliases: Vec<_> = scan.aliases.iter().map(|(a, id)| (a.as_str(), id.as_str())).collect();
        assert_eq!(aliases, [("opus", "claude-opus-5-5"), ("opus[1m]", "claude-opus-5-5[1m]")]);
    }

    #[test]
    fn an_error_line_or_no_done_line_is_an_error() {
        assert_eq!(parse_model_list("{\"type\":\"error\",\"error\":\"not logged in\"}\n").unwrap_err(), "not logged in");
        let long = format!("{{\"type\":\"error\",\"error\":\"{}\"}}", "x".repeat(500));
        assert_eq!(parse_model_list(&long).unwrap_err().len(), MESSAGE_CAP);
        let cut = "{\"type\":\"model\",\"value\":\"claude-opus-5\",\"resolved\":null,\"name\":\"Opus 5\"}\n";
        assert_eq!(parse_model_list(cut).unwrap_err(), "the model list ended without an answer");
    }

    /// The CLI the script starts is a grandchild in its group: a timeout must not leave it running.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_timed_out_model_list_takes_its_whole_group() {
        use crate::mcp_discovery::probe::timeout_tests::{group_gone, sleeper};
        let spawn = sleeper(Duration::from_millis(200));
        assert_eq!(run_model_list(&spawn, None).await.err().unwrap(), "the Claude model list gave no answer within 200 ms");
        assert!(group_gone(&spawn.cwd).await, "the model list's grandchild still runs");
    }
}
