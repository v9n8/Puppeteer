//! The plan-usage probes behind the "Refresh" of a usage badge, callable off
//! the Tauri command path (the auto-balancer refreshes a stale swap target
//! with them). Moved from `stats.rs`; the bodies are unchanged apart from
//! taking `&Db` / `Option<&str>` instead of Tauri state. `stats` keeps the commands.

use super::stats::{claude_plan_usage_key, codex_plan_usage_key, load_plan_usage_key, PlanUsage};
use crate::db::Db;
use crate::procs::HideConsole;
use crate::runs::sidecar::{
    apply_claude_config_dir, augment_command_path, detach_sidecar_process_group, persist_plan_init_rate_limits,
    persist_plan_rate_limit_event, persist_plan_usage, resolve_codex_sidecar, resolve_sidecar,
};
use sqlx::Row;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time;

/// Probe Claude `/usage` for `account_id` (omitted = the default account),
/// persist the snapshot to that login's key and return it.
pub(crate) async fn refresh_claude_usage(
    app: &AppHandle,
    db: &Db,
    account_id: Option<&str>,
) -> Result<Option<PlanUsage>, String> {
    let rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    let mut node_path = "node".to_string();
    let mut sidecar_path = String::new();
    let mut claude_path = "claude".to_string();
    for row in &rows {
        let key: String = row.get("key");
        let value: String = row.get("value");
        match key.as_str() {
            "node_path" => node_path = value,
            "sidecar_path" => sidecar_path = value,
            "claude_path" => claude_path = value,
            _ => {}
        }
    }

    // A fixed folder of the app data, as the model list: `/usage` needs no project, and in a
    // project's folder the CLI would apply that repo's own settings and hooks unasked (AF-22).
    let cwd = crate::data_root::root_dir().map_err(|e| e.to_string())?.join("usage-probe");
    std::fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;

    let (node_bin, sidecar_script) = resolve_sidecar(&app, &node_path, &sidecar_path)?;
    let mut cmd = Command::new(&node_bin);
    cmd.hide_console();
    cmd.current_dir(&cwd).arg(&sidecar_script);
    augment_command_path(&mut cmd);
    if claude_path != "claude" && !claude_path.trim().is_empty() {
        cmd.env("PUPPETEER_CLAUDE_PATH", &claude_path);
    }
    // Probe /usage for a specific Claude account when `account_id` is given
    // (per-account badge refresh), else the default account's profile (if any).
    let claude_account = crate::commands::claude_accounts::resolve_runtime_account(
        db,
        None,
        account_id,
    )
    .await?;
    crate::runs::host_session_env::scrub(&mut cmd);
    apply_claude_config_dir(&mut cmd, claude_account.as_ref().map(|a| a.config_dir.as_str()));
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);

    // The probe's numbers are as of now: a run's read landing meanwhile is newer (RT-15).
    let probe_origin = crate::runs::plan_usage_order::Origin::now("probe", account_id);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn usage probe ({}): {}", node_bin, e))?;
    crate::runs::process_tree::adopt(child.id());
    let _proc = crate::procs::track(
        crate::procs::ProcSpec::new(crate::procs::ProcKind::Probe, "Usage check (claude)"),
        child.id(),
    );
    let mut stdin = child.stdin.take().ok_or("usage probe stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("usage probe stdout unavailable")?;
    let mut lines = BufReader::new(stdout).lines();

    let probe = serde_json::json!({
        "type": "usage_probe",
        "options": { "cwd": cwd.to_string_lossy() },
    });
    stdin
        .write_all(format!("{}\n", probe).as_bytes())
        .await
        .map_err(|e| format!("write usage probe: {}", e))?;
    stdin.flush().await.map_err(|e| format!("flush usage probe: {}", e))?;

    let db_pool = db.clone();
    // The idle probe runs on the resolved account (requested or default), so its
    // snapshot lands under that account's key (or the global key when none).
    let plan_usage_key = claude_plan_usage_key(claude_account.as_ref().map(|a| a.id.as_str()));
    let read_usage = async {
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            match value.get("type").and_then(|v| v.as_str()) {
                Some("_puppeteer_usage") => {
                    if let Some(usage) = value.get("usage") {
                        if usage
                            .get("rate_limits_available")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false)
                            && usage.get("rate_limits").and_then(|v| v.as_object()).is_some()
                        {
                            if persist_plan_usage(&db_pool, &plan_usage_key, usage, &probe_origin).await {
                                let _ = app.emit("plan_usage_updated", serde_json::json!({ "source": "probe" }));
                                return Ok(true);
                            }
                        }
                    }
                }
                Some("system") => {
                    if persist_plan_init_rate_limits(&db_pool, &plan_usage_key, &value, &probe_origin).await {
                        let _ = app.emit("plan_usage_updated", serde_json::json!({ "source": "probe" }));
                        return Ok(true);
                    }
                }
                Some("rate_limit_event") => {
                    if persist_plan_rate_limit_event(&db_pool, &plan_usage_key, &value, &probe_origin).await {
                        let _ = app.emit("plan_usage_updated", serde_json::json!({ "source": "probe" }));
                        return Ok(true);
                    }
                }
                Some("_puppeteer_done") | Some("_puppeteer_closed") => return Ok(false),
                Some("_puppeteer_error") => return Err(probe_error(&value, "usage probe failed")),
                _ => {}
            }
        }
        Ok(false)
    };

    let outcome = time::timeout(std::time::Duration::from_secs(15), read_usage).await;
    if let Some(pid) = child.id() {
        crate::runs::sidecar::kill_process_group(pid);
    }
    let _ = child.kill().await;

    match outcome {
        // Return the snapshot of the account actually probed, not the default's.
        Ok(Ok(true)) => load_plan_usage_key(db, &plan_usage_key).await,
        Ok(Ok(false)) => Err("usage probe completed without a fresh usage snapshot".to_string()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("usage probe timed out".to_string()),
    }
}

