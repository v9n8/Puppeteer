//! A scan belongs to one account lifetime. The CLI runs outside the write
//! lock so a removal or another login can invalidate a pending result.

use super::*;
use super::{known, project_defaults};
use crate::commands::lists_sync::{emit_changed, ListKind};
use crate::commands::{claude_model_list, session_defaults};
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
    crate::commands::sign_in_check::cli_signed_in(db, source.engine, source.dir.as_deref()).await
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

pub(crate) async fn invalidate(db: &Db, engine: &str, key: &str) -> Result<(), String> {
    let _guard = LOCK.lock().await;
    let mut map = read_map(db, engine).await?;
    if map.remove(key).is_some() {
        write_map(db, cache_key(engine), &map).await?;
    }
    Ok(())
}

/// Record the verified scans of `sources` (every ready source, whatever its sign-in check
/// said) that have no record yet, before `reserve` drops the entry of one that is signed
/// out. Managed sources only: the native profile has no record (see `complete`).
async fn backfill_known(db: &Db, engine: &str, sources: &[Source]) -> Result<(), String> {
    let map = read_map(db, engine).await?;
    let scanned = sources
        .iter()
        .filter(|s| s.dir.is_some())
        .filter_map(|s| map.get(&s.id).filter(|e| e.refreshed_at.is_some() && matches(e, s)))
        .map(|e| (e.account_key.clone(), e.models.iter().map(|m| m.value.clone()).collect()))
        .collect();
    known::backfill(db, engine, scanned).await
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
        let entry = map.entry(source.id.clone()).or_insert_with(|| ModelCacheEntry {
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
) -> Result<Repaired, String> {
    let _guard = LOCK.lock().await;
    let (_, mut map) = current_map(db, source.engine).await?;
    // A removal, re-add or identity change since the reservation makes this result stale.
    let Some(entry) = map
        .get_mut(&source.id)
        .filter(|e| e.lifetime == lifetime && matches(e, source))
    else {
        return Ok(Repaired::default());
    };
    entry.scanning = None;
    // The native profile has no managed identity (dir None): nothing to keep for it. An empty
    // scan is recorded too: the account offers nothing now, so no older ids stand in for it.
    let mut recorded = None;
    match outcome {
        Ok(scan) => {
            if source.dir.is_some() {
                recorded = Some(scan.models.iter().map(|m| m.value.clone()).collect::<Vec<_>>());
            }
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
    if let Some(ids) = recorded {
        // The scan is saved already; a lost side record only weakens a later keep-on-save.
        if let Err(e) = known::record(db, source.engine, &source.id, ids).await {
            tracing::warn!(event = "model_known_ids_record_failed", engine = source.engine, account = %source.id, error = %e);
        }
    }
    repair_defaults(db).await
}

/// Tell every window and a paired controller what changed. Repaired settings go
/// through `settings:changed`, so an open Settings form follows them without
/// losing its own unsaved fields; cleared project defaults get their own event.
pub(super) fn announce(app: &AppHandle, catalog: bool, repaired: Repaired) {
    if catalog {
        emit_changed(app, ListKind::ModelCatalog);
    }
    if !repaired.keys.is_empty() {
        if let Err(e) = app.emit("settings:changed", serde_json::json!({ "keys": repaired.keys })) {
            tracing::warn!(error = %e, "settings:changed emit failed");
        }
    }
    project_defaults::announce(app, &repaired.projects, &repaired.schedules);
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
            announce(app, true, Repaired::default());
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
        if let Err(e) = backfill_known(db, engine, &current).await {
            tracing::warn!(event = "model_known_ids_backfill_failed", engine, error = %e);
        }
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
    Ok(ModelCaches {
        claude_active_key,
        claude,
        codex_active_key,
        codex,
        claude_known: HashMap::new(),
        codex_known: HashMap::new(),
    })
}

impl ModelCaches {
    /// The models of a source's completed scan; none before a scan completed.
    pub(crate) fn models(&self, engine: &str, key: &str) -> Vec<ModelOption> {
        let map = match engine {
            "claude" => &self.claude,
            "codex" => &self.codex,
            _ => return vec![],
        };
        map.get(key).filter(|e| e.refreshed_at.is_some()).map(|e| e.models.clone()).unwrap_or_default()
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
            "SELECT default_model_claude AS model, enabled_models FROM projects WHERE id = ?"
        } else {
            "SELECT default_model_codex AS model, enabled_models FROM projects WHERE id = ?"
        };
        if let Some(row) = sqlx::query(sql)
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
        {
            // A link to a missing account counts as none: the run uses the default or global login.
            if account_id.is_none()
                && matches!(
                    crate::commands::account_pin::project_pin(db, engine, id).await?,
                    crate::commands::account_pin::ProjectPin::Live(_)
                )
            {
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
    let entry = map.get(key);
    let reported = entry.and_then(|entry| entry.reported_default.as_deref());
    // A saved Claude alias (`opus`, accepted by a Project default save) names the id
    // this account's scan maps it to; `ids` holds scanned ids only, never aliases.
    let aliases = EnabledModels::default().with_claude_aliases(entry.map(|e| e.aliases.clone()).unwrap_or_default());
    let project_model = project_model.as_deref().map(|m| aliases.resolve_alias(m));
    let app = app.as_deref().map(|m| aliases.resolve_alias(m));
    let default = preferred(&ids, &[project_model, app, reported]);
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

/// What a defaults repair changed.
#[derive(Debug, Default)]
pub(super) struct Repaired {
    /// The setting keys it rewrote.
    pub keys: Vec<String>,
    /// The project defaults it cleared (the CLI no longer lists them).
    pub projects: Vec<project_defaults::Cleared>,
    /// The schedules' model pins it cleared, for the same reason.
    pub schedules: Vec<project_defaults::Cleared>,
}

impl Repaired {
    fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.projects.is_empty() && self.schedules.is_empty()
    }
}

/// Seed or repair the app's default engine and models from the active sources,
/// and clear project defaults the catalog dropped. Waits while an active source
/// is scanning.
pub(super) async fn repair_defaults(db: &Db) -> Result<Repaired, String> {
    let caches = snapshot(db).await?;
    // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| e.to_string())?;
    let settings: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT key, value FROM settings WHERE key IN ('enabled_models','default_engine','codex_model','claude_model')"
    ).fetch_all(&mut *tx).await.map_err(|e| e.to_string())?.into_iter().collect();
    let enabled = EnabledModels::parse(settings.get("enabled_models").map(String::as_str));
    let engine = settings
        .get("default_engine")
        .map(|e| e.trim())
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
            return Ok(Repaired::default());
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
        // A saved Claude alias (`sonnet`) counts as the id the scan maps it to, and a
        // working alias stays stored as the alias.
        let saved = saved.map(|s| entry.aliases.get(s.trim()).map_or(s, String::as_str));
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
    let projects = project_defaults::clear_gone(&mut tx, &caches).await?;
    let schedules = project_defaults::clear_gone_schedules(&mut tx, &caches).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Repaired { keys, projects, schedules })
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

#[cfg(test)]
#[path = "known_tests.rs"]
mod known_tests;
