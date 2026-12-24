//! The context window of a Claude session synced from the CLI, as the CLI reports it now.
//!
//! The CLI writes no window into its transcript, so a mirrored log held no `context_usage`
//! and the meter could only estimate from the model name (RT-74). After a sync this module
//! asks the CLI for the window of the account and model (`sidecar/context-probe.mjs`, see
//! [`super::claude_window_probe`]) and appends the record a live run writes, so desktop and
//! Remote Control fold it unchanged (`claudeContext.ts`, `foldClaudeWindow`).
//!
//! - The model is the one whose window the meter shows: the last init's, else the newest
//!   main-thread reply's. A log whose newest record for it is a live one needs none; our own
//!   line is appended again when the CLI now reports another window.
//! - The login is the store the transcript lives in: the dir the CLI reads as Puppeteer was
//!   started runs as is, `~/.claude` (when Puppeteer was started with another
//!   `CLAUDE_CONFIG_DIR`) without that variable, a managed account under its own
//!   `CLAUDE_CONFIG_DIR`. A transcript anywhere else is left to the estimate.
//! - The sync never waits for the probe: a cached window is appended at once; otherwise a
//!   background task probes, appends and tells the open views (`sessions:changed`).
//! - Windows are cached per (login, model): 6 h, a failure 10 min. One probe per login at a time.
//! - Append-only: earlier lines keep their bytes and order; a failed append is cut back.
//!   The check and the append go through one handle, so a rebuild that replaces the log
//!   meanwhile keeps its bytes; its own sync decides again. A rebuild drops the line, so
//!   every sync puts it back (from the cache); a dormant log gets a new line when the window
//!   changed (each start, each sync).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sqlx::Row;
use tauri::{AppHandle, Manager};

use crate::commands::sessions::SyncOutcome;
use crate::db::Db;
use crate::runs::RunRegistry;

/// Names the appended record, so a later sync knows the line at the log's end is its own.
const SOURCE: &str = "cli-probe";
const WINDOW_TTL: Duration = Duration::from_secs(6 * 3600);
const FAILURE_TTL: Duration = Duration::from_secs(10 * 60);
/// What one probe takes (`context-probe.mjs`): up to 8 models of at most 200 chars.
const MAX_MODELS: usize = 8;
const MAX_MODEL_LEN: usize = 200;
const MAX_SAFE: u64 = 9_007_199_254_740_991;
/// Our line is far shorter: a longer last line is not ours.
const TAIL: u64 = 4096;

/// Only these lines can change the window; the others are not parsed.
const KEYS: [&str; 4] = ["assistant", "context_usage", "_puppeteer_fork", "init"];

/// The hooks, the background tasks and the backfill never append to one log at the same time.
static APPEND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The app, for the probe's settings and sidecar and for `sessions:changed`. Set once at
/// startup; unset in tests, where the real probe fails without spawning.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub(crate) static READER: LazyLock<Arc<Reader>> = LazyLock::new(|| {
    let probe: Probe = Arc::new(|ask: ProbeAsk| -> Pin<Box<dyn Future<Output = Answers> + Send>> {
        Box::pin(super::claude_window_probe::probe_cli(ask))
    });
    Arc::new(Reader::new(probe, Arc::new(announce_changed)))
});

pub(super) fn app() -> Option<&'static AppHandle> {
    APP.get()
}

/// The record appended for `model`, without its newline. Built by hand: the key order is
/// the one the fixture shared with the frontend test pins.
pub(crate) fn window_line(model: &str, max_tokens: u64) -> String {
    let model = serde_json::to_string(model).unwrap_or_else(|_| "null".into());
    format!(
        r#"{{"type":"context_usage","engine":"claude","model":{model},"maxTokens":{max_tokens},"totalTokens":null,"source":"{SOURCE}"}}"#
    )
}

/// `id` of `contextValues.ts`: a non-blank string.
fn id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}

/// `count` of `contextValues.ts`: a positive safe integer.
fn positive(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| (1..=MAX_SAFE).contains(n))
}

