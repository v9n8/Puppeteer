//! Model catalog support — both engines' lists are DISCOVERED and cached.
//!
//! An available profile is scanned once. Explicit refreshes use the same lifecycle.
//! Only the separate, user-requested Claude validation runs billed turns.

mod catalog;
pub(crate) use catalog::{default_model_id, eligible_model_ids, preferred, reconcile_soon, replacement, snapshot};
pub(super) use catalog::{invalidate, refresh, Discovery};
#[cfg(test)]
pub(crate) use catalog::tests as fixtures;

use super::lists_sync::{emit_changed, ListKind};
use crate::db::Db;
use crate::runs::sidecar::{
    apply_claude_config_dir, augment_command_path, detach_process_group, resolve_sidecar,
};
use crate::procs::HideConsole;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sqlx::Row;
use std::collections::HashMap;
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A model choice surfaced to the UI (mirrors the frontend SelectOption).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModelOption {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    /// Reasoning effort levels the model takes (Codex: `supported_reasoning_levels`
    /// of `codex debug models`). Empty when the catalog does not say; caches
    /// written before this field read back empty too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effort_levels: Vec<String>,
    /// The Codex catalog default, before a session reports its effective limit.
    #[serde(default, deserialize_with = "deserialize_context_window", skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

fn catalog_context_window(value: &Value) -> Option<u64> {
    // The value travels through JavaScript, which must be able to represent it exactly.
    value.as_u64().filter(|n| (1..=9_007_199_254_740_991).contains(n))
}

pub(crate) fn deserialize_context_window<'de, D: Deserializer<'de>>(de: D) -> Result<Option<u64>, D::Error> {
    Value::deserialize(de).map(|value| catalog_context_window(&value))
}

/// One persisted cache entry, keyed by account/profile. Stored as JSON inside
/// the `settings` table under the `*_models_cache_by_account` keys so the schema
/// is unchanged. Legacy entries have no provenance and are never offered.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModelCacheEntry {
    /// Account/profile key this cache belongs to ("default" when global).
    pub account_key: String,
    /// Human-friendly label shown so the user knows which account the cache is for.
    pub account_label: String,
    /// Where the list came from, e.g. "supportedModels()" or "codex debug models".
    pub source: String,
    /// ISO timestamp of the last SUCCESSFUL refresh (kept across failed refreshes).
    pub refreshed_at: Option<String>,
    /// Normalized model list from the last successful refresh.
    pub models: Vec<ModelOption>,
    /// Error message from the last FAILED refresh (cleared on success).
    pub error: Option<String>,
    /// ISO timestamp of the last failed refresh.
    pub error_at: Option<String>,
    #[serde(default)]
    pub lifetime: String,
    #[serde(default)]
    pub fingerprint: String,
    pub reported_default: Option<String>,
    /// Claude alias → the id it runs, from the last successful scan (none for Codex).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub aliases: crate::model_policy::AliasMap,
    pub scanning: Option<String>,
    /// The last sign-in check failed without saying "signed out": the verified
    /// list of this lifetime stays, shown with this warning.
    #[serde(default)]
    pub check_error: Option<String>,
}

/// Settings keys that hold the persisted caches.
const CODEX_CACHE_KEY: &str = "codex_models_cache_by_account";


/// The typed cache blob returned to the frontend so it can hydrate its store
/// without triggering any discovery.
#[derive(Debug, Serialize)]
pub struct ModelCaches {
    pub codex: HashMap<String, ModelCacheEntry>,
    pub codex_active_key: String,
    /// The Claude `supportedModels()` list per account (`discover_claude_models`).
    pub claude: HashMap<String, ModelCacheEntry>,
    pub claude_active_key: String,
    /// Last validation sweep per account — which pinned Claude ids still work.
    pub claude_validation: HashMap<String, ModelValidationReport>,
    pub claude_validation_active_key: String,
}

// ── settings helpers ─────────────────────────────────────────────────────────

async fn read_setting(db: &Db, key: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
}

