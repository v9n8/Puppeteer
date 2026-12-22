//! On-disk credential stores that Library on disk, Memory, Import and the data root refuse
//! (Puppeteer's app data, `~/.ssh`, cloud CLI logins, a project's dotenv files, …).
//! The file viewer does not check them.
//!
//! [`SecretPaths`] matches a canonical path against those stores by name and by identity
//! ([`FileId`]). Library on disk, Memory, Import and the data root use it, and so does the
//! remote-desktop file policy (`remote::fs_policy`) for now.

use std::path::{Component, Path, PathBuf};

use tauri::{Manager, Runtime};

/// Directories under HOME holding credentials (keys, CLI logins, tokens).
/// Every OS's stores on every OS: a disk of another machine can be mounted
/// here, and a name that does not exist denies nothing.
const SECRET_HOME_DIRS: &[&str] = &[
    ".puppeteer",
    ".puppeteer-dev",
    ".ssh",
    ".aws",
    ".azure",
    ".codex",
    ".gnupg",
    ".kube",
    ".docker",
    ".password-store",
    // Terraform Cloud / registry API tokens.
    ".terraform.d",
    ".config/gh",
    ".config/glab-cli",
    ".config/gcloud",
    "Library/Keychains",
    // macOS: glab's config when the legacy `~/.config/glab-cli` is absent.
    "Library/Application Support/glab-cli",
    // Linux: GNOME Keyring (`$XDG_DATA_HOME/keyrings`, before 2012
    // `~/.gnome2/keyrings`) and KWallet.
    ".local/share/keyrings",
    ".gnome2/keyrings",
    ".local/share/kwalletd",
    // Windows: Credential Manager / Vault and the DPAPI master keys, user
    // certificates and private keys that unlock them.
    "AppData/Roaming/Microsoft/Credentials",
    "AppData/Local/Microsoft/Credentials",
    "AppData/Roaming/Microsoft/Vault",
    "AppData/Local/Microsoft/Vault",
    "AppData/Roaming/Microsoft/Protect",
    "AppData/Roaming/Microsoft/Crypto",
    "AppData/Roaming/Microsoft/SystemCertificates",
    // Windows: CLI logins kept under AppData instead of `.config` / `~/.gnupg`
    // (GnuPG: roaming by default, local on some installs).
    "AppData/Roaming/GitHub CLI",
    "AppData/Local/glab-cli",
    "AppData/Roaming/gcloud",
    "AppData/Roaming/gnupg",
    "AppData/Local/gnupg",
];

/// Readable parts of a [`SECRET_HOME_DIRS`] entry: Codex session transcripts
/// (the file viewer opens them, like `~/.claude/projects`).
const ALLOWED_HOME_DIRS: &[&str] = &[".codex/sessions", ".codex/archived_sessions"];

/// Credential files under HOME.
pub(crate) const SECRET_HOME_FILES: &[&str] = &[
    ".claude/.credentials.json",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    // Shell history (commands typed with a token in them), Vault's token, PostgreSQL passwords.
    ".zsh_history",
    ".bash_history",
    ".vault-token",
    ".pgpass",
];

/// HOME file-name prefixes holding credentials (`~/.claude.json` and its
/// `.backup` copies carry the Claude account).
pub(crate) const SECRET_HOME_FILE_PREFIXES: &[&str] = &[".claude.json"];

// A project's dotenv files, in any folder (`env_files::is_env_file`).
mod env_files;

/// Puppeteer's own app data folders (prod and dev builds, all their accounts,
/// server keys, sandboxed CLI logins) are named after this identifier.
const APP_ID_PREFIX: &str = "io.github.v9n8.puppeteer";

/// Windows: the webview keeps its data (cookies, storage) in the local app
/// data dir (`%LOCALAPPDATA%\io.github.v9n8.puppeteer`), not next to the
/// roaming one Tauri calls app data. Elsewhere both are the same folder.
#[cfg(windows)]
const LOCAL_APP_DATA: &str = "AppData/Local";

/// Folders holding every user's home (`/Users`, `C:\Users`; Linux `/home`),
/// lower-cased.
#[cfg(target_os = "macos")]
const HOME_PARENTS: &[&str] = &["users"];
#[cfg(not(target_os = "macos"))]
const HOME_PARENTS: &[&str] = &["users", "home"];

/// Where an app's data folder lies in a home: Tauri's data dirs.
#[cfg(target_os = "macos")]
const APP_DATA_BASES: &[&str] = &["Library/Application Support"];
#[cfg(not(target_os = "macos"))]
const APP_DATA_BASES: &[&str] = &["Library/Application Support", ".local/share", "AppData/Roaming", "AppData/Local"];