/// `extractContextTokens` of `contextMeter.ts`: a main-thread reply whose usage measured something.
fn measures(v: &Value) -> bool {
    if !v.get("parent_tool_use_id").is_none_or(Value::is_null) {
        return false;
    }
    let Some(usage) = v.get("message").and_then(|m| m.get("usage")).and_then(Value::as_object) else {
        return false;
    };
    let keys = ["input_tokens", "output_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"];
    keys.iter().filter_map(|k| usage.get(*k).and_then(Value::as_f64)).sum::<f64>() > 0.0
}

/// A model the probe can be asked for: a `<synthetic>` reply names none, nor does a longer one.
fn askable(model: &str) -> bool {
    !model.starts_with('<') && model.chars().count() <= MAX_MODEL_LEN
}

/// The model whose window the meter shows, and whether the log's newest record for it is ours.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub model: String,
    /// Our line's window when that line is the newest accepted record for `model`; None: no record.
    pub ours: Option<u64>,
}

/// The model whose window `log` lacks or holds from our line: the fold of `foldClaudeWindow`
/// (`claudeContext.ts`), in one streaming pass. None when the log names no model, or a live
/// record measured its window.
pub(crate) fn wanted_model(log: impl BufRead) -> io::Result<Option<Wanted>> {
    let mut init: Option<String> = None;
    let mut reply: Option<String> = None;
    // The newest accepted record's model, and its window when the record is our line.
    let mut window: Option<(String, Option<u64>)> = None;
    for bytes in log.split(b'\n') {
        let bytes = bytes?;
        let Ok(line) = std::str::from_utf8(&bytes) else { continue };
        if !KEYS.iter().any(|k| line.contains(k)) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            // A fork, a Codex phase or a live stream's init starts another window.
            "_puppeteer_fork" => (init, reply, window) = (None, None, None),
            "system" if v.get("subtype").and_then(Value::as_str) == Some("init") => {
                if v.get("contextStreamId").is_some() || v.get("engine").and_then(Value::as_str) == Some("codex") {
                    (init, reply, window) = (None, None, None);
                } else if let Some(model) = v.get("model").and_then(id).filter(|m| init.as_deref() != Some(*m)) {
                    if window.as_ref().is_none_or(|(m, _)| m != model) {
                        window = None;
                    }
                    init = Some(model.to_owned());
                }
            }
            "assistant" if measures(&v) => {
                // A `<synthetic>` reply (an API error the CLI writes) names no real model.
                if let Some(model) = v["message"].get("model").and_then(id).filter(|m| !m.starts_with('<')) {
                    reply = Some(model.to_owned());
                }
            }
            "context_usage" if v.get("engine").and_then(Value::as_str) == Some("claude") => {
                let Some(model) = v.get("model").and_then(id) else { continue };
                // A record for another model came late, after the run moved on.
                let scope = init.as_deref().or(reply.as_deref());
                let Some(max) = v.get("maxTokens").and_then(positive) else { continue };
                if scope.is_none_or(|s| s == model) {
                    // Only our line names a source: the newest one wins, as in the fold.
                    let ours = (v.get("source").and_then(Value::as_str) == Some(SOURCE)).then_some(max);
                    window = Some((model.to_owned(), ours));
                }
            }
            _ => {}
        }
    }
    let Some(model) = init.or(reply).filter(|m| askable(m)) else { return Ok(None) };
    let ours = match window {
        // A live run measured it.
        Some((m, None)) if m == model => return Ok(None),
        Some((m, ours)) if m == model => ours,
        _ => None,
    };
    Ok(Some(Wanted { model, ours }))
}

/// The login a transcript's CLI ran under.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ConfigDir {
    /// The dir the CLI reads as Puppeteer was started (`global_claude_dir`): the env is left as is.
    Default,
    /// `~/.claude` while Puppeteer was started with another `CLAUDE_CONFIG_DIR`: that one is
    /// not inherited.
    Home,
    /// A managed account's config dir, as registered.
    Account(PathBuf),
}