async fn write_setting(db: &Db, key: &str, value: &str) -> Result<(), String> {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Parse a stored `*_models_cache_by_account` JSON object into a key → entry map.
/// Malformed / missing values decode to an empty map rather than erroring.
pub(super) fn parse_cache_map(raw: Option<&str>) -> HashMap<String, ModelCacheEntry> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, ModelCacheEntry>>(raw).unwrap_or_default()
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ── Claude validation (`claude -p` probe per model) ───────────────────────────

/// One model's verdict from the last validation sweep.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModelValidation {
    pub model: String,
    /// True when a real turn through the sidecar completed AND the model id was
    /// honored (not silently swapped for a fallback).
    pub ok: bool,
    /// Why it failed, trimmed to something a tooltip can hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The persisted result of checking Claude model ids against one account. Not a
/// catalog (that is the `supportedModels()` cache): it only records which ids
/// still work, per id, merged across checks.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ModelValidationReport {
    pub account_key: String,
    pub account_label: String,
    /// ISO timestamp of the sweep that produced `results`.
    pub checked_at: String,
    pub results: Vec<ModelValidation>,
}

/// Settings key holding the validation reports, keyed by account.
const CLAUDE_VALIDATION_KEY: &str = "claude_model_validation_by_account";


/// How many probes run at once. Each check is a real (tiny) billed turn, so keep
/// the burst small — both to stay gentle on the rate limiter and because each
/// probe spawns its own node sidecar.
const VALIDATE_CONCURRENCY: usize = 3;

/// Seconds a single probe may take before it is treated as a failure.
const VALIDATE_TIMEOUT_SECS: u64 = 120;

/// Emitted as a sweep starts and after each batch of probes, for the
/// "Scanning 3/8 models" line of Settings › Model (V3-63).
const VALIDATE_PROGRESS_EVENT: &str = "claude_models_validate_progress";

#[derive(Clone, Serialize)]
struct ValidateProgress<'a> {
    done: usize,
    total: usize,
    account_label: &'a str,
}

/// Everything a probe needs to spawn a sidecar, resolved once per sweep.
#[derive(Clone)]
struct ProbeEnv {
    node_bin: String,
    sidecar_script: std::path::PathBuf,
    claude_path: String,
    config_dir: Option<String>,
}

/// Probe one model id by running the shortest possible real turn THROUGH THE
/// SIDECAR — the same Agent SDK path a run uses, so the binary the SDK resolves
/// (its bundled CLI, or `PUPPETEER_CLAUDE_PATH` when the user set a custom one) is
/// exactly the one a real run would use. A direct `claude --model` spawn can hit
/// a different binary and give a false verdict; it also can't see that the SDK
/// silently falls back to a default when the id is unrecognized. The sidecar
/// resolves both cases and replies `_puppeteer_valid` / `_puppeteer_invalid`.
async fn probe_claude_model(env: ProbeEnv, model: String) -> ModelValidation {
    let fail = |model: String, msg: String| ModelValidation {
        model,
        ok: false,
        error: Some(msg),
    };

    let cwd = std::env::temp_dir();
    let mut cmd = tokio::process::Command::new(&env.node_bin);
    cmd.hide_console();
    cmd.current_dir(&cwd).arg(&env.sidecar_script);
    augment_command_path(&mut cmd);
    // Match a real run: only pin the binary when a custom path is configured,
    // otherwise let the SDK use its bundled CLI (see commands/runs.rs).
    match crate::runs::claude_bin::sdk_override(&env.claude_path, &cwd) {
        Ok(Some(path)) => { cmd.env("PUPPETEER_CLAUDE_PATH", path); }
        Ok(None) => {}
        Err(e) => return fail(model, e),
    }
    crate::runs::host_session_env::scrub(&mut cmd);
    apply_claude_config_dir(&mut cmd, env.config_dir.as_deref());
    // A probe is never resumed: no transcript under the temp dir's project slug.
    cmd.env("PUPPETEER_NO_PERSIST", "1");
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    crate::runs::sidecar::detach_sidecar_process_group(&mut cmd);
    cmd.kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(model, format!("Failed to spawn sidecar: {e}")),
    };
    crate::runs::process_tree::adopt(child.id());
    let _proc = crate::procs::track(
        crate::procs::ProcSpec::new(
            crate::procs::ProcKind::Probe,
            format!("Model check ({model})"),
        ),
        child.id(),
    );
    let Some(stdout) = child.stdout.take() else {
        return fail(model, "sidecar produced no stdout".to_string());
    };
    let Some(mut stdin) = child.stdin.take() else {
        return fail(model, "sidecar produced no stdin".to_string());
    };

    let req = serde_json::json!({
        "type": "validate_model",
        "options": { "model": model, "cwd": cwd.to_string_lossy() },
    });
    if let Err(e) = stdin.write_all(format!("{req}\n").as_bytes()).await {
        return fail(model, format!("Failed to send request: {e}"));
    }
    stdin.flush().await.ok();

    let drain = async {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let line = line.trim();
            if !line.starts_with('{') {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            match v.get("type").and_then(|x| x.as_str()) {
                Some("_puppeteer_valid") => return ModelValidation { model: model.clone(), ok: true, error: None },
                Some("_puppeteer_invalid") | Some("_puppeteer_error") => {
                    let msg = v
                        .get("error")
                        .and_then(|e| e.as_str())
                        .map(|s| s.chars().take(300).collect())
                        .unwrap_or_else(|| "Validation failed".to_string());
                    return fail(model.clone(), msg);
                }
                _ => {}
            }
        }
        fail(model.clone(), "Sidecar closed without a verdict".to_string())
    };

    let verdict = match tokio::time::timeout(Duration::from_secs(VALIDATE_TIMEOUT_SECS), drain).await
    {
        Ok(v) => v,
        Err(_) => fail(model.clone(), format!("Timed out after {VALIDATE_TIMEOUT_SECS}s")),
    };
    let _ = child.start_kill();
    let _ = child.wait().await;
    drop(stdin);
    verdict
}

