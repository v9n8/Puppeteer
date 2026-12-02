//! Who uses which Rewind snapshot blob: a session's share is the blobs only
//! its own snapshots need, and the blobs no snapshot needs belong to nobody.
//! Each distinct manifest is read once, through the snapshot module's own planner.

use crate::runs::snapshots::{plan_cleanup, stored_blobs};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(super) struct SnapshotUse {
    store: PathBuf,
    /// Every stored blob: sha → (path, bytes).
    blobs: HashMap<String, (PathBuf, u64)>,
    /// (run id, manifest sha) of every `ok` snapshot. Many turns share a manifest.
    snapshots: Vec<(String, String)>,
    /// The blobs each distinct manifest needs (itself included), read once and
    /// only when asked: a manifest lists every file of its workspace.
    uses: OnceCell<HashMap<String, HashSet<String>>>,
}

impl SnapshotUse {
    /// `snapshots`: (run id, manifest sha) of every `ok` snapshot.
    pub(super) fn read(store: &Path, snapshots: Vec<(String, String)>) -> Self {
        Self { store: store.to_path_buf(), blobs: stored_blobs(store), snapshots, uses: OnceCell::new() }
    }

    fn uses(&self) -> &HashMap<String, HashSet<String>> {
        self.uses.get_or_init(|| {
            let distinct: HashSet<&String> = self.snapshots.iter().map(|(_, sha)| sha).collect();
            distinct
                .into_iter()
                .map(|sha| (sha.clone(), plan_cleanup(&self.store, std::slice::from_ref(sha), &self.blobs, u64::MAX).1))
                .collect()
        })
    }

    /// Bytes and files the snapshots of the runs `going` picks need and no
    /// other snapshot does: what purging those runs frees at the next sweep.
    pub(super) fn share(&self, going: impl Fn(&str) -> bool) -> (u64, u64) {
        let (mut inside, mut outside): (HashSet<&str>, HashSet<&str>) = Default::default();
        for (run, sha) in &self.snapshots {
            let side = if going(run) { &mut inside } else { &mut outside };
            side.insert(sha);
        }
        if inside.is_empty() {
            return (0, 0);
        }
        let blobs_of = |manifests: &HashSet<&str>| -> HashSet<&str> {
            manifests.iter().filter_map(|sha| self.uses().get(*sha)).flat_map(|uses| uses.iter().map(String::as_str)).collect()
        };
        let (inside, outside) = (blobs_of(&inside), blobs_of(&outside));
        inside
            .difference(&outside)
            .filter_map(|sha| self.blobs.get(*sha))
            .fold((0, 0), |(bytes, files), (_, len)| (bytes + len, files + 1))
    }

    /// Blobs no `ok` snapshot needs: (path, bytes).
    pub(super) fn unused(&self) -> Vec<(&Path, u64)> {
        let needed: HashSet<&str> = self.uses().values().flat_map(|uses| uses.iter().map(String::as_str)).collect();
        self.blobs.iter().filter(|(sha, _)| !needed.contains(sha.as_str())).map(|(_, (path, len))| (path.as_path(), *len)).collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::storage_cleanup::fs_safe::tests::temp_dir;

    /// A blob as `runs::snapshots` stores it.
    pub(in crate::storage_cleanup::breakdown) fn put(store: &Path, sha: &str, body: &[u8]) {
        let path = store.join("blobs").join(&sha[..2]).join(sha);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    /// A manifest naming `contents`, each stored as a 4-byte blob.
    pub(in crate::storage_cleanup::breakdown) fn manifest(store: &Path, sha: &str, contents: &[&str]) {
        let files: Vec<String> = contents
            .iter()
            .map(|c| {
                put(store, c, b"file");
                format!(r#"{{"path":"{c}.txt","sha":"{c}","size":4}}"#)
            })
            .collect();
        put(store, sha, format!(r#"{{"files":[{}],"unmanaged":[]}}"#, files.join(",")).as_bytes());
    }

    #[test]
    fn a_blob_shared_with_another_run_is_not_in_the_share_and_an_unneeded_one_is_unused() {
        let store = temp_dir("breakdown-snapshots");
        manifest(&store, "aa01", &["c001", "c002"]);
        manifest(&store, "bb01", &["c002"]);
        put(&store, "dd01", b"lost");
        let used = SnapshotUse::read(&store, vec![("r1".into(), "aa01".into()), ("r2".into(), "bb01".into()), ("r2".into(), "bb01".into())]);
        let manifest_a = std::fs::metadata(store.join("blobs/aa/aa01")).unwrap().len();
        assert_eq!(used.share(|run| run == "r1"), (manifest_a + 4, 2), "its manifest and c001; c002 is r2's too");
        assert_eq!(used.share(|run| run == "r1" || run == "r2").1, 4, "both manifests and both contents");
        assert_eq!(used.share(|_| false), (0, 0));
        let unused: Vec<_> = used.unused().into_iter().map(|(p, len)| (p.file_name().unwrap().to_string_lossy().into_owned(), len)).collect();
        assert_eq!(unused, [("dd01".to_string(), 4)]);
        std::fs::remove_dir_all(&store).unwrap();
    }
}
