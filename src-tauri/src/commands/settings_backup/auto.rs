//! Automatic backup: the same file as a manual export, written on a schedule into a folder the
//! user picked (often one a sync client mirrors), keeping the newest N.
//!
//! Every setting here is machine-local: none is a portable key, so a backup never carries this
//! machine's folder to another one. The password for the secrets lives in the OS secret store
//! (`secrets.rs`), never in a setting or a backup. Desktop only: nothing is offered to the phone.

use super::{collect, seal, BackupInfo, Bundle, SecretPayload, MIN_PASSWORD_LEN};
use crate::db::Db;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, State};

#[path = "auto_plan.rs"]
pub(super) mod auto_plan;
#[path = "auto_fs.rs"]
pub(super) mod auto_fs;
#[cfg(test)]
#[path = "auto_tests.rs"]
mod tests;

use auto_fs::Io;
use auto_plan::{backup_name, is_due, Interval, Problem, NO_FOLDER, OTHER, SECRET_STORE};

const ENABLED: &str = "auto_backup_enabled";
const DIR: &str = "auto_backup_dir";
const INTERVAL: &str = "auto_backup_interval";
const KEEP: &str = "auto_backup_keep";
const LAST_AT: &str = "auto_backup_last_at";
const LAST_SIZE: &str = "auto_backup_last_size";
const LAST_SECRETS: &str = "auto_backup_last_secrets";
const LAST_ERROR: &str = "auto_backup_last_error";
/// Set once the password is in the OS store: a run can tell "no password" from "store
/// unreadable", and the status never reads the store (which can prompt on macOS).
const PASSWORD_SET: &str = "auto_backup_password_set";
const LAST_EXPORT_AT: &str = "settings_backup_last_export_at";
const LAST_IMPORT_AT: &str = "settings_backup_last_import_at";

/// Every key this feature writes. None is portable (`is_portable_setting`).
pub(crate) const MACHINE_KEYS: [&str; 11] = [
    ENABLED, DIR, INTERVAL, KEEP, LAST_AT, LAST_SIZE, LAST_SECRETS, LAST_ERROR, PASSWORD_SET,
    LAST_EXPORT_AT, LAST_IMPORT_AT,
];

const DEFAULT_KEEP: u32 = 10;
const MAX_KEEP: u32 = 100;
const FIRST_TICK: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_secs(60 * 60);

/// Answer of "Back up now" while a run holds the lock.
pub const BUSY: &str = "auto_backup_busy";