/// Check the given Claude model ids against the default account by running a
/// one-word turn on each through the sidecar (a billed turn each), then merge the
/// verdicts into the account's report: ids not checked this time keep theirs.
/// Only this answers "is THIS id still served?" — the `supportedModels()` list
/// says what the CLI offers, not what the account can run.
#[tauri::command]
pub async fn validate_claude_models(
    app: AppHandle,
    db: State<'_, Db>,
    models: Vec<String>,
) -> Result<ModelValidationReport, String> {
    let account = crate::commands::claude_accounts::default_runtime_account(db.inner()).await?;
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

    // Sidecar spawn settings, resolved once and shared by every probe.
    let rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db.inner())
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
            "claude_path" if !value.trim().is_empty() => claude_path = value,
            _ => {}
        }
    }
    let (node_bin, sidecar_script) = resolve_sidecar(&app, &node_path, &sidecar_path)?;
    let env = ProbeEnv {
        node_bin,
        sidecar_script,
        claude_path,
        config_dir,
    };

    let lifetime = catalog::lifetime(db.inner(), "claude", &account_key).await?;
    let wanted = wanted_ids(models);

    let mut results: Vec<ModelValidation> = Vec::with_capacity(wanted.len());
    let progress = |done: usize| {
        let _ = app.emit(
            VALIDATE_PROGRESS_EVENT,
            ValidateProgress { done, total: wanted.len(), account_label: &account_label },
        );
    };
    progress(0);
    for chunk in wanted.chunks(VALIDATE_CONCURRENCY) {
        let mut set = tokio::task::JoinSet::new();
        for (idx, model) in chunk.iter().enumerate() {
            let (env, model) = (env.clone(), model.clone());
            set.spawn(async move { (idx, probe_claude_model(env, model).await) });
        }
        // JoinSet completes out of order; restore the chunk's order before
        // appending so `results` still lines up with `wanted`.
        let mut done: Vec<(usize, ModelValidation)> = Vec::with_capacity(chunk.len());
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(pair) => done.push(pair),
                Err(e) => return Err(format!("Validation task failed: {e}")),
            }
        }
        done.sort_by_key(|(idx, _)| *idx);
        results.extend(done.into_iter().map(|(_, v)| v));
        progress(results.len());
    }

    let _guard = catalog::LOCK.lock().await;
    if catalog::lifetime(db.inner(), "claude", &account_key).await? != lifetime {
        return Err("Claude account changed during validation".into());
    }
    let mut map = parse_validation_map(
        read_setting(db.inner(), CLAUDE_VALIDATION_KEY)
            .await?
            .as_deref(),
    );
    let report = merge_report(
        map.remove(&account_key),
        ModelValidationReport {
            account_key: account_key.clone(),
            account_label,
            checked_at: now_iso(),
            results,
        },
    );
    map.insert(account_key.clone(), report.clone());
    catalog::write_map(db.inner(), CLAUDE_VALIDATION_KEY, &map).await?;
    let repaired = catalog::repair_defaults(db.inner()).await?;
    drop(_guard);
    emit_changed(&app, ListKind::ModelCatalog);
    catalog::announce(&app, false, repaired);

    Ok(report)
}

