//! A scan belongs to one account lifetime. The CLI runs outside the write
//! lock so a removal or another login can invalidate a pending result.

use super::*;
use crate::commands::lists_sync::{emit_changed, ListKind};
use crate::commands::{claude_accounts, claude_model_list, codex_accounts, session_defaults};
use crate::model_policy::{self, EnabledModels};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use tauri::{Emitter, Manager};
use tokio::sync::Mutex;
use uuid::Uuid;

/// Serializes every write to the cache maps. CLI work never runs under it.
pub(super) static LOCK: Mutex<()> = Mutex::const_new(());
static PROCESS: LazyLock<String> = LazyLock::new(|| Uuid::new_v4().to_string());
/// Automatic reconciles coalesce: a request is satisfied by any pass that started after it.
static PASS: Mutex<()> = Mutex::const_new(());
static REQUESTED: AtomicU64 = AtomicU64::new(0);
static COVERED: AtomicU64 = AtomicU64::new(0);
/// Scans running in this process. The persisted `scanning` marker cannot tell a
/// live scan from one whose task ended without saving, so dedup asks this set.
static IN_FLIGHT: LazyLock<std::sync::Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Holds a source lifetime's slot in [`IN_FLIGHT`] until the scan ends, however it ends.
pub(super) struct InFlight(String);

impl InFlight {
    fn key(source: &Source, lifetime: &str) -> String {
        format!("{}\0{}\0{lifetime}", source.engine, source.id)
    }
    fn running(source: &Source, lifetime: &str) -> bool {
        IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).contains(&Self::key(source, lifetime))
    }
    fn take(source: &Source, lifetime: &str) -> Self {
        let key = Self::key(source, lifetime);
        IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone());
        Self(key)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

type Job = (Source, String, InFlight);

#[derive(Debug)]
pub(crate) struct Discovery {
    pub models: Vec<ModelOption>,
    pub reported_default: Option<String>,
    pub aliases: model_policy::AliasMap,
}

#[derive(Clone, Debug)]
struct Source {
    engine: &'static str,
    id: String,
    label: String,
    dir: Option<String>,
    path: String,
    fingerprint: String,
}

fn cache_key(engine: &str) -> &'static str {
    if engine == "codex" {
        CODEX_CACHE_KEY
    } else {
        claude_model_list::CLAUDE_CACHE_KEY
    }
}

async fn profiles(db: &Db, engine: &'static str) -> Result<(String, Vec<Source>), String> {
    let path = read_setting(db, &format!("{engine}_path"))
        .await?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| engine.to_owned());
    let query = if engine == "claude" {
        "SELECT id, label, config_dir AS dir, created_at, status, is_default, email FROM claude_accounts ORDER BY created_at"
    } else {
        "SELECT id, label, home_dir AS dir, created_at, status, is_default, email FROM codex_accounts ORDER BY created_at"
    };
    let rows = sqlx::query(query)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    let active = rows
        .iter()
        .find(|r| r.get::<bool, _>("is_default"))
        .map(|r| r.get("id"))
        .unwrap_or_else(|| "default".to_string());
    let mut sources = Vec::new();
    for row in rows {
        let dir: String = row.get("dir");
        if row.get::<&str, _>("status") != "ready" || dir.trim().is_empty() {
            continue;
        }
        let id: String = row.get("id");
        let created: &str = row.get("created_at");
        let identity = row.get::<Option<String>, _>("email").unwrap_or_default();
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(format!(
                "{engine}\0{path}\0{id}\0{created}\0{dir}\0{identity}"
            ))
        );
        sources.push(Source {
            engine,
            path: path.clone(),
            id,
            label: row.get("label"),
            dir: Some(dir),
            fingerprint,
        });
    }
    if engine == "claude" && active == "default" {
        // Claude's native profile has no managed identity. Require fresh discovery after restart.
        sources.push(Source {
            engine,
            id: active.clone(),
            dir: None,
            label: "Global Claude profile".into(),
            fingerprint: format!(
                "{:x}",
                Sha256::digest(format!("{}\0{engine}\0{path}", *PROCESS))
            ),
            path,
        });
    }
    Ok((active, sources))
}

