//! Where Puppeteer keeps its own data: the one place that decides the data root.
//!
//! [`init`] resolves it once at startup and [`set`] stores it; every other path to the app's
//! data starts from [`root_dir`] (or [`get`]). There are two layouts:
//!
//! - **Legacy**: the root is Tauri's app data dir of the running build, so every path the app
//!   reads or writes stays byte-identical to the builds before the home root existed;
//! - **Home**: the root is `~/.puppeteer` (release build) or `~/.puppeteer-dev` (debug build).
//!
//! Home is used when its `.migrated` marker exists, or when the legacy app data holds no
//! `data.db` (a fresh install). In Legacy nothing under the home roots is created, written,
//! read or listed: [`resolve`] only checks that the marker exists.
//!
//! Tests never call [`set`] or [`init`]: they build a [`DataRoot`] on a temp dir and install it
//! for the current thread with `test_support::ScopedRoot`.

use serde::Serialize;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub mod pin;
#[cfg(test)]
mod pin_tests;
pub mod projects;
pub mod run_env;
pub mod runs;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

/// Which of the two places the app's data lives in (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Legacy,
    Home,
}

/// In the home root: once it exists, the home root is used even beside legacy data.
pub const MARKER: &str = ".migrated";
/// In the home root: the user has seen the notice that a legacy `data.db` still exists beside it.
pub const NOTICE_SEEN: &str = ".legacy-notice-seen";
/// The home root's name under HOME, per build (split like the Keychain item, `secrets.rs`).
pub const RELEASE_ROOT: &str = ".puppeteer";
pub const DEBUG_ROOT: &str = ".puppeteer-dev";
/// Tauri identifiers of the release and the dev build: their app data dirs are the legacy roots.
pub const LEGACY_IDS: [&str; 2] = ["io.github.v9n8.puppeteer", "io.github.v9n8.puppeteer.dev"];
/// In the home root: per-run data, and per-project data (`projects/<slug>/`).
pub const RUNS_DIR: &str = "runs";
pub const PROJECTS_DIR: &str = "projects";
/// Library folders (in an app data dir or a home root) a project links its items to.
pub(crate) const LIBRARY_DIRS: [&str; 4] = ["skills", "rules", "agents", "commands"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRoot {
    root: PathBuf,
    legacy_app_data: PathBuf,
    layout: Layout,
    /// The HOME the layout was resolved in: where both home roots are, whichever is active.
    home: Option<PathBuf>,
}

/// Where the storage screen says run logs and fetched issue / PR files are, per layout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StorageLocations {
    pub runs: String,
    pub tasks: String,
    /// The tasks location as the orphaned-files row names it in its sentence.
    pub tasks_in_text: String,
}

impl DataRoot {
    /// The root is this build's Tauri app data dir itself.
    pub fn legacy(app_data: PathBuf) -> Self {
        Self { root: app_data.clone(), legacy_app_data: app_data, layout: Layout::Legacy, home: None }
    }

    /// The root is the home root `root`; `legacy_app_data` is still this build's app data dir.
    pub fn home(root: PathBuf, legacy_app_data: PathBuf) -> Self {
        Self { root, legacy_app_data, layout: Layout::Home, home: None }
    }

    /// The same root, resolved in `home`.
    pub fn with_home(self, home: Option<PathBuf>) -> Self {
        Self { home, ..self }
    }

    /// The active root: every path to the app's own data starts here.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// This build's Tauri app data dir, whatever the active root is.
    pub fn legacy_app_data(&self) -> &Path {
        &self.legacy_app_data
    }

    /// The root's folders the webview may load media from (`asset:`): Slack downloads and
    /// conductor worktrees. Never the root itself: it holds `data.db` and the accounts.
    pub fn asset_dirs(&self) -> [PathBuf; 3] {
        ["slack-threads", "slack-cache", "worktrees"].map(|d| self.root.join(d))
    }

    /// Both builds' legacy app data dirs (siblings of this build's), active or not: the remote
    /// policy denies them in every layout.
    pub fn legacy_app_data_dirs(&self) -> [PathBuf; 2] {
        let own = self.legacy_app_data();
        let parent = own.parent().unwrap_or(own);
        LEGACY_IDS.map(|id| parent.join(id))
    }

    /// The location hints of the storage screen. Legacy keeps the text of the builds before.
    pub fn storage_locations(&self) -> StorageLocations {
        match self.layout {
            Layout::Legacy => StorageLocations {
                runs: "<project>/.puppeteer/runs".into(),
                tasks: "<project>/.puppeteer/tasks".into(),
                tasks_in_text: ".puppeteer/tasks".into(),
            },
            Layout::Home => {
                let name = self.root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                let tasks = format!("~/{name}/{PROJECTS_DIR}/…/tasks");
                StorageLocations { runs: format!("~/{name}/{RUNS_DIR}"), tasks_in_text: tasks.clone(), tasks }
            }
        }
    }