/// The login of `transcript` (`<config dir>/projects/<slug>/<session>.jsonl`): `global`
/// (the dir the CLI reads as Puppeteer was started), `home` (`~/.claude`), or a registered
/// account. None for any other path: a dir that is no managed account has no login the app
/// knows, and the account setup would write links into it.
pub(crate) fn config_dir_of(transcript: &str, home: Option<&Path>, global: Option<&Path>, accounts: &[PathBuf]) -> Option<ConfigDir> {
    let path = Path::new(transcript);
    if !path.is_absolute() || path.extension().is_none_or(|e| e != "jsonl") {
        return None;
    }
    let projects = path.parent()?.parent()?;
    if projects.file_name().is_none_or(|n| n != "projects") {
        return None;
    }
    let dir = projects.parent()?;
    if global.is_some_and(|g| g == dir) {
        return Some(ConfigDir::Default);
    }
    if home.is_some_and(|h| h == dir) {
        return Some(ConfigDir::Home);
    }
    accounts.iter().find(|a| a.as_path() == dir).map(|a| ConfigDir::Account(a.clone()))
}

/// What a probe asks: one login, its model.
pub(crate) type Key = (ConfigDir, String);

/// Windows the probe reported, and its failures, by when they were stored.
#[derive(Default)]
pub(crate) struct Cache(HashMap<Key, (Result<u64, String>, Instant)>);

impl Cache {
    pub(crate) fn get(&self, key: &Key, now: Instant) -> Option<Result<u64, String>> {
        let (result, at) = self.0.get(key)?;
        let ttl = if result.is_ok() { WINDOW_TTL } else { FAILURE_TTL };
        (now.saturating_duration_since(*at) < ttl).then(|| result.clone())
    }

    pub(crate) fn put(&mut self, key: Key, result: Result<u64, String>, now: Instant) {
        self.0.insert(key, (result, now));
    }
}

/// Each model's window, or why there is none.
pub(crate) type Answers = Vec<(String, Result<u64, String>)>;

pub(crate) struct ProbeAsk {
    pub db: Db,
    pub config: ConfigDir,
    pub models: Vec<String>,
}

/// Asks the CLI. Injected, so no test runs it.
pub(crate) type Probe = Arc<dyn Fn(ProbeAsk) -> Pin<Box<dyn Future<Output = Answers> + Send>> + Send + Sync>;
/// Tells the open views that `(project_id, run_id)`'s log changed.
pub(crate) type Announce = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// What one ensure pass found.
enum Ensured {
    Appended(String),
    Nothing,
    Missing(Key),
}

/// What appending to one run needs, read from its row.
struct Target {
    project_id: String,
    log: PathBuf,
    transcript: String,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct Reader {
    probe: Probe,
    announce: Announce,
    cache: Mutex<Cache>,
    /// One probe per login at a time; it asks for all of that login's models.
    flights: Mutex<HashMap<ConfigDir, Arc<tokio::sync::Mutex<()>>>>,
}

impl Reader {
    pub(crate) fn new(probe: Probe, announce: Announce) -> Self {
        Self { probe, announce, cache: Mutex::default(), flights: Mutex::default() }
    }

    #[cfg(test)]
    pub(crate) fn seed(&self, key: Key, result: Result<u64, String>) {
        locked(&self.cache).put(key, result, Instant::now());
    }

    fn cached(&self, key: &Key) -> Option<Result<u64, String>> {
        locked(&self.cache).get(key, Instant::now())
    }

    async fn target(db: &Db, run_id: &str) -> Option<Target> {
        let row = sqlx::query(
            "SELECT r.project_id, r.engine, r.status, r.transcript_path, p.path AS project_path \
             FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ? AND r.deleted_at IS NULL AND p.deleted_at IS NULL",
        )
        .bind(run_id)
        .fetch_optional(db)
        .await;
        let row = match row {
            Ok(row) => row?,
            Err(e) => {
                tracing::warn!(event = "claude_window_failed", run_id, error = %e);
                return None;
            }
        };
        let engine: String = row.get("engine");
        let status: String = row.get("status");
        // A live or parked run writes its own measurements.
        if engine != "claude" || status == "running" || crate::commands::transcript_baseline::is_held(run_id) {
            return None;
        }
        let transcript: String = row.get::<Option<String>, _>("transcript_path").filter(|s| !s.trim().is_empty())?;
        let project_path: String = row.get("project_path");
        Some(Target { project_id: row.get("project_id"), log: crate::data_root::get().run_log(&project_path, run_id), transcript })
    }