/// `Ok(false)` only when the CLI answered "signed out"; a check that could not
/// run or answer is an `Err`, which must not erase a verified list.
async fn signed_in(db: &Db, source: &Source) -> Result<bool, String> {
    let dir = source.dir.as_deref();
    if source.engine == "codex" {
        return codex_accounts::login_status(db, dir).await.map(|(logged_in, _)| logged_in);
    }
    match claude_accounts::auth_status(db, dir).await? {
        (false, _, _) => Ok(false),
        (true, true, _) => Ok(true),
        (true, false, _) => Err("Claude auth status failed".into()),
    }
}

pub(super) async fn write_map<T: Serialize>(db: &Db, key: &str, map: &T) -> Result<(), String> {
    write_setting(
        db,
        key,
        &serde_json::to_string(map).map_err(|e| e.to_string())?,
    )
    .await
}

async fn read_map(db: &Db, engine: &str) -> Result<HashMap<String, ModelCacheEntry>, String> {
    Ok(parse_cache_map(
        read_setting(db, cache_key(engine)).await?.as_deref(),
    ))
}

fn matches(entry: &ModelCacheEntry, source: &Source) -> bool {
    !entry.lifetime.is_empty()
        && entry.account_key == source.id
        && entry.fingerprint == source.fingerprint
}

async fn current_map(
    db: &Db,
    engine: &'static str,
) -> Result<(String, HashMap<String, ModelCacheEntry>), String> {
    let (active, sources) = profiles(db, engine).await?;
    let mut map = read_map(db, engine).await?;
    map.retain(|key, e| sources.iter().any(|s| s.id == *key && matches(e, s)));
    Ok((active, map))
}

pub(super) async fn lifetime(db: &Db, engine: &'static str, key: &str) -> Result<String, String> {
    current_map(db, engine)
        .await?
        .1
        .remove(key)
        .map(|e| e.lifetime)
        .ok_or_else(|| "Account unavailable. Sign in and scan models.".into())
}

async fn clear_verdicts(db: &Db, keys: &[String]) -> Result<(), String> {
    let mut reports =
        parse_validation_map(read_setting(db, CLAUDE_VALIDATION_KEY).await?.as_deref());
    let before = reports.len();
    reports.retain(|key, _| !keys.contains(key));
    if reports.len() != before {
        write_map(db, CLAUDE_VALIDATION_KEY, &reports).await?;
    }
    Ok(())
}

pub(crate) async fn invalidate(db: &Db, engine: &str, key: &str) -> Result<(), String> {
    let _guard = LOCK.lock().await;
    let mut map = read_map(db, engine).await?;
    if map.remove(key).is_some() {
        write_map(db, cache_key(engine), &map).await?;
    }
    if engine == "claude" {
        clear_verdicts(db, &[key.to_owned()]).await?;
    }
    Ok(())
}

