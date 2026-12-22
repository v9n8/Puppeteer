//! The Claude CLI that account management (`claude auth login` / `status` /
//! `logout`) runs: the user's install when there is one, else the CLI the Agent
//! SDK ships beside the bundled sidecar. Runs use the SDK's copy and only need
//! an installed binary when the user supplies one (`sdk_override`).

use super::{
    bin_locations::{current_os, path_exts_here, Os},
    codex_bin::{find_on_path_with, is_executable},
    sidecar::augmented_path,
    sidecar_path::{dev_env_path, pick_sidecar_script},
};
use std::{ffi::OsStr, path::{Path, PathBuf}, sync::OnceLock};

const NOT_INSTALLED: &str = "claude_cli_missing: Claude Code CLI was not found on PATH or in ~/.local/bin. Install it using https://code.claude.com/docs/en/setup, then try again.";
const BAD_OVERRIDE: &str = "claude_cli_override_missing: The configured Claude CLI could not be found or run. Check the Claude binary path in Settings → Engines & accounts, then try again.";

fn custom(setting: &str) -> Option<&str> {
    let setting = setting.trim();
    (!setting.is_empty() && setting != "claude").then_some(setting)
}

static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Set once at startup to the app's resource dir, which holds the bundled `sidecar/`.
pub fn set_resource_dir(dir: PathBuf) {
    let _ = RESOURCE_DIR.set(dir);
}

pub(crate) fn resolve_cli(setting: &str, sidecar_override: &str) -> Result<PathBuf, String> {
    let native_dir = crate::home::home_dir().map(|home| Path::new(&home).join(".local/bin"));
    let bundled = bundled_cli(sidecar_override);
    resolve_in(setting, augmented_path().as_deref(), &path_exts_here(), native_dir.as_deref(), bundled.as_deref())
}

/// The SDK's CLI beside the Claude sidecar script, picked like
/// `sidecar::resolve_sidecar_script` does: a debug build prefers the repo's
/// copy, so login never runs a binary the next build re-copies in `target/debug`.
fn bundled_cli(sidecar_override: &str) -> Option<PathBuf> {
    let bundled = RESOURCE_DIR.get().map(|r| r.join("sidecar").join("index.mjs")).filter(|p| p.exists());
    let script = pick_sidecar_script(
        sidecar_override,
        dev_env_path("PUPPETEER_SIDECAR_PATH"),
        bundled,
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("sidecar"),
        cfg!(debug_assertions),
    );
    bundled_cli_in(script.parent()?, current_os(), std::env::consts::ARCH)
}

/// Where the SDK's per-platform package keeps its CLI, in lookup order. Linux
/// tries glibc first: release builds drop the musl package, a dev install may
/// hold only that one. `arch` is a Rust `ARCH` value.
fn bundled_cli_candidates(sidecar_dir: &Path, os: Os, arch: &str) -> Vec<PathBuf> {
    let arch = match arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Vec::new(),
    };
    let (platform, file, libcs): (_, _, &[&str]) = match os {
        Os::Mac => ("darwin", "claude", &[""]),
        Os::Windows => ("win32", "claude.exe", &[""]),
        Os::Linux => ("linux", "claude", &["", "-musl"]),
    };
    let scope = sidecar_dir.join("node_modules").join("@anthropic-ai");
    libcs.iter().map(|libc| scope.join(format!("claude-agent-sdk-{platform}-{arch}{libc}")).join(file)).collect()
}

fn bundled_cli_in(sidecar_dir: &Path, os: Os, arch: &str) -> Option<PathBuf> {
    bundled_cli_candidates(sidecar_dir, os, arch).into_iter().find(|p| is_executable(p))
}

fn resolve_in(
    setting: &str,
    path: Option<&OsStr>,
    exts: &[String],
    native_dir: Option<&Path>,
    bundled: Option<&Path>,
) -> Result<PathBuf, String> {
    let name = custom(setting).unwrap_or("claude");
    let given = Path::new(name);
    if given.is_absolute() || given.components().count() > 1 {
        return is_executable(given).then(|| given.to_path_buf()).ok_or_else(|| BAD_OVERRIDE.to_string());
    }
    path.and_then(|p| find_on_path_with(name, p, exts))
        .or_else(|| {
            let dir = native_dir.filter(|_| name == "claude")?;
            find_on_path_with(name, dir.as_os_str(), exts)
        })
        .or_else(|| bundled.filter(|_| name == "claude").map(Path::to_path_buf))
        .ok_or_else(|| if name == "claude" { NOT_INSTALLED } else { BAD_OVERRIDE }.to_string())
}