/// The ids worth a probe turn: trimmed, deduped in the caller's order, and only
/// `claude-` ids. The list is free text, so anything else (a bare alias, junk) is
/// skipped rather than billed and kept as a permanent `ok:false` verdict.
fn wanted_ids(models: Vec<String>) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::new();
    for m in models {
        let m = m.trim().to_string();
        if m.starts_with("claude-") && !wanted.contains(&m) {
            wanted.push(m);
        }
    }
    wanted
}

/// Most verdicts one account's report keeps. The pickers offer about twenty
/// Claude rows, so this leaves room for ids that dropped out of the list without
/// letting the stored blob grow for good.
const REPORT_CAP: usize = 64;

/// Merge a check of some ids into the account's previous report: a re-checked id
/// takes its new verdict in place, a new id is appended, every other id keeps its
/// verdict. Account and `checked_at` come from the new check. Over `REPORT_CAP`,
/// the earliest kept verdicts not part of this check go first: they are the
/// oldest, and this check's verdicts are what the user just paid for.
fn merge_report(prev: Option<ModelValidationReport>, new: ModelValidationReport) -> ModelValidationReport {
    let Some(prev) = prev else { return new };
    let fresh: Vec<String> = new.results.iter().map(|r| r.model.clone()).collect();
    let mut results = prev.results;
    for verdict in new.results {
        match results.iter_mut().find(|r| r.model == verdict.model) {
            Some(slot) => *slot = verdict,
            None => results.push(verdict),
        }
    }
    let mut excess = results.len().saturating_sub(REPORT_CAP);
    results.retain(|r| {
        let drop = excess > 0 && !fresh.contains(&r.model);
        excess -= usize::from(drop);
        !drop
    });
    ModelValidationReport { results, ..new }
}

/// Parse the stored validation blob into a key → report map. Malformed or
/// missing values decode to an empty map rather than erroring.
fn parse_validation_map(raw: Option<&str>) -> HashMap<String, ModelValidationReport> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, ModelValidationReport>>(raw).unwrap_or_default()
}

// ── Codex discovery (`codex debug models` CLI) ────────────────────────────────