/// Readable parts of this app's data dir: Slack thread downloads (previews),
/// the log folder (`remote_fs_log_dir`) and long pastes saved as `.txt` or queued
/// images (`commands::paste_as_file`; `save_pasted_image` is allowed). Never credentials.
pub(crate) const ALLOWED_APP_DIRS: &[&str] = &["slack-threads", "logs", "pastes"];

/// Backup stores, anywhere (a Time Machine disk holds copies of every
/// credential store above): folder names, and bundle extensions.
const BACKUP_NAMES: &[&str] = &["backups.backupdb", ".timemachine", ".mobilebackups", "com.apple.timemachine.localsnapshots"];
const BACKUP_SUFFIXES: &[&str] = &[".backupbundle", ".sparsebundle"];

/// macOS: the data volume's firmlink. `/Users/x` and
/// `/System/Volumes/Data/Users/x` are the same files, and `canonicalize` keeps
/// whichever form it was given. No path elsewhere starts with it.
pub const DATA_VOLUME: &str = "/System/Volumes/Data";

/// A file's identity: (device, inode) — on Windows (volume serial, file id).
/// Matching on it sees through every alias of a path (firmlinks, hard links,
/// junctions, case, bind mounts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId(u64, u128);

impl FileId {
    /// The device (Windows: volume) the file lives on.
    pub fn dev(&self) -> u64 {
        self.0
    }

    /// `None` when `path` does not exist (or its file system has no ids).
    pub fn of(path: &Path) -> Option<FileId> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(path).ok().map(|m| FileId(m.dev(), u128::from(m.ino())))
        }
        #[cfg(windows)]
        {
            windows_file_id(path)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = path;
            None
        }
    }
}

/// `GetFileInformationByHandleEx(FileIdInfo)`: the 128-bit id, as the 64-bit
/// index of `GetFileInformationByHandle` is not unique on ReFS (Dev Drives).
/// Declared here because std's `MetadataExt::file_index` is still unstable.
#[cfg(windows)]
fn windows_file_id(path: &Path) -> Option<FileId> {
    use std::ffi::c_void;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    /// `FILE_ID_INFO` (winbase.h).
    #[repr(C)]
    struct FileIdInfo {
        volume_serial_number: u64,
        file_id: [u8; 16],
    }
    /// `FILE_INFO_BY_HANDLE_CLASS::FileIdInfo`.
    const FILE_ID_INFO: i32 = 18;
    /// Lets a directory be opened; links and junctions are followed.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(file: *mut c_void, class: i32, info: *mut c_void, size: u32) -> i32;
    }

    // No access rights asked (like std's `fs::metadata`): the file is only queried.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    let mut info = FileIdInfo { volume_serial_number: 0, file_id: [0; 16] };
    // SAFETY: `info` is a FILE_ID_INFO of the size passed, `file` stays open.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO,
            (&mut info as *mut FileIdInfo).cast(),
            std::mem::size_of::<FileIdInfo>() as u32,
        )
    };
    (ok != 0).then(|| FileId(info.volume_serial_number, u128::from_le_bytes(info.file_id)))
}