pub(crate) fn sdk_override(setting: &str, cwd: &Path) -> Result<Option<PathBuf>, String> {
    let Some(setting) = custom(setting) else { return Ok(None) };
    let path = cwd.join(setting);
    is_executable(&path).then_some(Some(path)).ok_or_else(|| BAD_OVERRIDE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::bin_locations::{path_exts, Os};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer_claude_bin_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn executable(path: &Path) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "@echo off").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_path_buf()
    }

    fn sdk_cli(sidecar: &Path, package: &str, file: &str) -> PathBuf {
        sidecar.join("node_modules").join("@anthropic-ai").join(package).join(file)
    }

    #[test]
    fn missing_cli_is_reported_before_spawn_and_the_sdk_can_use_its_bundled_cli() {
        let dir = scratch("missing");
        let exts = path_exts_here();
        assert_eq!(resolve_in("claude", None, &exts, Some(&dir), None).unwrap_err(), NOT_INSTALLED);
        let missing = dir.join("claude");
        assert_eq!(resolve_in(missing.to_str().unwrap(), None, &exts, None, None).unwrap_err(), BAD_OVERRIDE);
        assert_eq!(sdk_override("claude", &dir).unwrap(), None);
        assert_eq!(sdk_override("./claude", &dir).unwrap_err(), BAD_OVERRIDE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_a_new_install_and_prefers_a_binary_on_path() {
        let dir = scratch("installed");
        let bin = executable(&dir.join("claude.cmd"));
        let exts = path_exts(Os::Windows, None);
        assert_eq!(resolve_in("claude", None, &exts, Some(&dir), None).unwrap(), bin);
        assert_eq!(resolve_in("", Some(dir.as_os_str()), &exts, None, None).unwrap(), bin);
        assert_eq!(sdk_override("claude.cmd", &dir).unwrap(), Some(bin));
        assert!(resolve_in("claude", Some(OsStr::new(".")), &exts, None, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_path_and_local_bin_fall_back_to_the_bundled_cli() {
        let dir = scratch("bundled_fallback");
        let local_bin = dir.join("local-bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        let bundled = executable(&dir.join("bundled").join("claude"));
        let exts = path_exts_here();
        assert_eq!(resolve_in("claude", None, &exts, Some(&local_bin), Some(&bundled)).unwrap(), bundled);
        assert_eq!(resolve_in(" ", Some(OsStr::new("")), &exts, None, Some(&bundled)).unwrap(), bundled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cli_on_path_or_in_local_bin_beats_the_bundled_one() {
        let dir = scratch("path_wins");
        let installed = executable(&dir.join("installed").join("claude.cmd"));
        let bundled = executable(&dir.join("bundled").join("claude"));
        let exts = path_exts(Os::Windows, None);
        let on_path = installed.parent().unwrap();
        assert_eq!(resolve_in("claude", Some(on_path.as_os_str()), &exts, None, Some(&bundled)).unwrap(), installed);
        assert_eq!(resolve_in("", None, &exts, Some(on_path), Some(&bundled)).unwrap(), installed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_custom_path_never_falls_back_to_the_bundled_cli() {
        let dir = scratch("custom_no_fallback");
        let bundled = executable(&dir.join("bundled").join("claude"));
        let exts = path_exts_here();
        let missing = dir.join("own").join("claude");
        assert_eq!(resolve_in(missing.to_str().unwrap(), None, &exts, None, Some(&bundled)).unwrap_err(), BAD_OVERRIDE);
        assert_eq!(resolve_in("claude-beta", None, &exts, Some(&dir), Some(&bundled)).unwrap_err(), BAD_OVERRIDE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_package_follows_platform_and_arch() {
        let sidecar = Path::new("res").join("sidecar");
        let cli = |package: &str, file: &str| sdk_cli(&sidecar, package, file);
        assert_eq!(bundled_cli_candidates(&sidecar, Os::Mac, "aarch64"), [cli("claude-agent-sdk-darwin-arm64", "claude")]);
        assert_eq!(bundled_cli_candidates(&sidecar, Os::Mac, "x86_64"), [cli("claude-agent-sdk-darwin-x64", "claude")]);
        assert_eq!(bundled_cli_candidates(&sidecar, Os::Windows, "x86_64"), [cli("claude-agent-sdk-win32-x64", "claude.exe")]);
        assert_eq!(bundled_cli_candidates(&sidecar, Os::Windows, "aarch64"), [cli("claude-agent-sdk-win32-arm64", "claude.exe")]);
        assert_eq!(
            bundled_cli_candidates(&sidecar, Os::Linux, "x86_64"),
            [cli("claude-agent-sdk-linux-x64", "claude"), cli("claude-agent-sdk-linux-x64-musl", "claude")]
        );
        assert_eq!(
            bundled_cli_candidates(&sidecar, Os::Linux, "aarch64"),
            [cli("claude-agent-sdk-linux-arm64", "claude"), cli("claude-agent-sdk-linux-arm64-musl", "claude")]
        );
        assert!(bundled_cli_candidates(&sidecar, Os::Linux, "riscv64").is_empty());
    }

    #[test]
    fn bundled_cli_prefers_glibc_then_musl_and_skips_missing_files() {
        let sidecar = scratch("bundled_pick");
        assert_eq!(bundled_cli_in(&sidecar, Os::Linux, "x86_64"), None);
        let musl = executable(&sdk_cli(&sidecar, "claude-agent-sdk-linux-x64-musl", "claude"));
        assert_eq!(bundled_cli_in(&sidecar, Os::Linux, "x86_64"), Some(musl));
        let glibc = executable(&sdk_cli(&sidecar, "claude-agent-sdk-linux-x64", "claude"));
        assert_eq!(bundled_cli_in(&sidecar, Os::Linux, "x86_64"), Some(glibc));
        let exe = executable(&sdk_cli(&sidecar, "claude-agent-sdk-win32-x64", "claude.exe"));
        assert_eq!(bundled_cli_in(&sidecar, Os::Windows, "x86_64"), Some(exe));
        assert_eq!(bundled_cli_in(&sidecar, Os::Mac, "x86_64"), None);
        let _ = std::fs::remove_dir_all(&sidecar);
    }
}
