//! Model catalog support — both engines' lists are DISCOVERED and cached.
//!
//! An available profile is scanned once. Explicit refreshes use the same lifecycle.

mod catalog;
mod known;
mod project_defaults;
pub(crate) use catalog::{default_model_id, eligible_model_ids, preferred, reconcile_soon, replacement, snapshot};
pub(super) use catalog::{invalidate, refresh, Discovery};
pub(super) use known::forget;
#[cfg(test)]
pub(crate) use catalog::tests as fixtures;

use super::lists_sync::{emit_changed, ListKind};
use crate::commands::settings::try_get_setting as read_setting;
use crate::clock::now_rfc3339 as now_iso;
use crate::db::Db;
use crate::runs::sidecar::{augment_command_path, detach_process_group, kill_process_group};
use crate::procs::HideConsole;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sqlx::Row;
use std::collections::HashMap;
use std::time::Duration;
use tauri::{AppHandle, State};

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
    /// Keep-on-save only: the last completed scan's ids of each existing managed account that
    /// has no completed scan in `claude` now (signed out, scan pending). Filled for
    /// `get_model_caches` alone; empty for every backend reader, which must never offer them.
    /// Left out when empty, so the answer has the old shape then (the UI reads absent as empty).
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub claude_known: HashMap<String, Vec<String>>,
    /// The same for Codex.
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub codex_known: HashMap<String, Vec<String>>,
}

// ── settings helpers ─────────────────────────────────────────────────────────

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

    // Short timeout: the catalog is a quick local read.
    let output = output_or_kill_group(child, Duration::from_secs(15))
        .await
        .ok_or_else(|| "`codex debug models` timed out after 15s".to_string())?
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

/// `child`'s output, or None after `limit`. On timeout its whole process group
/// goes: `kill_on_drop` reaches only the child, and a grandchild (the binary an
/// npm shim starts) would live on.
pub(crate) async fn output_or_kill_group(
    child: tokio::process::Child,
    limit: Duration,
) -> Option<std::io::Result<std::process::Output>> {
    let pid = child.id();
    let wait = child.wait_with_output();
    tokio::pin!(wait);
    let output = tokio::time::timeout(limit, &mut wait).await.ok();
    if output.is_none() {
        // Until the child is reaped its group id stays ours; if it already
        // exited, whatever in its group still holds its output keeps the id
        // reserved. Dropping `wait` afterwards kills the child if it still runs.
        if let Some(pid) = pid {
            kill_process_group(pid);
        }
    }
    output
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
    known::for_ui(db.inner()).await
}

#[cfg(test)]
mod tests {
    use super::{output_or_kill_group, parse_codex_models};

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

    /// The npm shim's `codex` is a grandchild in the probe's group: a timeout
    /// must not leave it running.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_timed_out_probe_takes_its_whole_group() {
        use crate::procs::ps;
        use std::process::Stdio;
        use std::time::{Duration, Instant};

        /// Kills the group when an assert fails first; disarmed once it is gone.
        struct KillGroup(Option<u32>);
        impl Drop for KillGroup {
            fn drop(&mut self) {
                if let Some(pgid) = self.0 {
                    super::kill_process_group(pgid);
                }
            }
        }
        let in_group = |pgid: u32| {
            ps::snapshot().unwrap_or_default().iter().filter(|r| r.pgid == pgid && !r.is_zombie()).count()
        };
        async fn wait_for(cond: impl Fn() -> bool) -> bool {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !cond() {
                if Instant::now() >= deadline {
                    return false;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            true
        }

        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg("sleep 60 & wait")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        super::detach_process_group(&mut cmd);
        let child = cmd.spawn().expect("sh");
        let pgid = child.id().unwrap();
        let mut cleanup = KillGroup(Some(pgid));
        assert!(wait_for(|| in_group(pgid) >= 2).await, "sh and its sleep are up");

        assert!(output_or_kill_group(child, Duration::from_millis(300)).await.is_none());

        assert!(wait_for(|| in_group(pgid) == 0).await, "the group is gone: {} left", in_group(pgid));
        cleanup.0 = None;
    }
}