/// Probe Codex now for fresh plan rate-limits via the app-server
/// `account/rateLimits/read` RPC (no thread, no turn, no quota spend). Spawns the
/// Codex sidecar in probe mode under `account_id`'s `CODEX_HOME` (omitted = the
/// shared `~/.codex` login), persists the returned snapshot to that login's key
/// ([`codex_plan_usage_key`]), and returns it. Mirrors [`refresh_claude_usage`].
pub(crate) async fn refresh_codex_usage(
    app: &AppHandle,
    db: &Db,
    account_id: Option<&str>,
) -> Result<Option<PlanUsage>, String> {
    // Errors when the account is gone, rather than probing the shared login.
    let account = match account_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => crate::commands::codex_accounts::resolve_runtime_account(db, None, Some(id)).await?,
        None => None,
    };
    let plan_usage_key = codex_plan_usage_key(account.as_ref().map(|a| a.id.as_str()));

    let rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    let mut node_path = "node".to_string();
    let mut codex_sidecar_path = String::new();
    let mut codex_path = "codex".to_string();
    for row in &rows {
        let key: String = row.get("key");
        let value: String = row.get("value");
        match key.as_str() {
            "node_path" => node_path = value,
            "codex_sidecar_path" => codex_sidecar_path = value,
            "codex_path" => codex_path = value,
            _ => {}
        }
    }

    // As the Claude probe: the rate-limits read needs no project, and in a project's folder
    // the app-server could pick up that repo's `.codex/` or `AGENTS.md` unasked.
    let cwd = codex_probe_dir(&crate::data_root::root_dir().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;

    let codex = crate::runs::codex_bin::resolve_codex(&codex_path).await?;
    let (node_bin, sidecar_script) = resolve_codex_sidecar(&app, &node_path, &codex_sidecar_path)?;
    let mut cmd = Command::new(&node_bin);
    cmd.hide_console();
    cmd.current_dir(&cwd).arg(&sidecar_script);
    augment_command_path(&mut cmd);
    cmd.env("PUPPETEER_CODEX_USAGE_PROBE", "1");
    codex.apply_env(&mut cmd);
    crate::runs::sidecar::apply_codex_home(&mut cmd, account.as_ref().map(|a| a.home_dir.as_str()));
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn codex usage probe ({}): {}", node_bin, e))?;
    crate::runs::process_tree::adopt(child.id());
    let _proc = crate::procs::track(
        crate::procs::ProcSpec::new(crate::procs::ProcKind::Probe, "Usage check (codex)"),
        child.id(),
    );
    let stdout = child.stdout.take().ok_or("codex usage probe stdout unavailable")?;
    let mut lines = BufReader::new(stdout).lines();

    let db_pool = db.clone();
    let read_usage = async {
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            match value.get("type").and_then(|v| v.as_str()) {
                Some("_puppeteer_usage") => {
                    if let Some(rl) = value.get("usage").and_then(|u| u.get("rate_limits")) {
                        if crate::commands::codex_sessions::persist_codex_plan_usage(&db_pool, &plan_usage_key, rl).await {
                            let _ = app.emit("plan_usage_updated", serde_json::json!({ "provider": "codex", "source": "probe" }));
                            super::account_balance::request_eval(&app, super::account_balance::BalanceEngine::Codex);
                            return Ok(true);
                        }
                    }
                }
                Some("_puppeteer_done") | Some("_puppeteer_closed") => return Ok(false),
                Some("_puppeteer_error") => return Err(probe_error(&value, "codex usage probe failed")),
                _ => {}
            }
        }
        Ok(false)
    };

    let outcome = time::timeout(std::time::Duration::from_secs(15), read_usage).await;
    if let Some(pid) = child.id() {
        crate::runs::sidecar::kill_process_group(pid);
    }
    let _ = child.kill().await;

    match outcome {
        Ok(Ok(true)) => load_plan_usage_key(db, &plan_usage_key).await,
        Ok(Ok(false)) => Err("codex usage probe completed without a fresh usage snapshot".to_string()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("codex usage probe timed out".to_string()),
    }
}

