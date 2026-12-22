//! Quick Look thumbnails in the file viewer: Office, iWork, Photoshop… files
//! the viewer has no renderer for show the image `qlmanage -t` makes of their
//! first page / slide (macOS only).
//!
//! Same path confinement as `read_project_file` (`resolve_readable`). Images
//! are cached flat in `<temp>/puppeteer-quicklook/` (a 0700 dir of this user
//! only) as `<key>-<px>.png`, a render the file itself failed as
//! `<key>-<px>.fail` (so a file Quick Look cannot read is not retried on every
//! open; our own errors, like a failed spawn, are not cached). The key hashes
//! the canonical path, mtime and size, so an edited file renders again; the
//! lock is the canonical path's, so one `qlmanage` runs per file at a time,
//! whatever size or version is asked. The cache stays under 200 MiB: the oldest
//! files go first, after each render and at app start, when staging dirs a
//! quit left behind go too. No name component starts with a dot: the asset
//! protocol never serves those (`asset_scope.rs`).
//!
//! Everything but the spawn is plain std and runs on every OS; the spawn
//! returns early off macOS (`cfg!`), and the command refuses before any work
//! there. Local only: not in the remote allow list.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State};

use super::resolve_readable;
use super::worktrees::WorkTrees;
use crate::db::Db;
use crate::procs::HideConsole;

pub(crate) const FEATURE: &str = "files.quicklook";
/// Total size the cache may keep.
const CAP: u64 = 200 << 20;
/// A `qlmanage` still running after this is killed (a corrupt file can hang it).
const TIMEOUT: Duration = Duration::from_secs(15);
const CACHE_DIR: &str = "puppeteer-quicklook";
const UNSUPPORTED_OS: &str = "unsupported: Quick Look is only available on macOS";
const UNSUPPORTED_TYPE: &str = "unsupported: not a Quick Look file type";
const FAILED: &str = "quicklook_failed";
/// The child's whole `PATH`: only the system's own tools (macOS-only value).
const CHILD_PATH: &str = "/usr/bin:/bin";

/// Same list and order as QUICKLOOK_EXT in src/lib/fileKind.ts (test
/// `quicklook_exts_match_the_frontend`).
pub(crate) const QUICKLOOK_EXT: [&str; 19] = [
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "pages", "numbers", "key", "heic",
    "tiff", "tif", "psd", "ai", "sketch",
];

// ── Core: std + sha2 only ─────────────────────────────────────────────────────

/// The OS (`std::env::consts::OS`) Quick Look exists on.
pub(crate) fn supported(os: &str) -> bool {
    os == "macos"
}

fn has_quicklook_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| QUICKLOOK_EXT.iter().any(|q| q.eq_ignore_ascii_case(e)))
}

fn clamp_px(px: u32) -> u32 {
    px.clamp(64, 2048)
}

/// Hex key of a file, whatever its version: the render lock.
fn path_key(canonical: &Path) -> String {
    let mut key = hex::encode(Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
    key.truncate(32);
    key
}

/// Hex key of one version of a file (the pixel size goes in the image's name).
fn file_key(canonical: &Path, mtime: SystemTime, size: u64) -> String {
    let nanos = mtime.duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut h = Sha256::new();
    h.update(canonical.as_os_str().as_encoded_bytes());
    h.update([0]);
    h.update(nanos.to_le_bytes());
    h.update(size.to_le_bytes());
    let mut key = hex::encode(h.finalize());
    key.truncate(32);
    key
}

/// Why a render made no image. `File`: the file's own outcome (bad exit, no
/// image, timeout), cached until the file changes. `Io`: ours (spawn, staging,
/// rename), so the next open tries again.
#[derive(Debug, PartialEq, Eq)]
enum RenderError {
    File(String),
    Io(String),
}

/// The files to delete, oldest (mtime) first, until the rest fit in `cap`.
fn eviction(mut entries: Vec<(PathBuf, SystemTime, u64)>, cap: u64) -> Vec<PathBuf> {
    let mut total: u64 = entries.iter().map(|e| e.2).sum();
    entries.sort_by_key(|e| e.1);
    let mut out = Vec::new();
    for (path, _, size) in entries {
        if total <= cap {
            break;
        }
        total -= size;
        out.push(path);
    }
    out
}

/// Keep the files of `dir` under `cap` bytes. Staging dirs are left alone (a
/// render may be writing into one; app start removes them, [`prune_for`]).
/// Errors are logged, not raised: the cache is only a cache.
fn prune(dir: &Path, cap: u64) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let entries = read
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (e.path(), meta.modified().unwrap_or(UNIX_EPOCH), meta.len()))
        })
        .collect();
    for path in eviction(entries, cap) {
        if let Err(error) = std::fs::remove_file(&path) {
            tracing::warn!(event = "quicklook_prune_failed", path = %path.display(), %error);
        }
    }
}

