//! Pick the sidecar entry script (`<rel_dir>/index.mjs`) among its candidates.
//!
//! Debug builds prefer the repo's `<rel_dir>/` over the bundled copy in
//! `target/debug/`. Every build-script run re-copies the bundled resources in
//! place (`fs::copy`, same inode), and the SDK runs the `claude` binary from the
//! `node_modules/` beside the script. On 2026-11-30 (macOS) that copy overwrote
//! the binary of a running session, and the kernel killed it (SIGKILL, Code
//! Signature Invalid). Linux (`ETXTBSY`) and Windows (os error 32) would fail
//! the build instead (suspected, not reproduced).

use std::path::{Path, PathBuf};

/// Resolution order: `override_path` setting → `env_path` → (when
/// `prefer_repo`) `repo_dir` if it holds `index.mjs` and `node_modules/` →
/// `bundled` → `repo_dir/index.mjs`. `bundled` is passed only when it exists.
pub fn pick_sidecar_script(
    override_path: &str,
    env_path: Option<PathBuf>,
    bundled: Option<PathBuf>,
    repo_dir: &Path,
    prefer_repo: bool,
) -> PathBuf {
    if !override_path.trim().is_empty() {
        return PathBuf::from(override_path.trim());
    }
    if let Some(p) = env_path {
        return p;
    }
    let repo_script = repo_dir.join("index.mjs");
    // Without node_modules/ the repo copy cannot start; the bundled one may.
    if prefer_repo && repo_script.is_file() && repo_dir.join("node_modules").is_dir() {
        return repo_script;
    }
    bundled.unwrap_or(repo_script)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `<tmp>/repo/sidecar/` and `<tmp>/bundled/sidecar/`, each with an `index.mjs`.
    fn layout(repo_node_modules: bool) -> (PathBuf, PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("puppeteer-sidecar-path-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo").join("sidecar");
        let bundled = root.join("bundled").join("sidecar");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::write(repo.join("index.mjs"), "").unwrap();
        std::fs::write(bundled.join("index.mjs"), "").unwrap();
        if repo_node_modules {
            std::fs::create_dir_all(repo.join("node_modules")).unwrap();
        }
        (root, repo, bundled.join("index.mjs"))
    }

    #[test]
    fn the_override_setting_wins_over_everything() {
        let (root, repo, bundled) = layout(true);
        let own = root.join("own").join("index.mjs");
        let picked = pick_sidecar_script(
            &format!("  {}  ", own.display()),
            Some(root.join("env.mjs")),
            Some(bundled),
            &repo,
            true,
        );
        assert_eq!(picked, own);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_env_path_wins_over_repo_and_bundled() {
        let (root, repo, bundled) = layout(true);
        let env = root.join("env").join("index.mjs");
        assert_eq!(
            pick_sidecar_script(" ", Some(env.clone()), Some(bundled), &repo, true),
            env
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_prefers_the_repo_copy_over_the_bundled_one() {
        let (root, repo, bundled) = layout(true);
        assert_eq!(
            pick_sidecar_script("", None, Some(bundled), &repo, true),
            repo.join("index.mjs")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_uses_the_bundled_copy_when_the_repo_lacks_node_modules() {
        let (root, repo, bundled) = layout(false);
        assert_eq!(
            pick_sidecar_script("", None, Some(bundled.clone()), &repo, true),
            bundled
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn release_keeps_the_bundled_copy() {
        let (root, repo, bundled) = layout(true);
        assert_eq!(
            pick_sidecar_script("", None, Some(bundled.clone()), &repo, false),
            bundled
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
