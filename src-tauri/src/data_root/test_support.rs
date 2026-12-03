//! Test-only roots: a thread-local override of the data root, and temp dirs to put it in.

use super::DataRoot;
use std::cell::RefCell;
use std::path::PathBuf;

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