/// `path` resolves to a file inside `cache` (itself canonical): a `..` or a
/// link out of it is caught by resolving first.
fn inside(cache: &Path, path: &Path) -> bool {
    path.canonicalize().is_ok_and(|p| p.starts_with(cache))
}

/// The child's whole environment: no token or credential of ours reaches it.
fn child_env(get: impl Fn(&str) -> Option<OsString>) -> Vec<(&'static str, OsString)> {
    let mut env = vec![("PATH", OsString::from(CHILD_PATH))];
    for name in ["HOME", "TMPDIR"] {
        if let Some(v) = get(name) {
            env.push((name, v));
        }
    }
    env
}

/// Wait for `child`; at the deadline kill it, reap it, and return a `timeout` failure.
fn wait_or_kill(child: &mut Child, timeout: Duration) -> Result<ExitStatus, RenderError> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RenderError::File("timeout".to_string()));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RenderError::Io(e.to_string()));
            }
        }
    }
}

/// Run `f` while holding the lock of `key` (a file's path): one render of a file at a time.
fn with_key_lock<T>(key: &str, f: impl FnOnce() -> T) -> T {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let lock = map.lock().unwrap_or_else(PoisonError::into_inner).entry(key.to_string()).or_default().clone();
    let out = {
        let _one_at_a_time = lock.lock().unwrap_or_else(PoisonError::into_inner);
        f()
    };
    let mut locks = map.lock().unwrap_or_else(PoisonError::into_inner);
    // Ours and the map's: nobody else waits on it, so the entry can go.
    if Arc::strong_count(&lock) == 2 {
        locks.remove(key);
    }
    out
}

/// The first PNG `render` left in `staging`. qlmanage names it after the file
/// (in the file system's own normalisation), so it is found, not rebuilt.
fn first_png(staging: &Path) -> Option<PathBuf> {
    std::fs::read_dir(staging)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
}

/// Write the failure marker. `create_new`: never through a link someone
/// planted at that name.
fn mark_failed(fail: &Path, reason: &str) {
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(fail)
        .and_then(|mut f| f.write_all(reason.as_bytes()));
    if let Err(error) = written {
        tracing::warn!(event = "quicklook_fail_marker", path = %fail.display(), %error);
    }
}