    /// Before [`init`]: a throwaway temp path, so a stray read never lands in a real folder.
    fn unset() -> Self {
        Self::legacy(std::env::temp_dir().join("puppeteer-data-root-unset"))
    }
}

/// The home root's name for a release (`false`) or debug (`true`) build.
pub fn home_root_name(debug: bool) -> &'static str {
    if debug {
        DEBUG_ROOT
    } else {
        RELEASE_ROOT
    }
}

/// The layout and root for this HOME and this build's legacy app data dir. At most two
/// existence checks (the marker, then the legacy `data.db`); nothing is listed, opened or
/// created. A check that fails keeps Legacy: the marker counts as absent, `data.db` as present.
/// No HOME: Legacy.
pub fn resolve(home: Option<&Path>, legacy_app_data: &Path, debug: bool) -> DataRoot {
    let legacy = || DataRoot::legacy(legacy_app_data.to_path_buf());
    let Some(home) = home else { return legacy() };
    let root = home.join(home_root_name(debug));
    let migrated = root.join(MARKER).try_exists().unwrap_or(false);
    let resolved = if migrated || !legacy_app_data.join("data.db").try_exists().unwrap_or(true) {
        DataRoot::home(root, legacy_app_data.to_path_buf())
    } else {
        legacy()
    };
    resolved.with_home(Some(home.to_path_buf()))
}

/// Home: create the root (0700 on unix) when it is missing; an existing one is left as is.
/// Legacy: nothing (startup creates the app data dir, as before).
pub fn prepare(root: &DataRoot) -> std::io::Result<()> {
    if root.layout != Layout::Home {
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&root.root)
}

/// Whether `path` lies in the skill / rule / agent / command library of either build's home
/// root in this user's HOME, i.e. a link to it was made by Puppeteer. In both layouts: a build
/// still on Legacy repoints links into the other build's home root, as it does for the other
/// build's app data. A `.puppeteer` folder anywhere else is not Puppeteer's.
pub fn in_home_root_library(path: &Path) -> bool {
    let Some(home) = get().home else { return false };
    let canonical = home.canonicalize().ok().filter(|c| *c != home);
    std::iter::once(home).chain(canonical).any(|h| in_home_root_library_under(&h, path))
}

/// [`in_home_root_library`] for a given HOME. `path` may carry the macOS data volume prefix.
pub(crate) fn in_home_root_library_under(home: &Path, path: &Path) -> bool {
    let stripped = crate::remote::guard::strip_data_volume(path);
    let in_library = |p: &Path| {
        [RELEASE_ROOT, DEBUG_ROOT].into_iter().any(|name| {
            p.strip_prefix(home.join(name))
                .ok()
                .and_then(|rest| rest.iter().next())
                .is_some_and(|first| LIBRARY_DIRS.iter().any(|d| first == *d))
        })
    };
    in_library(path) || in_library(&stripped)
}

/// [`root_dir`] was called before [`init`].
#[derive(Debug)]
pub struct Unset;

impl fmt::Display for Unset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("data root not initialised")
    }
}

impl std::error::Error for Unset {}

static CURRENT: OnceLock<DataRoot> = OnceLock::new();

/// Set once at startup; later calls are ignored, so the root never moves while the app runs.
pub fn set(root: DataRoot) {
    set_in(&CURRENT, root);
}

/// The data root, or a throwaway temp one before [`init`].
pub fn get() -> DataRoot {
    current_in(&CURRENT).unwrap_or_else(DataRoot::unset)
}

/// The active root directory. `Err` before [`init`], so nothing is written to a made-up place.
pub fn root_dir() -> Result<PathBuf, Unset> {
    root_dir_in(&CURRENT)
}

/// Resolve, prepare and store the data root; returns the root directory. The only place that
/// asks Tauri for the app data dir.
pub fn init<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    let legacy = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let home = crate::home::home_dir();
    let root = resolve(home.as_deref(), &legacy, cfg!(debug_assertions));
    prepare(&root).map_err(|e| format!("{}: {e}", root.root().display()))?;
    // Never fails startup: a marker that cannot be written is logged by `pin::log_start`.
    pin::remember(pin::pin(&root));
    set(root);
    Ok(get().root().to_path_buf())
}

fn set_in(cell: &OnceLock<DataRoot>, root: DataRoot) {
    let _ = cell.set(root);
}

fn get_in(cell: &OnceLock<DataRoot>) -> Option<DataRoot> {
    cell.get().cloned()
}

/// A test's thread-local root first, then `cell`.
fn current_in(cell: &OnceLock<DataRoot>) -> Option<DataRoot> {
    #[cfg(test)]
    if let Some(root) = test_support::scoped() {
        return Some(root);
    }
    get_in(cell)
}

fn root_dir_in(cell: &OnceLock<DataRoot>) -> Result<PathBuf, Unset> {
    current_in(cell).map(|r| r.root).ok_or(Unset)
}