/// One run at a time: the hourly check and "Back up now" share it.
static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Config {
    enabled: bool,
    dir: Option<String>,
    interval: Interval,
    keep: u32,
    password_set: bool,
    last_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct LastError {
    code: String,
    detail: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupStatus {
    enabled: bool,
    dir: Option<String>,
    interval: &'static str,
    keep: u32,
    has_password: bool,
    running: bool,
    last_at: Option<String>,
    last_size: Option<u64>,
    last_with_secrets: Option<bool>,
    last_error: Option<LastError>,
    last_export_at: Option<String>,
    last_import_at: Option<String>,
}

fn stamp(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn db_err(e: sqlx::Error) -> String {
    e.to_string()
}

async fn rows(db: &Db) -> Result<HashMap<String, String>, String> {
    let marks = vec!["?"; MACHINE_KEYS.len()].join(",");
    let sql = format!("SELECT key, value FROM settings WHERE key IN ({marks})");
    let mut query = sqlx::query(&sql);
    for key in MACHINE_KEYS {
        query = query.bind(key);
    }
    let rows = query.fetch_all(db).await.map_err(db_err)?;
    Ok(rows.into_iter().map(|r| (r.get("key"), r.get("value"))).collect())
}

fn config_of(rows: &HashMap<String, String>) -> Config {
    let get = |k: &str| rows.get(k).map(String::as_str);
    Config {
        enabled: get(ENABLED) == Some("1"),
        dir: get(DIR).filter(|d| !d.is_empty()).map(str::to_string),
        interval: get(INTERVAL).and_then(Interval::parse).unwrap_or(Interval::Daily),
        keep: get(KEEP)
            .and_then(|k| k.parse().ok())
            .filter(|k| (1..=MAX_KEEP).contains(k))
            .unwrap_or(DEFAULT_KEEP),
        password_set: get(PASSWORD_SET) == Some("1"),
        last_at: get(LAST_AT)
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.with_timezone(&Utc)),
    }
}

async fn read_config(db: &Db) -> Result<Config, String> {
    Ok(config_of(&rows(db).await?))
}

async fn status(db: &Db) -> Result<AutoBackupStatus, String> {
    let rows = rows(db).await?;
    let cfg = config_of(&rows);
    let get = |k: &str| rows.get(k).cloned();
    Ok(AutoBackupStatus {
        enabled: cfg.enabled,
        dir: cfg.dir,
        interval: cfg.interval.as_str(),
        keep: cfg.keep,
        has_password: cfg.password_set,
        running: RUNNING.try_lock().is_err(),
        last_at: get(LAST_AT),
        last_size: get(LAST_SIZE).and_then(|s| s.parse().ok()),
        last_with_secrets: get(LAST_SECRETS).map(|s| s == "1"),
        last_error: get(LAST_ERROR).and_then(|e| serde_json::from_str(&e).ok()),
        last_export_at: get(LAST_EXPORT_AT),
        last_import_at: get(LAST_IMPORT_AT),
    })
}

/// Checks every field; `Ok` carries what to save. Touches the disk only to see that the folder
/// exists (call off the async workers).
fn validate(enabled: bool, dir: Option<String>, interval: &str, keep: u32) -> Result<(Option<String>, Interval), String> {
    if !(1..=MAX_KEEP).contains(&keep) {
        return Err(format!("Keep must be between 1 and {MAX_KEEP} backups"));
    }
    let interval = Interval::parse(interval).ok_or_else(|| format!("Unknown backup frequency: {interval}"))?;
    let dir = dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
    if let Some(d) = &dir {
        let path = Path::new(d);
        if !path.is_absolute() {
            return Err(format!("{d}: choose a full folder path"));
        }
        // A switched-off block may keep a folder that is gone (an unplugged drive); it is
        // checked again when the switch goes on.
        if enabled && !path.is_dir() {
            return Err(format!("{d}: not an existing folder"));
        }
    }
    if enabled && dir.is_none() {
        return Err("Choose a folder before turning automatic backup on".to_string());
    }
    Ok((dir, interval))
}

/// Validate everything, then write everything: an invalid field changes nothing. Never deletes
/// a file: a lower `keep` applies at the next successful run.
async fn save_config(db: &Db, enabled: bool, dir: Option<String>, interval: String, keep: u32) -> Result<(), String> {
    let (dir, interval) = tokio::task::spawn_blocking(move || validate(enabled, dir, &interval, keep))
        .await
        .map_err(|e| e.to_string())??;
    let mut tx = db.begin().await.map_err(db_err)?;
    let enabled = if enabled { "1" } else { "0" };
    let keep = keep.to_string();
    for (key, value) in [(ENABLED, enabled), (INTERVAL, interval.as_str()), (KEEP, keep.as_str())] {
        put(&mut *tx, key, value).await?;
    }
    match &dir {
        Some(d) => put(&mut *tx, DIR, d).await?,
        None => drop_key(&mut *tx, DIR).await?,
    }
    tx.commit().await.map_err(db_err)
}

async fn put<'e>(db: impl sqlx::SqliteExecutor<'e>, key: &str, value: &str) -> Result<(), String> {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(db_err)
}

async fn drop_key<'e>(db: impl sqlx::SqliteExecutor<'e>, key: &str) -> Result<(), String> {
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(key)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// A bookkeeping write that must not fail the export / import it follows.
async fn mark(db: &Db, key: &str, now: DateTime<Utc>) {
    if let Err(e) = put(db, key, &stamp(now)).await {
        tracing::warn!(event = "settings_backup_mark_failed", key, error = %e);
    }
}

/// A manual export went through.
pub(super) async fn mark_export(db: &Db) {
    mark(db, LAST_EXPORT_AT, Utc::now()).await;
}

/// An import went through.
pub(super) async fn mark_import(db: &Db) {
    mark(db, LAST_IMPORT_AT, Utc::now()).await;
}

/// The backup file's bytes: `payload` sealed under `password` when there is one, else left out.
async fn finish(mut bundle: Bundle, payload: SecretPayload, password: Option<String>) -> Result<(Vec<u8>, BackupInfo), String> {
    if let Some(password) = password {
        let sealed = tokio::task::spawn_blocking(move || seal(&payload, &password))
            .await
            .map_err(|e| e.to_string())??;
        bundle.secrets = Some(sealed);
    }
    let json = serde_json::to_vec_pretty(&bundle).map_err(|e| e.to_string())?;
    Ok((json, bundle.info()))
}

/// A backup file's bytes, the same for a manual export and an automatic one.
pub(super) async fn build_backup(app: &AppHandle, db: &Db, password: Option<String>) -> Result<(Vec<u8>, BackupInfo), String> {
    let (bundle, payload) = collect(app, db, password.is_some()).await?;
    finish(bundle, payload, password).await
}

/// Under the data root when no automatic backup folder is live.
const PRE_IMPORT_DIR: &str = "settings-backups";

/// The configuration as it is, saved before an import overwrites it: no secrets, named and rotated
/// like an automatic backup. In the automatic folder while automatic backup is on (a switched-off
/// one may be gone, see `validate`), else in `<data_root>/settings-backups`, created here. Returns
/// the file written; the error names the folder or the file.
async fn pre_import_core<Fut>(
    db: &Db,
    io: &Io,
    now: DateTime<Utc>,
    data_root: &Path,
    produce: impl FnOnce(bool) -> Fut,
) -> Result<PathBuf, String>
where
    Fut: Future<Output = Result<(Bundle, SecretPayload), String>>,
{
    let cfg = read_config(db).await?;
    let (dir, create) = match cfg.dir.filter(|_| cfg.enabled) {
        Some(d) => (PathBuf::from(d), false),
        None => (data_root.join(PRE_IMPORT_DIR), true),
    };
    let (bundle, payload) = produce(false).await?;
    let (data, _) = finish(bundle, payload, None).await?;
    let rand8: String = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let (io, keep) = (io.clone(), cfg.keep as usize);
    tokio::task::spawn_blocking(move || {
        if create {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        auto_fs::check_dir(&io, &dir).map_err(|p| p.detail)?;
        // `rename` replaces a file: a backup written in the same second stays.
        let mut at = now;
        while dir.join(backup_name(at)).exists() {
            at += TimeDelta::seconds(1);
        }
        // A write error's detail starts with the file's name.
        let stored = auto_fs::store(&io, &dir, at, &rand8, &data, keep)
            .map_err(|p| dir.join(p.detail).display().to_string())?;
        if let Some(p) = stored.prune.as_ref().or(stored.sweep.as_ref()) {
            tracing::warn!(event = "pre_import_backup_rotation_failed", code = p.code);
        }
        Ok(dir.join(backup_name(at)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The import's answer when the backup before it failed: nothing was written. Coded, so the UI
/// shows it in its language (`backendError.ts`).
fn refused(reason: String) -> String {
    tracing::warn!(event = "pre_import_backup_failed", error = %reason);
    format!("safety_backup_failed: '{reason}' Nothing was imported: the current settings could not be backed up first.")
}

/// [`pre_import_core`] on this machine.
pub(super) async fn save_pre_import(app: &AppHandle, db: &Db) -> Result<PathBuf, String> {
    let root = crate::data_root::root_dir().map_err(|e| refused(e.to_string()))?;
    pre_import_core(db, &Io::system(), Utc::now(), &root, |with| collect(app, db, with)).await.map_err(refused)
}

/// What a successful run wrote.
struct Done {
    size: u64,
    with_secrets: bool,
    prune: Option<Problem>,
}

fn joined(e: tokio::task::JoinError) -> Problem {
    Problem::new(OTHER, e.to_string())
}

/// One run with its inputs passed in, so tests need neither an `AppHandle` nor the OS store:
/// `password` reads the store (blocking), `produce(with_secrets)` collects the data.
async fn attempt<Fut>(
    cfg: &Config,
    io: &Io,
    now: DateTime<Utc>,
    password: impl FnOnce() -> Result<Option<String>, String> + Send + 'static,
    produce: impl FnOnce(bool) -> Fut,
) -> Result<Done, Problem>
where
    Fut: Future<Output = Result<(Bundle, SecretPayload), String>>,
{
    let dir = PathBuf::from(cfg.dir.as_deref().ok_or_else(|| Problem::new(NO_FOLDER, ""))?);
    // Before collecting and sealing: a missing drive must not cost a store read every hour.
    let (check_io, check_dir) = (io.clone(), dir.clone());
    tokio::task::spawn_blocking(move || auto_fs::check_dir(&check_io, &check_dir))
        .await
        .map_err(joined)??;
    let password = if cfg.password_set {
        // Set but unreadable: fail visibly rather than quietly write a backup without secrets.
        match tokio::task::spawn_blocking(password).await.map_err(joined)? {
            Ok(Some(p)) => Some(p),
            Ok(None) => {
                let store = crate::secrets::store_name();
                return Err(Problem::new(SECRET_STORE, format!("{store}: the automatic backup password is missing")));
            }
            Err(e) => return Err(Problem::new(SECRET_STORE, e)),
        }
    } else {
        None
    };
    let with_secrets = password.is_some();
    let (bundle, payload) = produce(with_secrets).await.map_err(|e| Problem::new(OTHER, e))?;
    let (data, _) = finish(bundle, payload, password).await.map_err(|e| Problem::new(OTHER, e))?;
    let rand8: String = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let (io, keep) = (io.clone(), cfg.keep as usize);
    let stored = tokio::task::spawn_blocking(move || auto_fs::store(&io, &dir, now, &rand8, &data, keep))
        .await
        .map_err(joined)??;
    if let Some(p) = &stored.sweep {
        tracing::warn!(event = "auto_backup_sweep_failed", code = p.code);
    }
    Ok(Done { size: stored.size, with_secrets, prune: stored.prune })
}

fn error_json(p: &Problem) -> String {
    serde_json::to_string(&LastError { code: p.code.to_string(), detail: p.detail.clone() }).unwrap_or_default()
}

/// Record the outcome. A failure leaves the last success time, so the run stays due and the next
/// check retries.
async fn record(db: &Db, now: DateTime<Utc>, outcome: &Result<Done, Problem>) -> Result<(), String> {
    match outcome {
        Ok(done) => {
            let mut tx = db.begin().await.map_err(db_err)?;
            put(&mut *tx, LAST_AT, &stamp(now)).await?;
            put(&mut *tx, LAST_SIZE, &done.size.to_string()).await?;
            put(&mut *tx, LAST_SECRETS, if done.with_secrets { "1" } else { "0" }).await?;
            match &done.prune {
                Some(p) => put(&mut *tx, LAST_ERROR, &error_json(p)).await?,
                None => drop_key(&mut *tx, LAST_ERROR).await?,
            }
            tx.commit().await.map_err(db_err)
        }
        Err(p) => {
            tracing::warn!(event = "auto_backup_failed", code = p.code);
            put(db, LAST_ERROR, &error_json(p)).await
        }
    }
}

async fn run_core<Fut>(
    db: &Db,
    cfg: &Config,
    io: &Io,
    now: DateTime<Utc>,
    password: impl FnOnce() -> Result<Option<String>, String> + Send + 'static,
    produce: impl FnOnce(bool) -> Fut,
) where
    Fut: Future<Output = Result<(Bundle, SecretPayload), String>>,
{
    let outcome = attempt(cfg, io, now, password, produce).await;
    if let Err(e) = record(db, now, &outcome).await {
        tracing::warn!(event = "auto_backup_record_failed", error = %e);
    }
}

/// The scheduled check: a run when switched on and due, unless one is running.
async fn check_core<Fut>(
    lock: &tokio::sync::Mutex<()>,
    db: &Db,
    io: &Io,
    now: DateTime<Utc>,
    password: impl FnOnce() -> Result<Option<String>, String> + Send + 'static,
    produce: impl FnOnce(bool) -> Fut,
) where
    Fut: Future<Output = Result<(Bundle, SecretPayload), String>>,
{
    let Ok(_running) = lock.try_lock() else {
        return;
    };
    let cfg = match read_config(db).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::warn!(event = "auto_backup_config_unreadable", error = %e);
            return;
        }
    };
    if cfg.enabled && is_due(cfg.last_at, cfg.interval, now) {
        run_core(db, &cfg, io, now, password, produce).await;
    }
}

/// "Back up now": a run whatever the switch and the schedule say; [`BUSY`] while one runs.
async fn run_now_core<Fut>(
    lock: &tokio::sync::Mutex<()>,
    db: &Db,
    io: &Io,
    now: DateTime<Utc>,
    password: impl FnOnce() -> Result<Option<String>, String> + Send + 'static,
    produce: impl FnOnce(bool) -> Fut,
) -> Result<(), String>
where
    Fut: Future<Output = Result<(Bundle, SecretPayload), String>>,
{
    let Ok(_running) = lock.try_lock() else {
        return Err(BUSY.to_string());
    };
    let cfg = read_config(db).await?;
    run_core(db, &cfg, io, now, password, produce).await;
    Ok(())
}

async fn check(app: &AppHandle, db: &Db) {
    let produce = |with: bool| collect(app, db, with);
    check_core(&RUNNING, db, &Io::system(), Utc::now(), crate::secrets::get_auto_backup_password, produce).await;
}

/// Start the check: 30 s after start, then hourly. A run missed while the app was closed or the
/// machine slept happens once at the next check. Only an in-app timer: no OS scheduler.
pub fn start(app: AppHandle, db: Db) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK).await;
        loop {
            check(&app, &db).await;
            tokio::time::sleep(TICK).await;
        }
    });
}

#[tauri::command]
pub async fn get_auto_backup_status(db: State<'_, Db>) -> Result<AutoBackupStatus, String> {
    status(db.inner()).await
}

#[tauri::command]
pub async fn set_auto_backup_config(
    app: AppHandle,
    db: State<'_, Db>,
    enabled: bool,
    dir: Option<String>,
    interval: String,
    keep: u32,
) -> Result<AutoBackupStatus, String> {
    save_config(db.inner(), enabled, dir, interval, keep).await?;
    // Turning it on or shortening the interval writes promptly.
    let db_owned = db.inner().clone();
    tauri::async_runtime::spawn(async move { check(&app, &db_owned).await });
    status(db.inner()).await
}

#[tauri::command]
pub async fn set_auto_backup_password(db: State<'_, Db>, password: String) -> Result<AutoBackupStatus, String> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(format!("The password must be at least {MIN_PASSWORD_LEN} characters"));
    }
    tokio::task::spawn_blocking(move || crate::secrets::set_auto_backup_password(&password))
        .await
        .map_err(|e| e.to_string())??;
    put(db.inner(), PASSWORD_SET, "1").await?;
    status(db.inner()).await
}

/// Back to backups without secrets. The flag goes even when the store cannot be written (the
/// store is unreadable, so every run would fail): a password left in the store is never used
/// without the flag, and the next "Set password" overwrites it.
async fn clear_password(db: &Db, clear: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<(), String> {
    match tokio::task::spawn_blocking(clear).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => tracing::warn!(event = "auto_backup_password_left_in_store"),
        Err(e) => tracing::warn!(event = "auto_backup_password_left_in_store", error = %e),
    }
    drop_key(db, PASSWORD_SET).await
}

#[tauri::command]
pub async fn clear_auto_backup_password(db: State<'_, Db>) -> Result<AutoBackupStatus, String> {
    clear_password(db.inner(), crate::secrets::clear_auto_backup_password).await?;
    status(db.inner()).await
}

#[tauri::command]
pub async fn run_auto_backup_now(app: AppHandle, db: State<'_, Db>) -> Result<AutoBackupStatus, String> {
    let db = db.inner();
    let produce = |with: bool| collect(&app, db, with);
    run_now_core(&RUNNING, db, &Io::system(), Utc::now(), crate::secrets::get_auto_backup_password, produce).await?;
    status(db).await
}