    /// Append the cached window to `run_id`'s log when it lacks one or our line holds another.
    /// `Missing`: it is not cached. `fast`: only the tail of a log ending with our line is
    /// read (the backfill).
    async fn ensure_with(&self, db: &Db, registry: Option<&RunRegistry>, run_id: &str, fast: bool) -> Ensured {
        // The row is read under the lock: a run resumed while this waited is seen as running.
        let _guard = APPEND.lock().await;
        if let Some(registry) = registry {
            if registry.lock().await.contains_key(run_id) {
                return Ensured::Nothing;
            }
        }
        let Some(Target { project_id, log, transcript }) = Self::target(db, run_id).await else { return Ensured::Nothing };
        let home = crate::home::home_dir().map(|h| h.join(".claude"));
        let global = crate::commands::claude_accounts::global_claude_dir();
        let accounts: Vec<PathBuf> =
            crate::commands::claude_accounts::account_config_dirs(db).await.into_iter().map(PathBuf::from).collect();
        let Some(config) = config_dir_of(&transcript, home.as_deref(), global.as_deref(), &accounts) else {
            tracing::debug!(event = "claude_window_no_login", run_id);
            return Ensured::Nothing;
        };
        let (mut file, Wanted { model, ours }) = match tokio::task::spawn_blocking(move || open_needing(&log, fast)).await {
            Ok(Ok(Some(found))) => found,
            Ok(Ok(None)) => return Ensured::Nothing,
            Ok(Err(e)) => return failed(run_id, &e),
            Err(e) => return failed(run_id, &e),
        };
        let key = (config, model);
        let window = match self.cached(&key) {
            // The CLI still reports what our line says.
            Some(Ok(window)) if ours == Some(window) => return Ensured::Nothing,
            Some(Ok(window)) => window,
            // Without an answer our old line stays.
            Some(Err(_)) => return Ensured::Nothing,
            None => return Ensured::Missing(key),
        };
        let line = window_line(&key.1, window);
        match tokio::task::spawn_blocking(move || append_line(&mut file, &line)).await {
            Ok(Ok(())) => {
                tracing::info!(event = "claude_window_appended", run_id, refreshed = ours.is_some());
                Ensured::Appended(project_id)
            }
            Ok(Err(e)) => failed(run_id, &e),
            Err(e) => failed(run_id, &e),
        }
    }

    /// Probe `config` for the `models` not cached, and cache every answer.
    async fn windows(&self, db: &Db, config: &ConfigDir, models: &[String]) {
        let flight = locked(&self.flights).entry(config.clone()).or_default().clone();
        let _flight = flight.lock().await;
        let mut missing: Vec<String> = Vec::new();
        for model in models {
            if !missing.contains(model) && self.cached(&(config.clone(), model.clone())).is_none() {
                missing.push(model.clone());
            }
        }
        for chunk in missing.chunks(MAX_MODELS) {
            let ask = ProbeAsk { db: db.clone(), config: config.clone(), models: chunk.to_vec() };
            let answers = (self.probe)(ask).await;
            let now = Instant::now();
            let mut cache = locked(&self.cache);
            for model in chunk {
                let answer = answers.iter().find(|(m, _)| m == model).map(|(_, r)| r.clone());
                let result = answer.unwrap_or_else(|| Err("no answer".into()));
                if let Err(error) = &result {
                    tracing::debug!(event = "claude_window_probe_failed", model = %model, error = %error);
                }
                cache.put((config.clone(), model.clone()), result, now);
            }
        }
    }