/// The cached image `name` (`<version key>-<px>`) in `cache`, rendering it
/// first when neither the image nor a failure is cached. `render` writes a PNG
/// into the staging dir it is given; no PNG there is a failure of the file too
/// (qlmanage exits 0 on a file it cannot read). `lock` is the file's path key,
/// not the version's or the size's: two views asking two sizes, or a save in
/// the middle of a render, still run one `qlmanage` on the file at a time.
fn render_cached(
    cache: &Path,
    lock: &str,
    name: &str,
    render: impl FnOnce(&Path) -> Result<(), RenderError>,
) -> Result<PathBuf, String> {
    with_key_lock(lock, || {
        let png = cache.join(format!("{name}.png"));
        let fail = cache.join(format!("{name}.fail"));
        if !png.is_file() {
            if fail.is_file() {
                return Err(format!("{FAILED}: an earlier attempt failed"));
            }
            let staging = cache.join(format!("tmp-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&staging).map_err(|e| format!("{FAILED}: {e}"))?;
            let made = render(&staging)
                .and_then(|()| first_png(&staging).ok_or_else(|| RenderError::File("no image".to_string())))
                // A name nobody has yet (checked under the key lock): no rename over an open file.
                .and_then(|img| std::fs::rename(img, &png).map_err(|e| RenderError::Io(e.to_string())));
            if let Err(error) = std::fs::remove_dir_all(&staging) {
                tracing::warn!(event = "quicklook_staging_left", path = %staging.display(), %error);
            }
            match made {
                Ok(()) => prune(cache, CAP),
                Err(RenderError::File(e)) => {
                    tracing::warn!(event = "quicklook_failed", error = %e);
                    mark_failed(&fail, &e);
                    return Err(format!("{FAILED}: {e}"));
                }
                Err(RenderError::Io(e)) => {
                    tracing::warn!(event = "quicklook_failed", cached = false, error = %e);
                    return Err(format!("{FAILED}: {e}"));
                }
            }
        }
        if !inside(cache, &png) {
            return Err(format!("{FAILED}: image outside the cache"));
        }
        png.canonicalize().map_err(|e| format!("{FAILED}: {e}"))
    })
}

/// A staging dir last touched before this is no live render's: a render
/// lasts at most [`TIMEOUT`] (then its `qlmanage` is killed); twice that is margin.
fn stale_before(now: SystemTime) -> SystemTime {
    now.checked_sub(TIMEOUT * 2).unwrap_or(UNIX_EPOCH)
}

/// App start on `os` (`now`: the clock): remove the staging dirs a quit or
/// crash left behind, only the stale ones (the prune runs detached, a preview
/// may already be rendering), then trim the cache to `cap`. Only where Quick
/// Look exists: nothing is cached elsewhere.
fn prune_for(os: &str, dir: &Path, cap: u64, now: SystemTime) {
    if !supported(os) {
        return;
    }
    let Ok(dir) = own_dir(dir) else { return };
    let stale = stale_before(now);
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let staging = e.file_name().to_str().is_some_and(|n| n.starts_with("tmp-"));
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < stale);
        if staging && old && e.file_type().is_ok_and(|t| t.is_dir()) {
            if let Err(error) = std::fs::remove_dir_all(e.path()) {
                tracing::warn!(event = "quicklook_staging_left", path = %e.path().display(), %error);
            }
        }
    }
    prune(&dir, cap);
}

/// `dir` (canonical) when it is a real directory of this user that only this
/// user can read: not a link, not one another local user made first under a
/// shared `/tmp`, and not open to others (the images show the user's documents).
fn own_dir(dir: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{FAILED}: {e}"))?;
    let (ours, mode) = owner_and_mode(&meta);
    if !meta.is_dir() || !ours || !private_mode(mode) {
        return Err(format!("{FAILED}: {} is not this user's private directory", dir.display()));
    }
    dir.canonicalize().map_err(|e| format!("{FAILED}: {e}"))
}

/// No group / other bits in a Unix mode.
fn private_mode(mode: u32) -> bool {
    mode & 0o077 == 0
}

/// Whether this user owns it, and its Unix mode.
#[cfg(unix)]
fn owner_and_mode(meta: &std::fs::Metadata) -> (bool, u32) {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid has no preconditions and cannot fail.
    (meta.uid() == unsafe { libc::getuid() }, meta.mode())
}

/// Windows has no shared temp dir (`%LOCALAPPDATA%\Temp` is per user) and no Unix mode.
#[cfg(not(unix))]
fn owner_and_mode(_meta: &std::fs::Metadata) -> (bool, u32) {
    (true, 0o700)
}

/// Create `dir` (and missing parents) readable by this user only.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

// ── Glue ──────────────────────────────────────────────────────────────────────

