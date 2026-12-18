//! One-time removal of the file store Rewind used to keep.
//!
//! Rewind once copied the workspace into `<data root>/snapshots` before every
//! turn. It now takes back the conversation only, so nothing reads that store:
//! it goes at startup, off the startup path. Removal goes through
//! `storage_cleanup::fs_safe::remove_under`, so only that folder is removed and
//! a symlink loses the link, never its target. Older data dirs (other app ids)
//! are not touched.

use std::path::{Path, PathBuf};

use crate::storage_cleanup::fs_safe;

const STORE: &str = "snapshots";

/// Remove `<data_root>/snapshots`. `None` when there is nothing to remove,
/// else the bytes and files freed (a link frees nothing).
fn remove(data_root: &Path) -> Result<Option<(u64, u64)>, String> {
    let store = data_root.join(STORE);
    let meta = match std::fs::symlink_metadata(&store) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    // `size_of` would walk into a linked root: a link is not ours to measure.
    let freed = if meta.is_dir() { fs_safe::size_of(&store) } else { (0, 0) };
    fs_safe::remove_under(data_root, &store)?;
    Ok(Some(freed))
}

/// [`remove`] in the background; a failure is logged, the app keeps working.
pub fn remove_in_background(data_root: PathBuf) {
    tauri::async_runtime::spawn_blocking(move || match remove(&data_root) {
        Ok(None) => {}
        Ok(Some((bytes, files))) => tracing::info!(event = "snapshot_store_removed", bytes, files),
        Err(e) => tracing::warn!(event = "snapshot_store_remove_failed", error = %e),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage_cleanup::fs_safe::tests::temp_dir;
    use std::fs;

    #[test]
    fn removes_the_store_and_reports_its_size() {
        let root = temp_dir("old-store");
        fs::create_dir_all(root.join("snapshots/blobs/aa")).unwrap();
        fs::create_dir_all(root.join("snapshots/blobs/c0")).unwrap();
        fs::write(root.join("snapshots/blobs/aa/aa01"), "abcd").unwrap();
        fs::write(root.join("snapshots/blobs/c0/c001"), "xy").unwrap();
        fs::write(root.join("data.db"), "db").unwrap();

        assert_eq!(remove(&root), Ok(Some((6, 2))));
        assert!(!root.join("snapshots").exists());
        assert_eq!(fs::read(root.join("data.db")).unwrap(), b"db", "a sibling stays");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn no_store_is_nothing_to_do() {
        let root = temp_dir("old-store-none");
        assert_eq!(remove(&root), Ok(None));
        assert_eq!(remove(&root), Ok(None));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_store_loses_only_the_link() {
        let (root, target) = (temp_dir("old-store-link"), temp_dir("old-store-target"));
        fs::write(target.join("keep.txt"), "keep me").unwrap();
        std::os::unix::fs::symlink(&target, root.join("snapshots")).unwrap();

        assert_eq!(remove(&root), Ok(Some((0, 0))));
        assert!(fs::symlink_metadata(root.join("snapshots")).is_err(), "the link is gone");
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep me", "the target is untouched");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&target);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_store_is_removed_not_followed() {
        let (root, outside) = (temp_dir("old-store-inner-link"), temp_dir("old-store-outside"));
        fs::write(outside.join("keep.txt"), "keep me").unwrap();
        fs::create_dir_all(root.join("snapshots/blobs")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("snapshots/blobs/out")).unwrap();

        assert!(remove(&root).unwrap().is_some());
        assert!(fs::symlink_metadata(root.join("snapshots")).is_err(), "the store is gone");
        assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep me", "the linked folder is untouched");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn an_error_is_returned_not_raised() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("old-store-locked");
        fs::create_dir_all(root.join("snapshots/blobs")).unwrap();
        fs::write(root.join("snapshots/blobs/b1"), "b").unwrap();
        // A folder whose entries cannot be removed: `remove_dir_all` fails.
        fs::set_permissions(root.join("snapshots/blobs"), fs::Permissions::from_mode(0o500)).unwrap();

        let got = remove(&root);
        fs::set_permissions(root.join("snapshots/blobs"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(got.is_err(), "{got:?}");
        let _ = fs::remove_dir_all(&root);
    }
}