    /// [`Self::ensure`], with the background task when one was spawned.
    pub(crate) async fn ensure_or_spawn(
        self: &Arc<Self>,
        db: &Db,
        registry: Option<RunRegistry>,
        run_id: &str,
    ) -> (bool, Option<tokio::task::JoinHandle<()>>) {
        match self.ensure_with(db, registry.as_ref(), run_id, false).await {
            Ensured::Appended(_) => (true, None),
            Ensured::Nothing => (false, None),
            Ensured::Missing((config, model)) => {
                let (reader, db, run_id) = (self.clone(), db.clone(), run_id.to_owned());
                // On the caller's runtime: the sync's, or a test's.
                let task = tokio::spawn(async move {
                    reader.windows(&db, &config, &[model]).await;
                    // The log may have changed meanwhile: the rules run again on it.
                    if let Ensured::Appended(project_id) = reader.ensure_with(&db, registry.as_ref(), &run_id, false).await {
                        (reader.announce)(&project_id, &run_id);
                    }
                });
                (false, Some(task))
            }
        }
    }

    /// Give `run_id`'s log the window of its model when it lacks one or our line holds another.
    /// Never fails the caller and never waits for a probe. True when the line was appended here.
    pub(crate) async fn ensure(self: &Arc<Self>, db: &Db, registry: Option<RunRegistry>, run_id: &str) -> bool {
        self.ensure_or_spawn(db, registry, run_id).await.0
    }

    pub(crate) async fn after_sync(
        self: &Arc<Self>,
        db: &Db,
        registry: Option<RunRegistry>,
        outcome: Result<SyncOutcome, String>,
    ) -> Result<SyncOutcome, String> {
        if let Ok(SyncOutcome::Imported(id) | SyncOutcome::Updated(id)) = &outcome {
            self.ensure(db, registry, id).await;
        }
        outcome
    }

    /// Give every mirrored Claude run synced before this its window, or its current one: one
    /// probe per login for all the models its runs need. Returns `(project_id, run_id)` of
    /// each run appended to.
    pub(crate) async fn backfill(self: &Arc<Self>, db: &Db, registry: &RunRegistry) -> Vec<(String, String)> {
        let rows = sqlx::query(
            "SELECT r.id FROM runs r JOIN projects p ON p.id = r.project_id \
             WHERE r.engine = 'claude' AND r.mirrored = 1 AND r.status != 'running' AND r.deleted_at IS NULL \
               AND p.deleted_at IS NULL AND COALESCE(r.transcript_path, '') != ''",
        )
        .fetch_all(db)
        .await;
        let ids: Vec<String> = match rows {
            Ok(rows) => rows.iter().map(|r| r.get("id")).collect(),
            Err(e) => {
                tracing::warn!(event = "claude_window_backfill_failed", error = %e);
                return Vec::new();
            }
        };
        let mut appended = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let mut wanted: Vec<(ConfigDir, Vec<String>)> = Vec::new();
        for id in ids {
            match self.ensure_with(db, Some(registry), &id, true).await {
                Ensured::Appended(project_id) => appended.push((project_id, id)),
                Ensured::Nothing => {}
                Ensured::Missing((config, model)) => {
                    match wanted.iter_mut().find(|(c, _)| *c == config) {
                        Some((_, models)) => models.push(model),
                        None => wanted.push((config, vec![model])),
                    }
                    missing.push(id);
                }
            }
        }
        for (config, models) in &wanted {
            self.windows(db, config, models).await;
        }
        for id in missing {
            if let Ensured::Appended(project_id) = self.ensure_with(db, Some(registry), &id, true).await {
                appended.push((project_id, id));
            }
        }
        if !appended.is_empty() {
            tracing::info!(event = "claude_window_backfilled", runs = appended.len());
        }
        appended
    }
}

fn failed(run_id: &str, error: &dyn std::fmt::Display) -> Ensured {
    tracing::warn!(event = "claude_window_failed", run_id, error = %error);
    Ensured::Nothing
}

/// The model and window of the log's last line, when a previous pass appended it. Only the
/// backfill trusts it, to read only the tail of each log at each start: nothing after the
/// line can change the model.
fn last_ours(file: &mut File) -> io::Result<Option<Wanted>> {
    let len = file.metadata()?.len();
    let start = len.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    let tail = tail.trim_ascii_end();
    let line = match tail.iter().rposition(|b| *b == b'\n') {
        Some(at) => &tail[at + 1..],
        None if start == 0 => tail,
        None => return Ok(None),
    };
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return Ok(None) };
    if v["type"] != "context_usage" || v["engine"] != "claude" || v["source"] != SOURCE {
        return Ok(None);
    }
    let model = v.get("model").and_then(id).filter(|m| askable(m));
    let max = v.get("maxTokens").and_then(positive);
    Ok(model.zip(max).map(|(model, max)| Wanted { model: model.to_owned(), ours: Some(max) }))
}