/// `path` without the [`DATA_VOLUME`] prefix (`/System/Volumes/Data/Users/x`
/// → `/Users/x`); unchanged otherwise.
pub fn strip_data_volume(path: &Path) -> PathBuf {
    match path.strip_prefix(DATA_VOLUME) {
        Ok(rest) => Path::new("/").join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// The paths a remote-desktop read must never return.
///
/// Matching is on canonical paths, component by component and
/// case-insensitively (macOS volumes usually are), so `..`, symlinks and case
/// games all land on the real location first.
#[derive(Debug, Clone)]
pub struct SecretPaths {
    home: Option<PathBuf>,
    dirs: Vec<PathBuf>,
    allowed: Vec<PathBuf>,
    files: Vec<PathBuf>,
    /// Folders whose children named `io.github.v9n8.puppeteer*` are denied (where the
    /// app data dir lives).
    app_parents: Vec<PathBuf>,
    /// The same stores by identity (those that exist), for [`Self::denies`]'s
    /// ancestor walk.
    dir_ids: Vec<FileId>,
    allowed_ids: Vec<FileId>,
    file_ids: Vec<FileId>,
    app_parent_ids: Vec<FileId>,
}

impl SecretPaths {
    /// Policy for a given HOME and this app's data dir.
    pub fn new(home: Option<&Path>, app_data: Option<&Path>) -> Self {
        Self::build(home, app_data, &[])
    }

    /// Policy for a given HOME and data root: the active root plays the app data dir (its
    /// allowed parts readable), and both builds' legacy app data dirs are denied whole, active
    /// or not.
    pub fn with_data_root(home: Option<&Path>, root: &crate::data_root::DataRoot) -> Self {
        Self::build(home, Some(root.root()), &root.legacy_app_data_dirs())
    }

    /// [`Self::new`] plus `extra_dirs` denied like a credential store.
    fn build(home: Option<&Path>, app_data: Option<&Path>, extra_dirs: &[PathBuf]) -> Self {
        let mut p = SecretPaths {
            home: None,
            dirs: Vec::new(),
            allowed: Vec::new(),
            files: Vec::new(),
            app_parents: Vec::new(),
            dir_ids: Vec::new(),
            allowed_ids: Vec::new(),
            file_ids: Vec::new(),
            app_parent_ids: Vec::new(),
        };
        if let Some(home) = home {
            for h in both_forms(home) {
                p.dirs.extend(SECRET_HOME_DIRS.iter().flat_map(|d| both_forms(&join_rel(&h, d))));
                p.allowed.extend(ALLOWED_HOME_DIRS.iter().flat_map(|d| both_forms(&join_rel(&h, d))));
                p.files.extend(SECRET_HOME_FILES.iter().flat_map(|f| both_forms(&join_rel(&h, f))));
                #[cfg(windows)]
                p.app_parents.extend(both_forms(&join_rel(&h, LOCAL_APP_DATA)));
            }
            p.home = Some(canonical_or_self(home));
        }
        if let Some(app_data) = app_data {
            p.dirs.extend(both_forms(app_data));
            p.allowed.extend(ALLOWED_APP_DIRS.iter().flat_map(|d| both_forms(&app_data.join(d))));
            p.app_parents.extend(app_data.parent().into_iter().flat_map(both_forms));
        }
        p.dirs.extend(extra_dirs.iter().flat_map(|d| both_forms(d)));
        let ids = |paths: &[PathBuf]| paths.iter().filter_map(|x| FileId::of(x)).collect::<Vec<_>>();
        p.dir_ids = ids(&p.dirs);
        p.allowed_ids = ids(&p.allowed);
        p.file_ids = ids(&p.files);
        p.app_parent_ids = ids(&p.app_parents);
        p
    }

    /// The policy of this machine.
    pub fn for_app<R: Runtime>(app: &tauri::AppHandle<R>) -> Self {
        let home = app.path().home_dir().ok();
        Self::with_data_root(home.as_deref(), &crate::data_root::get())
    }

    /// Whether `path` (already canonical) is or lies under a credential store:
    /// by name (also with the [`DATA_VOLUME`] prefix dropped) or by identity —
    /// the closest ancestor that is a store, or an allowed part of one, decides.
    pub fn denies(&self, path: &Path) -> bool {
        self.denies_by_name(path) || self.denies_by_name(&strip_data_volume(path)) || self.denies_by_id(path)
    }

    fn denies_by_id(&self, path: &Path) -> bool {
        let mut first = true;
        for ancestor in path.ancestors() {
            let Some(id) = FileId::of(ancestor) else {
                first = false;
                continue;
            };
            if first && self.file_ids.contains(&id) {
                return true;
            }
            first = false;
            if self.allowed_ids.contains(&id) {
                return false;
            }
            if self.dir_ids.contains(&id) {
                return true;
            }
            let named_app = ancestor
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(APP_ID_PREFIX));
            if named_app && ancestor.parent().and_then(FileId::of).is_some_and(|pid| self.app_parent_ids.contains(&pid)) {
                return true;
            }
        }
        false
    }

    fn denies_by_name(&self, path: &Path) -> bool {
        if path.file_name().is_some_and(|n| env_files::is_env_file(&n.to_string_lossy())) {
            return true;
        }
        if self.in_backup_or_other_home(path) {
            return true;
        }
        if self.files.iter().any(|f| same_path(path, f)) {
            return true;
        }
        if let Some(home) = &self.home {
            let in_home = path.parent().is_some_and(|parent| same_path(parent, home));
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if in_home && SECRET_HOME_FILE_PREFIXES.iter().any(|pre| name.starts_with(pre)) {
                return true;
            }
        }
        let allowed = self.allowed.iter().any(|a| is_under(path, a));
        for parent in &self.app_parents {
            if let Some(child) = child_under(path, parent) {
                if child.to_lowercase().starts_with(APP_ID_PREFIX) && !allowed {
                    return true;
                }
            }
        }
        let denied = self.dirs.iter().any(|d| is_under(path, d));
        denied && !allowed
    }

    /// Whether `path` is in a backup store, or in a credential store of a home
    /// other than this user's (`…/Users/<name>/.ssh`, `…/Users/<name>/Library/
    /// Application Support/io.github.v9n8.puppeteer*`, …) — the internal disk of another
    /// Mac or a backup mounted under `/Volumes`. By name: those are not ours.
    fn in_backup_or_other_home(&self, path: &Path) -> bool {
        let p = parts(&strip_data_volume(path));
        if p.iter().any(|c| BACKUP_NAMES.contains(&c.as_str()) || BACKUP_SUFFIXES.iter().any(|s| c.ends_with(s))) {
            return true;
        }
        let own = self.home.as_deref().map(parts);
        let split = |rel: &str| -> Vec<String> { rel.split('/').map(str::to_lowercase).collect() };
        let starts = |rest: &[String], rel: &str| {
            let r = split(rel);
            rest.len() >= r.len() && rest[..r.len()] == r[..]
        };
        for i in 0..p.len().saturating_sub(2) {
            if !HOME_PARENTS.contains(&p[i].as_str()) || own.as_deref() == Some(&p[..i + 2]) {
                continue;
            }
            let rest = &p[i + 2..];
            if ALLOWED_HOME_DIRS.iter().any(|d| starts(rest, d)) {
                continue;
            }
            let app = APP_DATA_BASES.iter().any(|base| {
                starts(rest, base) && rest.get(split(base).len()).is_some_and(|n| n.starts_with(APP_ID_PREFIX))
            });
            if app
                || SECRET_HOME_DIRS.iter().any(|d| starts(rest, d))
                || SECRET_HOME_FILES.iter().any(|f| split(f) == rest)
                || (rest.len() == 1 && SECRET_HOME_FILE_PREFIXES.iter().any(|pre| rest[0].starts_with(pre)))
            {
                return true;
            }
        }
        false
    }

    /// Every credential store this policy knows that exists, Puppeteer's app data
    /// folders included: what a rename / delete must never take along.
    pub fn protected(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.dirs.iter().chain(&self.files).filter(|p| p.exists()).cloned().collect();
        for parent in &self.app_parents {
            let Ok(entries) = std::fs::read_dir(parent) else { continue };
            out.extend(
                entries
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().to_lowercase().starts_with(APP_ID_PREFIX))
                    .map(|e| e.path()),
            );
        }
        if let Some(home) = &self.home {
            if let Ok(entries) = std::fs::read_dir(home) {
                out.extend(
                    entries
                        .flatten()
                        .filter(|e| {
                            let n = e.file_name().to_string_lossy().to_lowercase();
                            SECRET_HOME_FILE_PREFIXES.iter().any(|pre| n.starts_with(pre))
                        })
                        .map(|e| e.path()),
                );
            }
        }
        out
    }

    /// Resolve `raw` (symlinks, `..`, relative to the process cwd) and refuse
    /// a credential store. Returns the canonical path: open THAT, not `raw`,
    /// so a link swapped in after the check is not followed.
    pub fn check(&self, raw: &str) -> Result<PathBuf, String> {
        let canonical = Path::new(raw).canonicalize().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("not found: {raw}"),
            std::io::ErrorKind::PermissionDenied => format!("permission denied: {raw}"),
            _ => format!("{raw}: {e}"),
        })?;
        if self.denies(&canonical) {
            // `permission denied` maps to a 403 in the remote file proxy.
            return Err(format!("permission denied: {raw} (not readable from a remote desktop)"));
        }
        Ok(canonical)
    }
}

/// The path as given and its canonical form (when it exists and differs), so a
/// symlinked HOME or store is matched either way.
fn both_forms(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if let Ok(c) = path.canonicalize() {
        if c != path {
            out.push(c);
        }
    }
    out
}

/// `base` joined with a `/`-separated `rel`, one component at a time: under a
/// Windows `\\?\` path (what `canonicalize` returns there) `/` is no separator.
fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |p, c| p.join(c))
}

fn canonical_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Normal components, lower-cased (`/`, `.` and prefixes dropped).
fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            Component::ParentDir => Some("..".to_string()),
            _ => None,
        })
        .collect()
}

fn is_under(path: &Path, root: &Path) -> bool {
    let (p, r) = (parts(path), parts(root));
    p.len() >= r.len() && p[..r.len()] == r[..]
}

fn same_path(a: &Path, b: &Path) -> bool {
    parts(a) == parts(b)
}

/// The first component of `path` below `root`, if `path` is under it.
fn child_under(path: &Path, root: &Path) -> Option<String> {
    let (p, r) = (parts(path), parts(root));
    (p.len() > r.len() && p[..r.len()] == r[..]).then(|| p[r.len()].clone())
}


#[cfg(test)]
mod tests;