/// `sources` are signed in; `unchecked` are sources whose check failed (with the
/// error): their verified entry stays as it is, with the warning, and no scan starts.
async fn reserve(
    db: &Db,
    engine: &'static str,
    sources: Vec<Source>,
    unchecked: &[(Source, String)],
    force: Option<&str>,
) -> Result<(Vec<Job>, bool), String> {
    let mut map = read_map(db, engine).await?;
    let mut stale = Vec::new();
    map.retain(|key, e| {
        let valid = sources.iter().chain(unchecked.iter().map(|(s, _)| s)).any(|s| s.id == *key && matches(e, s));
        if !valid {
            stale.push(key.clone());
        }
        valid
    });
    let mut changed = !stale.is_empty();
    for (source, error) in unchecked {
        if let Some(entry) = map.get_mut(&source.id).filter(|e| e.check_error.as_ref() != Some(error)) {
            entry.check_error = Some(error.clone());
            changed = true;
        }
    }
    let mut jobs = Vec::new();
    for source in sources {
        let entry = map.entry(source.id.clone()).or_insert_with(|| {
            stale.push(source.id.clone());
            ModelCacheEntry {
                account_key: source.id.clone(),
                account_label: source.label.clone(),
                source: if engine == "codex" {
                    "codex debug models"
                } else {
                    "supportedModels()"
                }
                .into(),
                lifetime: Uuid::new_v4().to_string(),
                fingerprint: source.fingerprint.clone(),
                scanning: None,
                reported_default: None,
                aliases: Default::default(),
                refreshed_at: None,
                models: vec![],
                error: None,
                error_at: None,
                check_error: None,
            }
        });
        if entry.check_error.take().is_some() {
            changed = true;
        }
        if entry.account_label != source.label {
            entry.account_label = source.label.clone();
            changed = true;
        }
        if InFlight::running(&source, &entry.lifetime) {
            continue;
        }
        // A marker without a running scan is one that ended without saving: scan again.
        if force == Some(source.id.as_str())
            || entry.scanning.is_some()
            || (entry.refreshed_at.is_none() && entry.error.is_none())
        {
            entry.scanning = Some(PROCESS.clone());
            let lifetime = entry.lifetime.clone();
            let flight = InFlight::take(&source, &lifetime);
            jobs.push((source, lifetime, flight));
        }
    }
    if engine == "claude" && !stale.is_empty() {
        clear_verdicts(db, &stale).await?;
    }
    let changed = changed || !jobs.is_empty();
    if changed {
        write_map(db, cache_key(engine), &map).await?;
    }
    Ok((jobs, changed))
}

async fn complete(
    db: &Db,
    source: &Source,
    lifetime: &str,
    outcome: Result<Discovery, String>,
) -> Result<Vec<String>, String> {
    let _guard = LOCK.lock().await;
    let (_, mut map) = current_map(db, source.engine).await?;
    // A removal, re-add or identity change since the reservation makes this result stale.
    let Some(entry) = map
        .get_mut(&source.id)
        .filter(|e| e.lifetime == lifetime && matches(e, source))
    else {
        return Ok(Vec::new());
    };
    entry.scanning = None;
    match outcome {
        Ok(scan) => {
            entry.models = scan.models;
            entry.reported_default = scan.reported_default;
            entry.aliases = scan.aliases;
            entry.refreshed_at = Some(now_iso());
            entry.error = None;
            entry.error_at = None;
        }
        Err(e) => {
            entry.error = Some(e);
            entry.error_at = Some(now_iso());
        }
    }
    write_map(db, cache_key(source.engine), &map).await?;
    repair_defaults(db).await
}

/// Tell every window and a paired controller what changed. Repaired settings go
/// through `settings:changed`, so an open Settings form follows them without
/// losing its own unsaved fields.
pub(super) fn announce(app: &AppHandle, catalog: bool, repaired: Vec<String>) {
    if catalog {
        emit_changed(app, ListKind::ModelCatalog);
    }
    if !repaired.is_empty() {
        if let Err(e) = app.emit("settings:changed", serde_json::json!({ "keys": repaired })) {
            tracing::warn!(error = %e, "settings:changed emit failed");
        }
    }
    model_policy::notify_changed(app);
}

/// Clear the scanning marker of a lifetime whose result could not be saved, so
/// the picker shows the failure with a retry instead of scanning forever.
async fn release(db: &Db, source: &Source, lifetime: &str, error: &str) -> Result<(), String> {
    let _guard = LOCK.lock().await;
    let mut map = read_map(db, source.engine).await?;
    let Some(entry) = map.get_mut(&source.id).filter(|e| e.lifetime == lifetime && e.scanning.is_some()) else {
        return Ok(());
    };
    entry.scanning = None;
    entry.error = Some(format!("The scan result could not be saved: {error}"));
    entry.error_at = Some(now_iso());
    write_map(db, cache_key(source.engine), &map).await
}

