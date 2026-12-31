//! Folders left in the app data dir by removed features, deleted once at startup.

use std::path::Path;

/// Dirs of removed features: web page captures, and the Threads module's
/// downloads and avatar cache (their tables are dropped by a migration).
const LEGACY_DIRS: &[&str] = &["web-pages", "slack-threads", "slack-cache"];

/// Remove the [`LEGACY_DIRS`] under `root`, the active data root only. A dir,
/// or a link of that name (dangling or not; only the link goes, never its
/// target), is removed; a plain file of that name is someone else's and stays.
/// An error is logged and the next dir is still tried: startup never fails here.
pub fn remove_legacy_dirs(root: &Path) {
    for name in LEGACY_DIRS {
        let dir = root.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&dir) else { continue };
        if !meta.is_dir() && !meta.file_type().is_symlink() {
            continue;
        }
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => tracing::info!(event = "legacy_dir_removed", dir = name),
            Err(e) => tracing::warn!(event = "legacy_dir_remove_failed", path = %dir.display(), error = %e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "puppeteer-legacy-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Whether `p` itself is there; `exists()` follows a link and would miss a dangling one.
    fn present(p: &Path) -> bool {
        std::fs::symlink_metadata(p).is_ok()
    }

    #[test]
    fn legacy_dirs_are_removed_and_other_dirs_kept() {
        let root = temp_root("dirs");
        std::fs::create_dir_all(root.join("web-pages/w1/files")).unwrap();
        std::fs::write(root.join("web-pages/w1/files/a.png"), b"x").unwrap();
        std::fs::create_dir_all(root.join("slack-threads/s1/files")).unwrap();
        std::fs::write(root.join("slack-threads/s1/files/b.png"), b"y").unwrap();
        std::fs::create_dir_all(root.join("slack-cache")).unwrap();
        std::fs::write(root.join("slack-cache/a.png"), b"z").unwrap();
        std::fs::create_dir_all(root.join("worktrees/x")).unwrap();
        std::fs::create_dir_all(root.join("logs")).unwrap();
        remove_legacy_dirs(&root);
        for gone in ["web-pages", "slack-threads", "slack-cache"] {
            assert!(!present(&root.join(gone)), "{gone}");
        }
        assert!(root.join("worktrees/x").is_dir());
        assert!(root.join("logs").is_dir());
        // Missing dirs are a no-op.
        remove_legacy_dirs(&root);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_web_pages_file_is_left_alone() {
        let root = temp_root("file");
        std::fs::write(root.join("web-pages"), b"x").unwrap();
        // The feature only ever wrote a dir there: a file of that name is someone else's.
        remove_legacy_dirs(&root);
        assert!(root.join("web-pages").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_given_root_is_cleaned() {
        // The active root, and e.g. the legacy app data dir left beside a Home root.
        let active = temp_root("active");
        let other = temp_root("other");
        for root in [&active, &other] {
            std::fs::create_dir_all(root.join("slack-threads/s1")).unwrap();
        }
        remove_legacy_dirs(&active);
        assert!(!present(&active.join("slack-threads")));
        assert!(other.join("slack-threads/s1").is_dir());
        let _ = std::fs::remove_dir_all(&active);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_dir_goes_without_its_target() {
        let root = temp_root("link");
        let outside = temp_root("link-target");
        std::fs::write(outside.join("keep.txt"), b"k").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("slack-threads")).unwrap();
        // A dangling link is removed too.
        std::os::unix::fs::symlink(root.join("missing"), root.join("slack-cache")).unwrap();
        remove_legacy_dirs(&root);
        assert!(!present(&root.join("slack-threads")));
        assert!(!present(&root.join("slack-cache")));
        assert!(outside.join("keep.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn a_dir_that_cannot_be_removed_does_not_stop_the_others() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("locked");
        let locked = root.join("slack-threads/locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("f"), b"f").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        std::fs::create_dir_all(root.join("slack-cache")).unwrap();
        let (lines, _guard) = crate::log_capture::at(tracing::Level::WARN).with_second_dispatcher().start();
        // Returns instead of failing; as root the chmod does not block and the dir goes too.
        remove_legacy_dirs(&root);
        assert!(!present(&root.join("slack-cache")), "the dir after it is still removed");
        if present(&locked) {
            let text = lines.text();
            assert!(text.contains("legacy_dir_remove_failed") && text.contains("slack-threads"), "{text}");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        } else {
            eprintln!("chmod blocked nothing (running as root?): the failure log is not checked");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
