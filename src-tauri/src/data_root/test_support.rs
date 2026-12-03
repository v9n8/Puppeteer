//! Test-only roots: a thread-local override of the data root, and temp dirs to put it in.

use super::DataRoot;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

thread_local! {
    static SCOPED: RefCell<Option<DataRoot>> = const { RefCell::new(None) };
}

/// The root installed on this thread, if any.
pub(super) fn scoped() -> Option<DataRoot> {
    SCOPED.with(|s| s.borrow().clone())
}

/// Makes `root` this thread's data root until dropped, then restores the previous one (so
/// scopes nest). Thread-local: read the root before handing work to another thread.
pub struct ScopedRoot {
    previous: Option<DataRoot>,
}

impl ScopedRoot {
    pub fn new(root: DataRoot) -> Self {
        Self { previous: SCOPED.with(|s| s.borrow_mut().replace(root)) }
    }
}

impl Drop for ScopedRoot {
    fn drop(&mut self) {
        let previous = self.previous.take();
        SCOPED.with(|s| *s.borrow_mut() = previous);
    }
}

/// A fresh `<temp dir>/puppeteer-<tag>-<uuid>` path (not created). The caller removes it.
pub fn temp_base(tag: &str) -> PathBuf {
    let tmp = std::env::temp_dir();
    // Canonical, as the remote policy compares canonical paths (`/var` → `/private/var` on macOS).
    // Not on Windows: `canonicalize` gives a `\\?\` path, where `/` in a join is no separator.
    let tmp = if cfg!(windows) { tmp } else { tmp.canonicalize().unwrap() };
    tmp.join(format!("puppeteer-{tag}-{}", uuid::Uuid::new_v4()))
}

/// A [`temp_base`] tree, removed on drop (also when a test fails).
pub struct TempTree(PathBuf);

impl TempTree {
    pub fn new(tag: &str) -> Self {
        Self(temp_base(tag))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every entry under `dir` (itself excluded): relative path, size and mtime, sorted. A missing
/// `dir` gives none. Symlinks are not followed.
pub fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let mut out: Vec<_> = walkdir::WalkDir::new(dir)
        .min_depth(1)
        .into_iter()
        .filter_map(Result::ok)
        .map(|e| {
            // The entry's own record: on Windows a listing carries a lagging copy of a folder's times.
            let meta = std::fs::symlink_metadata(e.path()).ok();
            let rel = e.path().strip_prefix(dir).unwrap().to_path_buf();
            (rel, meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified().ok()))
        })
        .collect();
    out.sort();
    out
}

/// A fake HOME under `base` with both builds' legacy app data dirs, each holding a `data.db`:
/// `(home, release app data, dev app data)`.
pub fn legacy_fixture(base: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let home = base.join("home");
    let support = home.join("Library").join("Application Support");
    let [prod, dev] = super::LEGACY_IDS.map(|id| support.join(id));
    for dir in [&prod, &dev] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("data.db"), b"db").unwrap();
    }
    (home, prod, dev)
}
