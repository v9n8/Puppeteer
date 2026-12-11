//! Account management needs the installed Claude CLI. The Agent SDK has its
//! own copy and only needs an installed binary when the user supplies one.

use super::{bin_locations::path_exts_here, codex_bin::{find_on_path_with, is_executable}, sidecar::augmented_path};
use std::{ffi::OsStr, path::{Path, PathBuf}};

const NOT_INSTALLED: &str = "claude_cli_missing: Claude Code CLI was not found on PATH or in ~/.local/bin. Install it using https://code.claude.com/docs/en/setup, then try again.";
const BAD_OVERRIDE: &str = "claude_cli_override_missing: The configured Claude CLI could not be found or run. Check the Claude binary path in Settings → Engines & accounts, then try again.";

fn custom(setting: &str) -> Option<&str> {
    let setting = setting.trim();
    (!setting.is_empty() && setting != "claude").then_some(setting)
}

pub(crate) fn resolve_cli(setting: &str) -> Result<PathBuf, String> {
    let native_dir = crate::home::home_dir().map(|home| Path::new(&home).join(".local/bin"));
    resolve_in(setting, augmented_path().as_deref(), &path_exts_here(), native_dir.as_deref())
}

fn resolve_in(setting: &str, path: Option<&OsStr>, exts: &[String], native_dir: Option<&Path>) -> Result<PathBuf, String> {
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

    #[test]
    fn missing_cli_is_reported_before_spawn_and_the_sdk_can_use_its_bundled_cli() {
        let dir = scratch("missing");
        let exts = path_exts_here();
        assert_eq!(resolve_in("claude", None, &exts, Some(&dir)).unwrap_err(), NOT_INSTALLED);
        let missing = dir.join("claude");
        assert_eq!(resolve_in(missing.to_str().unwrap(), None, &exts, None).unwrap_err(), BAD_OVERRIDE);
        assert_eq!(sdk_override("claude", &dir).unwrap(), None);
        assert_eq!(sdk_override("./claude", &dir).unwrap_err(), BAD_OVERRIDE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_a_new_install_and_prefers_a_binary_on_path() {
        let dir = scratch("installed");
        let bin = dir.join("claude.cmd");
        std::fs::write(&bin, "@echo off").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let exts = path_exts(Os::Windows, None);
        assert_eq!(resolve_in("claude", None, &exts, Some(&dir)).unwrap(), bin);
        assert_eq!(resolve_in("", Some(dir.as_os_str()), &exts, None).unwrap(), bin);
        assert_eq!(sdk_override("claude.cmd", &dir).unwrap(), Some(bin));
        assert!(resolve_in("claude", Some(OsStr::new(".")), &exts, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