/// OS check, path confinement, type check, then the cached image. `os`,
/// `cache` and `render` are parameters so tests drive every branch.
fn preview(
    os: &str,
    cache: &Path,
    project_path: &str,
    file_path: &str,
    px: u32,
    render: impl FnOnce(&Path, &Path, u32) -> Result<(), RenderError>,
) -> Result<PathBuf, String> {
    if !supported(os) {
        return Err(UNSUPPORTED_OS.to_string());
    }
    let root = Path::new(project_path)
        .canonicalize()
        .map_err(|e| format!("invalid project path: {e}"))?;
    let file = resolve_readable(&root, file_path, &WorkTrees::new(&root))?;
    if file.is_dir() {
        return Err(format!("{file_path} is a directory, not a file"));
    }
    if !has_quicklook_ext(&file) {
        return Err(UNSUPPORTED_TYPE.to_string());
    }
    let meta = std::fs::metadata(&file).map_err(|_| format!("File not found: {file_path}"))?;
    let px = clamp_px(px);
    let version = file_key(&file, meta.modified().unwrap_or(UNIX_EPOCH), meta.len());
    render_cached(cache, &path_key(&file), &format!("{version}-{px}"), |staging| render(staging, &file, px))
}

/// `qlmanage -t` of `file` into `staging`: absolute binary, argv (no shell),
/// a cleared environment, no console, killed at [`TIMEOUT`].
fn qlmanage(staging: &Path, file: &Path, px: u32) -> Result<(), RenderError> {
    if !cfg!(target_os = "macos") {
        return Err(RenderError::Io(UNSUPPORTED_OS.to_string()));
    }
    let mut child = Command::new("/usr/bin/qlmanage")
        .hide_console()
        .env_clear()
        .envs(child_env(|name| std::env::var_os(name)))
        .args(["-t", "-s", &px.to_string(), "-o"])
        .arg(staging)
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| RenderError::Io(e.to_string()))?;
    exit_result(wait_or_kill(&mut child, TIMEOUT)?)
}

/// A failing exit is the file's (`exit status: 1` as the reason, said once).
fn exit_result(status: ExitStatus) -> Result<(), RenderError> {
    if status.success() {
        Ok(())
    } else {
        Err(RenderError::File(format!("{status}")))
    }
}

fn cache_root() -> PathBuf {
    std::env::temp_dir().join(CACHE_DIR)
}

/// The cache dir under `temp`, created 0700, ours, canonical (what the asset
/// scope and `inside` match).
fn cache_dir_in(temp: &Path) -> Result<PathBuf, String> {
    let dir = temp.join(CACHE_DIR);
    create_private_dir(&dir).map_err(|e| format!("{FAILED}: {e}"))?;
    own_dir(&dir)
}

/// Let the webview load the cache's images: the temp dir's canonical path
/// (`/private/var/folders/…`) is not the `$TEMP` the static scope names.
fn allow_once(app: &AppHandle, dir: &Path) {
    static ALLOWED: OnceLock<()> = OnceLock::new();
    ALLOWED.get_or_init(|| {
        if let Err(error) = app.asset_protocol_scope().allow_directory(dir, false) {
            tracing::warn!(event = "asset_scope_allow_failed", path = %dir.display(), %error);
        }
    });
}

/// App start: see [`prune_for`].
pub(crate) fn prune_at_startup() {
    prune_for(std::env::consts::OS, &cache_root(), CAP, SystemTime::now());
}

#[derive(Debug, Serialize)]
pub struct QuickLookPreview {
    /// Canonical path of the image, inside the cache dir.
    path: String,
}

/// The Quick Look image of a project file (`maxPx`: longest side asked for).
#[tauri::command]
pub async fn quicklook_preview(
    app: AppHandle,
    db: State<'_, Db>,
    project_path: String,
    file_path: String,
    max_px: u32,
) -> Result<QuickLookPreview, String> {
    // The backend is the trust boundary: a stale window cannot run what the switch turned off.
    crate::features::require(db.inner(), FEATURE).await?;
    let path = tokio::task::spawn_blocking(move || {
        let os = std::env::consts::OS;
        if !supported(os) {
            return Err(UNSUPPORTED_OS.to_string());
        }
        let cache = cache_dir_in(&std::env::temp_dir())?;
        allow_once(&app, &cache);
        preview(os, &cache, &project_path, &file_path, max_px, qlmanage)
    })
    .await
    .map_err(|e| format!("join error: {e}"))??;
    Ok(QuickLookPreview { path: path.to_string_lossy().into_owned() })
}

#[cfg(test)]
#[path = "files_quicklook_tests.rs"]
mod tests;