async fn scan(app: &AppHandle, db: &Db, (source, lifetime, _flight): Job) -> Result<(), String> {
    let outcome = if source.engine == "codex" {
        discover_codex_models(&source.path, source.dir.as_deref()).await
    } else {
        claude_model_list::discover(app, db, source.dir.as_deref()).await
    };
    match complete(db, &source, &lifetime, outcome).await {
        Ok(repaired) => {
            announce(app, true, repaired);
            Ok(())
        }
        Err(e) => {
            if let Err(again) = release(db, &source, &lifetime, &e).await {
                tracing::warn!(error = %again, "could not release a failed model scan");
            }
            announce(app, true, Vec::new());
            Err(e)
        }
    }
}

fn same_source(a: &Source, b: &Source) -> bool {
    a.engine == b.engine && a.id == b.id && a.fingerprint == b.fingerprint
}

async fn pass(app: &AppHandle, db: &Db, force: Option<(&str, Option<&str>)>) -> Result<(), String> {
    let wanted = |engine: &str| force.is_none_or(|(e, _)| e == engine);
    // Status checks spawn CLIs; run them before the lock so removals and completions never wait.
    let mut checks = Vec::new();
    for &engine in session_defaults::ENGINES.iter().filter(|e| wanted(e)) {
        let (_, all) = profiles(db, engine).await?;
        let checked = futures_util::future::join_all(all.iter().map(|s| signed_in(db, s))).await;
        checks.extend(all.into_iter().zip(checked));
    }
    let guard = LOCK.lock().await;
    let mut manual = None;
    let mut changed = false;
    for &engine in session_defaults::ENGINES.iter().filter(|e| wanted(e)) {
        let (active, current) = profiles(db, engine).await?;
        let requested = force.map(|(_, key)| key.unwrap_or(&active).to_owned());
        // A source removed or changed while its CLI was checked is neither.
        let mut available = Vec::new();
        let mut unchecked = Vec::new();
        for source in current {
            match checks.iter().find(|(c, _)| same_source(c, &source)).map(|(_, r)| r) {
                Some(Ok(true)) => available.push(source),
                Some(Err(e)) => unchecked.push((source, e.clone())),
                _ => {}
            }
        }
        let (jobs, touched) = reserve(db, engine, available, &unchecked, requested.as_deref()).await?;
        changed |= touched;
        for job in jobs {
            if requested.as_deref() == Some(job.0.id.as_str()) {
                manual = Some(job);
                continue;
            }
            let (app, db) = (app.clone(), db.clone());
            tauri::async_runtime::spawn(async move {
                if let Err(e) = scan(&app, &db, job).await {
                    tracing::warn!(error = %e, "model scan could not be saved");
                }
            });
        }
    }
    let repaired = repair_defaults(db).await?;
    drop(guard);
    if changed || !repaired.is_empty() {
        announce(app, changed, repaired);
    }
    if let Some(job) = manual {
        scan(app, db, job).await?;
    }
    Ok(())
}

/// Bring the cache in line with the usable sources: drop removed or changed ones,
/// reserve and start one scan for each new source lifetime.
pub(crate) async fn reconcile(app: &AppHandle, db: &Db) -> Result<(), String> {
    let request = REQUESTED.fetch_add(1, Ordering::SeqCst) + 1;
    let _pass = PASS.lock().await;
    if COVERED.load(Ordering::SeqCst) >= request {
        return Ok(());
    }
    let start = REQUESTED.load(Ordering::SeqCst);
    pass(app, db, None).await?;
    COVERED.fetch_max(start, Ordering::SeqCst);
    Ok(())
}

