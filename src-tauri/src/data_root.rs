//! Where Puppeteer keeps its own data: the one place that decides the data root.
//!
//! [`init`] resolves it once at startup and [`set`] stores it; every other path to the app's
//! data starts from [`root_dir`] (or [`get`]). Today the root is Tauri's app data dir of the
//! running build, unchanged, so every path the app reads or writes stays byte-identical.
//!
//! Tests never call [`set`] or [`init`]: they build a [`DataRoot`] on a temp dir and install it
//! for the current thread with `test_support::ScopedRoot`.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRoot {
    root: PathBuf,
    legacy_app_data: PathBuf,
}

impl DataRoot {
    /// The root is this build's Tauri app data dir itself.
    pub fn legacy(app_data: PathBuf) -> Self {
        Self { root: app_data.clone(), legacy_app_data: app_data }
    }

    /// The active root: every path to the app's own data starts here.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// This build's Tauri app data dir, whatever the active root is.
    // Nothing outside the tests reads it until the root can differ from the app data dir.
    #[allow(dead_code)]
    pub fn legacy_app_data(&self) -> &Path {
        &self.legacy_app_data
    }

    /// Before [`init`]: a throwaway temp path, so a stray read never lands in a real folder.
    fn unset() -> Self {
        Self::legacy(std::env::temp_dir().join("puppeteer-data-root-unset"))
    }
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

/// Resolve and store the data root; returns the root directory. The only place that asks Tauri
/// for the app data dir.
pub fn init<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    set(DataRoot::legacy(app_data));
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
