//! Pick the sidecar entry script (`<rel_dir>/index.mjs`) among its candidates.
//!
//! Debug builds prefer the repo's `<rel_dir>/` over the bundled copy in
//! `target/debug/`. Every build-script run re-copies the bundled resources in
//! place (`fs::copy`, same inode), and the SDK runs the `claude` binary from the
//! `node_modules/` beside the script. On 2026-11-30 (macOS) that copy overwrote
//! the binary of a running session, and the kernel killed it (SIGKILL, Code
//! Signature Invalid). Linux (`ETXTBSY`) and Windows (os error 32) would fail
//! the build instead (suspected, not reproduced).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Paths a dev may point at a local checkout (shim dir, sidecar scripts). Only
/// debug builds read them: in a release build anyone who can set the user's
/// session env (`launchctl setenv`, `setx`, `environment.d`) could swap the
/// shim that holds gh / aws / git tokens, or the sidecar itself.
pub fn dev_env_path(name: &str) -> Option<PathBuf> {
    dev_env_path_in(cfg!(debug_assertions), std::env::var_os(name))
}

fn dev_env_path_in(debug: bool, value: Option<OsString>) -> Option<PathBuf> {
    value.filter(|v| debug && !v.is_empty()).map(PathBuf::from)
}

/// Values the sidecars read from their env that decide what the engine runs
/// and how freely: the CLI path, MCP server commands and auto-allowed tools
/// (`sidecar/index.mjs`), the npm Codex script (`sidecar-codex/codex-launch.mjs`),
/// Codex MCP server commands (`mcp-config.mjs`), Codex hook trust (`index.mjs`)
/// and the Codex approval / sandbox overrides (`mode-switch.mjs`). Rust sets the
/// first six on a spawn only when it has a value and never sets the last two,
/// so otherwise the child would inherit the app's own env.
const INHERITED_EXEC_ENV: [&str; 8] = [
    "PUPPETEER_CLAUDE_PATH",
    "PUPPETEER_MCP_SERVERS",
    "PUPPETEER_ALLOWED_TOOLS",
    "PUPPETEER_CODEX_ENTRY",
    "PUPPETEER_CODEX_MCP",
    "PUPPETEER_CODEX_HOOK_STATE",
    "PUPPETEER_CODEX_APPROVAL",
    "PUPPETEER_CODEX_SANDBOX",
];

fn inherited_env_to_drop(debug: bool) -> &'static [&'static str] {
    if debug {
        &[]
    } else {
        &INHERITED_EXEC_ENV
    }
}

/// Release builds drop [`INHERITED_EXEC_ENV`] from the app's env so only values
/// Rust sets reach a sidecar. Call at the start of `run()`, before the Tauri
/// builder spawns any thread: like `webkit_env::apply`, the process has one
/// thread there, so `remove_var` races with no reader.
pub fn drop_inherited_env() {
    for name in inherited_env_to_drop(cfg!(debug_assertions)) {
        std::env::remove_var(name);
    }
}

/// Resolution order: `override_path` setting → `env_path` (debug builds only,
/// see [`dev_env_path`]) → (when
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
    fn release_ignores_a_dev_env_path() {
        assert_eq!(dev_env_path_in(false, Some("/tmp/x".into())), None);
    }

    #[test]
    fn debug_takes_a_dev_env_path() {
        assert_eq!(
            dev_env_path_in(true, Some("/tmp/x".into())),
            Some(PathBuf::from("/tmp/x"))
        );
    }

    #[test]
    fn an_empty_or_unset_dev_env_path_is_ignored() {
        assert_eq!(dev_env_path_in(true, Some(OsString::new())), None);
        assert_eq!(dev_env_path_in(true, None), None);
    }

    #[test]
    fn release_drops_inherited_exec_env_and_debug_keeps_it() {
        assert_eq!(
            inherited_env_to_drop(false),
            [
                "PUPPETEER_CLAUDE_PATH",
                "PUPPETEER_MCP_SERVERS",
                "PUPPETEER_ALLOWED_TOOLS",
                "PUPPETEER_CODEX_ENTRY",
                "PUPPETEER_CODEX_MCP",
                "PUPPETEER_CODEX_HOOK_STATE",
                "PUPPETEER_CODEX_APPROVAL",
                "PUPPETEER_CODEX_SANDBOX",
            ]
        );
        assert!(inherited_env_to_drop(true).is_empty());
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