/// Reconcile in the background, for host-side triggers such as an executable change.
pub(crate) fn reconcile_soon(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let db = app.state::<Db>().inner().clone();
        if let Err(e) = reconcile(&app, &db).await {
            tracing::warn!(error = %e, "model catalog reconcile failed");
        }
    });
}

pub(crate) async fn refresh(
    app: &AppHandle,
    db: &Db,
    engine: &'static str,
    account: Option<&str>,
) -> Result<ModelCacheEntry, String> {
    pass(app, db, Some((engine, account))).await?;
    let (active, mut map) = current_map(db, engine).await?;
    map.remove(account.unwrap_or(&active))
        .ok_or_else(|| "Sign in to the CLI or a managed account, then scan again.".into())
}

pub(crate) async fn snapshot(db: &Db) -> Result<ModelCaches, String> {
    let (claude_active_key, claude) = current_map(db, "claude").await?;
    let (codex_active_key, codex) = current_map(db, "codex").await?;
    let mut claude_validation =
        parse_validation_map(read_setting(db, CLAUDE_VALIDATION_KEY).await?.as_deref());
    claude_validation.retain(|key, _| claude.contains_key(key));
    Ok(ModelCaches {
        claude_validation_active_key: claude_active_key.clone(),
        claude_active_key,
        claude,
        codex_active_key,
        codex,
        claude_validation,
    })
}

impl ModelCaches {
    pub(crate) fn models(&self, engine: &str, key: &str) -> Vec<ModelOption> {
        let (map, report) = match engine {
            "claude" => (&self.claude, self.claude_validation.get(key)),
            "codex" => (&self.codex, None),
            _ => return vec![],
        };
        let Some(entry) = map.get(key).filter(|e| e.refreshed_at.is_some()) else {
            return vec![];
        };
        entry
            .models
            .iter()
            .filter(|m| {
                !report.is_some_and(|r| r.results.iter().any(|v| v.model == m.value && !v.ok))
            })
            .cloned()
            .collect()
    }
}

pub(crate) fn preferred(ids: &[String], choices: &[Option<&str>]) -> Option<String> {
    choices
        .iter()
        .flatten()
        .find_map(|v| ids.iter().find(|id| *id == v.trim()))
        .or_else(|| ids.first())
        .cloned()
}

async fn selection(
    db: &Db,
    engine: &str,
    project_id: Option<&str>,
    account_id: Option<&str>,
) -> Result<(Vec<String>, Option<String>), String> {
    let caches = snapshot(db).await?;
    let key = account_id.unwrap_or("default");
    let (map, active) = match engine {
        "claude" => (&caches.claude, &caches.claude_active_key),
        "codex" => (&caches.codex, &caches.codex_active_key),
        _ => return Ok((vec![], None)),
    };
    if account_id.is_none() && active != "default" {
        return Ok((vec![], None));
    }
    let mut enabled =
        EnabledModels::parse(read_setting(db, model_policy::SETTING).await?.as_deref());
    let mut project_model = None;
    if let Some(id) = project_id {
        let sql = if engine == "claude" {
            "SELECT default_model_claude AS model, enabled_models, claude_account_id AS account FROM projects WHERE id = ?"
        } else {
            "SELECT default_model_codex AS model, enabled_models, codex_account_id AS account FROM projects WHERE id = ?"
        };
        if let Some(row) = sqlx::query(sql)
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
        {
            if account_id.is_none() && row.get::<Option<String>, _>("account").is_some() {
                return Ok((vec![], None));
            }
            let own = EnabledModels::parse(row.get::<Option<&str>, _>("enabled_models"));
            enabled = model_policy::intersect(&enabled, Some(&own));
            project_model = row.get::<Option<String>, _>("model");
        }
    }
    let ids: Vec<_> = caches
        .models(engine, key)
        .into_iter()
        .map(|m| m.value)
        .filter(|id| !model_policy::is_disabled(engine, id, &enabled))
        .collect();
    let app = read_setting(db, &format!("{engine}_model")).await?;
    let reported = map
        .get(key)
        .and_then(|entry| entry.reported_default.as_deref());
    let default = preferred(&ids, &[project_model.as_deref(), app.as_deref(), reported]);
    Ok((ids, default))
}