/// The message of a probe's `_puppeteer_error`, or `fallback` when it has none.
/// The CLI's error text goes to the UI, so it is redacted here, once.
fn probe_error(value: &serde_json::Value, fallback: &str) -> String {
    match value.get("error").and_then(|v| v.as_str()) {
        Some(err) => crate::runs::transcript::redact(err),
        None => fallback.to_string(),
    }
}

/// The Codex probe's cwd: a fixed folder of the app data, created if missing.
fn codex_probe_dir(root: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let dir = root.join("codex-usage-probe");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codex_probe_runs_outside_every_project() {
        let src = include_str!("plan_usage_refresh.rs").replace("\r\n", "\n");
        let start = src.find("async fn refresh_codex_usage(").unwrap();
        let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
        assert!(!body.contains("FROM projects"), "no project folder as the probe's cwd");
        assert!(body.contains("codex_probe_dir(&crate::data_root::root_dir()"), "a fixed folder of the app data");
    }

    #[test]
    fn a_probe_error_is_redacted_before_it_reaches_the_ui() {
        let value = serde_json::json!({
            "type": "_puppeteer_error",
            "error": "auth failed for key sk-ant-api03-AbCdEf0123456789xyz",
        });
        for fallback in ["usage probe failed", "codex usage probe failed"] {
            let msg = probe_error(&value, fallback);
            assert_eq!(msg, "auth failed for key [redacted]");
        }
    }

    #[test]
    fn a_probe_error_without_text_keeps_the_default_message() {
        let value = serde_json::json!({ "type": "_puppeteer_error" });
        assert_eq!(probe_error(&value, "usage probe failed"), "usage probe failed");
        assert_eq!(probe_error(&value, "codex usage probe failed"), "codex usage probe failed");
    }

    #[test]
    fn both_probe_error_arms_go_through_the_redacting_helper() {
        let src = include_str!("plan_usage_refresh.rs").replace("\r\n", "\n");
        let raw = ["return Err(err", ".to_string());"].concat();
        assert!(!src.contains(&raw), "no raw sidecar error returned to the UI");
        let arm = [r#"Some("_puppeteer_error") => "#, "return Err(probe_error(&value, "].concat();
        assert_eq!(src.matches(&arm).count(), 2, "the Claude and the Codex arm");
    }

    #[test]
    fn the_codex_probe_folder_is_created_under_the_data_root() {
        let root = std::env::temp_dir().join(format!("puppeteer-codex-probe-{}", uuid::Uuid::new_v4()));
        let dir = codex_probe_dir(&root).unwrap();
        assert_eq!(dir, root.join("codex-usage-probe"));
        assert!(dir.is_dir(), "created when missing");
        // An existing folder is reused.
        assert_eq!(codex_probe_dir(&root).unwrap(), dir);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
