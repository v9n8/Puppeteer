//! Every `.rs` file under a folder of this crate, for tests that check the source text itself.

use std::path::Path;

/// Pushes (name, text) for each `.rs` file under `dir`, recursively. The name is relative to the
/// crate root with `/` on every OS (`src/runs/log_changed.rs`), so suffix and equality checks
/// match on Windows too.
pub(crate) fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let rel = path.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap().to_string_lossy().replace('\\', "/");
            out.push((rel, std::fs::read_to_string(&path).unwrap()));
        }
    }
}