pub(crate) async fn eligible_model_ids(
    db: &Db,
    engine: &str,
    project_id: Option<&str>,
    account_id: Option<&str>,
) -> Result<Vec<String>, String> {
    Ok(selection(db, engine, project_id, account_id).await?.0)
}

pub(crate) async fn default_model_id(
    db: &Db,
    engine: &str,
    project_id: Option<&str>,
    account_id: Option<&str>,
) -> Result<Option<String>, String> {
    Ok(selection(db, engine, project_id, account_id).await?.1)
}

/// Seed or repair the app's default engine and models from the active sources.
/// Returns the setting keys it rewrote. Waits while an active source is scanning.
pub(super) async fn repair_defaults(db: &Db) -> Result<Vec<String>, String> {
    let caches = snapshot(db).await?;
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let settings: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT key, value FROM settings WHERE key IN ('enabled_models','default_engine','codex_model','claude_model')"
    ).fetch_all(&mut *tx).await.map_err(|e| e.to_string())?.into_iter().collect();
    let enabled = EnabledModels::parse(settings.get("enabled_models").map(String::as_str));
    let engine = settings
        .get("default_engine")
        .map(String::as_str)
        .unwrap_or("claude");
    let mut available = Vec::new();
    // Engines whose source is there but not settled (a failed scan without a
    // result, an unconfirmed sign-in): no proof the user's engine is gone.
    let mut unsettled = Vec::new();
    let mut updates = Vec::new();
    for (name, key, map) in [
        ("claude", &caches.claude_active_key, &caches.claude),
        ("codex", &caches.codex_active_key, &caches.codex),
    ] {
        let Some(entry) = map.get(key) else { continue };
        if entry.scanning.is_some() {
            return Ok(Vec::new());
        }
        if entry.refreshed_at.is_none() || entry.check_error.is_some() {
            unsettled.push(name);
        }
        let ids: Vec<_> = caches
            .models(name, key)
            .into_iter()
            .map(|m| m.value)
            .filter(|id| !model_policy::is_disabled(name, id, &enabled))
            .collect();
        let slot = format!("{name}_model");
        let saved = settings.get(&slot).map(String::as_str);
        if let Some(default) = preferred(&ids, &[saved, entry.reported_default.as_deref()]) {
            available.push(name);
            if saved != Some(&default) {
                updates.push((slot, default));
            }
        }
    }
    // Only a definitive loss (no source, or a completed scan with nothing eligible) moves the engine.
    if !available.is_empty() && !available.contains(&engine) && !unsettled.contains(&engine) {
        updates.push(("default_engine".into(), available[0].to_owned()));
    }
    let mut keys = Vec::new();
    for (key, value) in updates {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
            .bind(&key)
            .bind(value)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        keys.push(key);
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(keys)
}

/// The app default an enabled-models save moves to: the active source's reported
/// default when it stays on, else its first discovered model still on. `None`
/// when nothing verified is on, so the caller keeps its own rule.
pub(crate) async fn replacement(
    db: &Db,
    engine: &str,
    enabled: &EnabledModels,
) -> Result<Option<String>, String> {
    let caches = snapshot(db).await?;
    let (map, key) = match engine {
        "claude" => (&caches.claude, &caches.claude_active_key),
        "codex" => (&caches.codex, &caches.codex_active_key),
        _ => return Ok(None),
    };
    let ids: Vec<_> = caches
        .models(engine, key)
        .into_iter()
        .map(|m| m.value)
        .filter(|id| !model_policy::is_disabled(engine, id, enabled))
        .collect();
    let reported = map.get(key).and_then(|e| e.reported_default.as_deref());
    Ok(preferred(&ids, &[reported]))
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
pub(crate) mod tests;