/// `log`, opened for reading and writing, and the model it may need a window for. The append
/// goes through this handle: a rebuild that replaces the file meanwhile keeps its bytes.
/// Never for a missing log: it is not this run's yet.
pub(crate) fn open_needing(log: &Path, fast: bool) -> io::Result<Option<(File, Wanted)>> {
    if !log.is_file() {
        return Ok(None);
    }
    let mut file = OpenOptions::new().read(true).write(true).open(log)?;
    if fast {
        if let Some(ours) = last_ours(&mut file)? {
            return Ok(Some((file, ours)));
        }
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(wanted_model(BufReader::new(&file))?.map(|wanted| (file, wanted)))
}

pub(crate) fn append_line(file: &mut File, line: &str) -> io::Result<()> {
    let len = file.seek(SeekFrom::End(0))?;
    let mut last = [0u8; 1];
    if len > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let lead = if len > 0 && last[0] != b'\n' { "\n" } else { "" };
    append_cut_back(file, format!("{lead}{line}\n").as_bytes(), |f, b| f.write_all(b))
}

/// One `write` of `bytes` at the end: the earlier bytes stay an exact prefix. A failed
/// write is cut back to the old length through the same (write) handle, so no half line
/// stays; an append-only handle may not truncate on Windows.
pub(crate) fn append_cut_back(file: &mut File, bytes: &[u8], write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>) -> io::Result<()> {
    let base = file.seek(SeekFrom::End(0))?;
    if let Err(e) = write(file, bytes) {
        if let Err(cut) = file.set_len(base) {
            tracing::warn!(event = "claude_window_cut_failed", error = %cut);
        }
        return Err(e);
    }
    Ok(())
}

fn announce_changed(project_id: &str, run_id: &str) {
    if let Some(app) = APP.get() {
        // A view open on the run reloads its log (the watcher's event).
        let changed = serde_json::json!({ "project_id": project_id, "run_id": run_id });
        crate::runs::log_changed::announce(app, run_id, &changed);
    }
}

fn registry() -> Option<RunRegistry> {
    APP.get()?.try_state::<RunRegistry>().map(|r| r.inner().clone())
}

/// Keep the app for the probe and the announcements, then backfill once the startup's
/// heavier jobs have gone.
pub(crate) fn start(app: AppHandle, db: Db) {
    let _ = APP.set(app);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(crate::db_slow::CLAUDE_WINDOW_BACKFILL_DELAY).await;
        let Some(registry) = registry() else { return };
        for (project_id, run_id) in READER.backfill(&db, &registry).await {
            announce_changed(&project_id, &run_id);
        }
    });
}

/// The sync's outcome, after a sync that imported, rebuilt or renamed a Claude run: its
/// log gets the window if it has none, or a new one if our line holds another.
pub(crate) async fn after_sync(db: &Db, outcome: Result<SyncOutcome, String>) -> Result<SyncOutcome, String> {
    READER.after_sync(db, registry(), outcome).await
}

/// [`Reader::ensure`] through the app's reader.
pub(crate) async fn ensure(db: &Db, run_id: &str) -> bool {
    READER.ensure(db, registry(), run_id).await
}

#[cfg(test)]
#[path = "claude_window_reading_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "claude_window_hooks_tests.rs"]
mod hook_tests;

#[cfg(test)]
#[path = "claude_window_refresh_tests.rs"]
mod refresh_tests;