/// Run `codex debug models` and normalize the raw catalog into model options.
async fn discover_codex_models(codex_path: &str, home: Option<&str>) -> Result<Discovery, String> {
    let bin = crate::runs::codex_bin::resolve_codex(codex_path).await?.path;
    let codex_path = bin.display();
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.hide_console();
    cmd.arg("debug").arg("models");
    crate::runs::sidecar::apply_codex_home(&mut cmd, home);
    augment_command_path(&mut cmd);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    detach_process_group(&mut cmd);
    cmd.kill_on_drop(true);

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn `{codex_path} debug models`: {e}"))?;
    let _proc = crate::procs::track(
        crate::procs::ProcSpec::new(crate::procs::ProcKind::Probe, "Codex model list"),
        child.id(),
    );

    // Short timeout: the catalog is a quick local read. `kill_on_drop` reaps the
    // child if we time out and drop the future.
    let output = tokio::time::timeout(Duration::from_secs(15), child.wait_with_output())
        .await
        .map_err(|_| "`codex debug models` timed out after 15s".to_string())?
        .map_err(|e| e.to_string())?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if let Some(error) = crate::runs::codex_bin::npm_install_error(&stderr) {
            return Err(error);
        }
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            String::new()
        } else {
            format!(": {detail}")
        };
        return Err(format!(
            "`codex debug models` exited with {}{detail}",
            output.status
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_codex_models(&stdout)
}

/// Parse the JSON emitted by `codex debug models` into normalized model options.
///
/// Rules (per the refresh plan): take `.models[]`, drop items without `.slug`,
/// keep only `visibility == "list"` (items without a visibility field are kept),
/// sort by ascending `priority`, and map slug/display_name/description.
fn parse_codex_models(stdout: &str) -> Result<Discovery, String> {
    let v = parse_json_loose(stdout)
        .ok_or_else(|| "Could not parse JSON from `codex debug models`".to_string())?;
    let arr = v
        .get("models")
        .and_then(|m| m.as_array())
        .ok_or_else(|| "`codex debug models` output has no `.models` array".to_string())?;

    let mut reported_default = v.get("default_model").and_then(Value::as_str).map(str::to_owned);
    let mut scored: Vec<(i64, usize, ModelOption)> = Vec::new();
    for (idx, m) in arr.iter().enumerate() {
        let slug = match m.get("slug").and_then(|x| x.as_str()) {
            Some(s) if !s.trim().is_empty() => s.trim(),
            _ => continue,
        };
        // Only surface models the CLI marks as listable; keep entries that omit
        // the field so an unexpected schema doesn't silently hide everything.
        if let Some(vis) = m.get("visibility").and_then(|x| x.as_str()) {
            if vis != "list" {
                continue;
            }
        }
        if slug == "default" || m.get("available") == Some(&Value::Bool(false))
            || m.get("disabled") == Some(&Value::Bool(true)) {
            continue;
        }
        if m.get("is_default").or_else(|| m.get("default")) == Some(&Value::Bool(true)) {
            reported_default = Some(slug.to_owned());
        }
        let label = m
            .get("display_name")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(slug)
            .to_string();
        let description = m
            .get("description")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string());
        let priority = m.get("priority").and_then(|x| x.as_i64()).unwrap_or(i64::MAX);
        let effort_levels = m
            .get("supported_reasoning_levels")
            .and_then(|x| x.as_array())
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(|l| l.get("effort").and_then(|e| e.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        scored.push((
            priority,
            idx,
            ModelOption {
                value: slug.to_string(),
                label,
                description,
                effort_levels,
                context_window: m.get("context_window").and_then(catalog_context_window),
            },
        ));
    }

    // Stable sort by priority, then original order as a tiebreak.
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut seen = std::collections::HashSet::new();
    let models = scored.into_iter().map(|(_, _, m)| m).filter(|m| seen.insert(m.value.clone())).collect();
    Ok(Discovery { models, reported_default, aliases: Default::default() })
}

/// Parse JSON that may be surrounded by non-JSON log noise: try the whole trimmed
/// string first, then the widest `{...}` slice.
fn parse_json_loose(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Some(v);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Value>(&trimmed[start..=end]).ok()
}

// ── refresh + persist ─────────────────────────────────────────────────────────

#[tauri::command]
pub async fn refresh_codex_models(
    app: AppHandle,
    db: State<'_, Db>,
    account_id: Option<String>,
) -> Result<ModelCacheEntry, String> {
    let entry = refresh(&app, db.inner(), "codex", account_id.as_deref()).await?;
    emit_changed(&app, ListKind::ModelCatalog);
    Ok(entry)
}

/// The verified Codex list of the app's active source, for host-side routing.
pub async fn active_discovered_models(db: &Db) -> Vec<ModelOption> {
    match snapshot(db).await {
        Ok(caches) => caches.models("codex", &caches.codex_active_key),
        Err(e) => {
            tracing::warn!(error = %e, "could not load Codex models");
            Vec::new()
        }
    }
}

/// Each window reconciles on startup, account/path changes and focus. List-change
/// notifications only read the snapshot, so an empty or failed scan never loops.
#[tauri::command]
pub async fn get_model_caches(
    app: AppHandle, db: State<'_, Db>, reconcile: Option<bool>,
) -> Result<ModelCaches, String> {
    if reconcile.unwrap_or(true) {
        catalog::reconcile(&app, db.inner()).await?;
    }
    snapshot(db.inner()).await
}

#[cfg(test)]
mod tests {
    use super::{merge_report, parse_codex_models, wanted_ids, ModelValidation, ModelValidationReport, REPORT_CAP};

    fn report(checked_at: &str, results: &[(&str, bool)]) -> ModelValidationReport {
        ModelValidationReport {
            account_key: "acc".to_string(),
            account_label: "Work".to_string(),
            checked_at: checked_at.to_string(),
            results: results
                .iter()
                .map(|(model, ok)| ModelValidation { model: model.to_string(), ok: *ok, error: (!ok).then(|| "nope".to_string()) })
                .collect(),
        }
    }

    fn verdicts(r: &ModelValidationReport) -> Vec<(&str, bool)> {
        r.results.iter().map(|v| (v.model.as_str(), v.ok)).collect()
    }

    #[test]
    fn a_check_of_some_ids_keeps_the_other_verdicts() {
        let prev = report("t1", &[("a", true), ("b", false), ("c", true)]);
        let merged = merge_report(Some(prev), report("t2", &[("b", true), ("d", false)]));
        assert_eq!(verdicts(&merged), [("a", true), ("b", true), ("c", true), ("d", false)]);
        assert_eq!(merged.checked_at, "t2");
        assert!(merged.results[1].error.is_none());
        // No previous report: the check as given.
        assert_eq!(verdicts(&merge_report(None, report("t3", &[("x", false)]))), [("x", false)]);
    }

    #[test]
    fn a_full_report_drops_its_oldest_other_verdicts_first() {
        let old: Vec<String> = (0..REPORT_CAP).map(|i| format!("claude-old-{i}")).collect();
        let prev = report("t1", &old.iter().map(|m| (m.as_str(), false)).collect::<Vec<_>>());
        // Re-check the first id and add two new ones: three over the cap.
        let merged = merge_report(Some(prev), report("t2", &[("claude-old-0", true), ("claude-new-a", true), ("claude-new-b", true)]));
        assert_eq!(merged.results.len(), REPORT_CAP);
        let ids: Vec<&str> = merged.results.iter().map(|v| v.model.as_str()).collect();
        assert_eq!(&ids[..2], ["claude-old-0", "claude-old-3"]);
        assert_eq!(&ids[REPORT_CAP - 2..], ["claude-new-a", "claude-new-b"]);
        assert!(merged.results[0].ok);
    }

    #[test]
    fn only_claude_ids_are_checked_once_each_in_order() {
        let ids = ["claude-b", " claude-a ", "opus", "", "gpt-5.5", "claude-b", "claude-opus-5-5[1m]"];
        assert_eq!(wanted_ids(ids.iter().map(|s| s.to_string()).collect()), ["claude-b", "claude-a", "claude-opus-5-5[1m]"]);
    }

    #[test]
    fn codex_models_only_take_valid_catalog_context_windows() {
        let out = r#"{"models":[
            {"slug":"gpt-6.2-sol","context_window":500000,"max_context_window":872000,
             "effective_context_window_percent":95},
            {"slug":"gpt-6.2-astra","context_window":272000},
            {"slug":"max-only","max_context_window":872000,"effective_context_window_percent":95},
            {"slug":"fraction","context_window":1.5},
            {"slug":"negative","context_window":-5},
            {"slug":"zero","context_window":0},
            {"slug":"string","context_window":"500000"},
            {"slug":"overflow","context_window":9007199254740992},
            {"slug":"object","context_window":{}}
        ]}"#;
        let models = parse_codex_models(out).unwrap().models;
        assert_eq!(models.len(), 9);
        assert_eq!(models[0].context_window, Some(500_000));
        assert_eq!(models[1].context_window, Some(272_000));
        for model in &models[2..] {
            assert_eq!(model.context_window, None, "{}", model.value);
            assert!(serde_json::to_value(model).unwrap().get("context_window").is_none());
        }
    }

    #[test]
    fn codex_models_carry_their_effort_levels() {
        let out = r#"{"models":[
            {"slug":"gpt-5.5","display_name":"GPT-5.5","visibility":"list","priority":1,
             "supported_reasoning_levels":[{"effort":"low"},{"effort":"medium"},{"effort":"high"},{"effort":"xhigh"}]},
            {"slug":"older","visibility":"list","priority":2}
        ]}"#;
        let models = parse_codex_models(out).unwrap().models;
        assert_eq!(models[0].effort_levels, ["low", "medium", "high", "xhigh"]);
        // No levels in the catalog: none here, and none on the wire.
        assert!(models[1].effort_levels.is_empty());
        assert!(serde_json::to_value(&models[1]).unwrap().get("effort_levels").is_none());
    }
}
