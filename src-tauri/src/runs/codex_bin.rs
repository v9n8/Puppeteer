//! Find the `codex` binary and read its version, for every place that runs
//! Codex (session start / resume, translation, model list, usage probe).
//!
//! The `codex_path` setting defaults to a bare `codex`, but a GUI-launched app
//! often has no `codex` on PATH even after `augment_command_path`: Codex.app
//! ships its CLI inside the bundle. So a bare `codex` that PATH can't find is
//! looked up in the usual install locations before giving up: on Windows the
//! npm / nodejs / nvm-windows / Volta folders, on Linux `~/.local/bin`, nvm,
//! Volta (see `bin_locations`).

use crate::runs::bin_locations::{install_dirs_here, path_exts_here, Tool};
use crate::runs::sidecar::augmented_path;
use crate::procs::HideConsole;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Oldest codex-cli Puppeteer supports. Older ones still run, with a warning in
/// the run log. Only the numbers count: `0.133.0-alpha.1` meets it.
const MIN_VERSION: (u64, u64, u64) = (0, 133, 0);
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const NOT_INSTALLED: &str = "codex_cli_missing: Codex CLI was not found on PATH or in the usual install locations. Install it with npm i -g @openai/codex or install Codex.app on macOS. Then try again without restarting Puppeteer.";
const BAD_OVERRIDE: &str = "codex_cli_override_missing: The configured Codex CLI could not be found or run. Check the Codex binary path in Settings → Engines & accounts, then try again.";
const BROKEN_NPM: &str = "codex_npm_incomplete: The Codex npm installation is incomplete. Run npm install -g @openai/codex@latest, then try again without restarting Puppeteer.";

/// A resolved Codex binary and the version it reported (None if `--version`
/// failed or timed out).
#[derive(Debug, Clone)]
pub struct CodexBin {
    pub path: PathBuf,
    pub version: Option<String>,
    /// The JS file an npm `codex.cmd` runs (`codex_shim`); None for a binary
    /// the sidecar can start itself.
    pub entry: Option<PathBuf>,
}

impl CodexBin {
    /// Hand the binary to a Codex sidecar. The path is always set, so the
    /// sidecar never falls back to its own PATH lookup; an npm shim's script
    /// too, which the sidecar runs with node instead of the shim.
    pub fn apply_env(&self, cmd: &mut tokio::process::Command) {
        cmd.env("PUPPETEER_CODEX_PATH", &self.path);
        if let Some(entry) = &self.entry {
            cmd.env("PUPPETEER_CODEX_ENTRY", entry);
        }
        if let Some(v) = &self.version {
            cmd.env("PUPPETEER_CODEX_VERSION", v);
        }
    }

    /// Run-log lines naming the binary and its version, plus a warning when
    /// the version is unknown or below the supported minimum.
    pub fn log_lines(&self) -> String {
        let path = match &self.entry {
            Some(entry) => format!("{} (run as node {})", self.path.display(), entry.display()),
            None => self.path.display().to_string(),
        };
        let (major, minor, patch) = MIN_VERSION;
        match self.version.as_deref() {
            Some(v) => {
                let mut out = format!("[log:info] [codex] codex-cli {v} at {path}\n");
                if !meets_minimum(v) {
                    out.push_str(&format!(
                        "[log:warn] [codex] codex-cli {v} is older than {major}.{minor}.{patch}, the oldest version Puppeteer supports; some features may not work. Update Codex.\n"
                    ));
                }
                out
            }
            None => format!(
                "[log:warn] [codex] could not read the version of {path} (`--version` failed); Puppeteer supports codex-cli {major}.{minor}.{patch} or newer\n"
            ),
        }
    }
}

/// Resolve the binary from the `codex_path` setting and read its version.
pub async fn resolve_codex(setting: &str) -> Result<CodexBin, String> {
    let path = resolve_codex_bin(setting)?;
    let entry = crate::runs::codex_shim::shim_entry(&path).map_err(|_| BROKEN_NPM.to_string())?;
    // For npm, the launcher can stay unchanged while its platform package is
    // reinstalled or removed. Probe it every time so Retry sees that repair.
    let version = if entry.is_some() || is_npm_launcher(&path) {
        probe_version(&path).await?
    } else {
        codex_version(&path).await?
    };
    Ok(CodexBin { path, version, entry })
}

/// The binary the `codex_path` setting points to: a path as given; a bare name
/// on the augmented PATH; for the default `codex`, then the usual install
/// locations (npm's global bin is node's dir, already first on that PATH).
pub(crate) fn resolve_codex_bin(setting: &str) -> Result<PathBuf, String> {
    resolve_in(setting, augmented_path().as_deref(), &install_locations())
}

fn install_locations() -> Vec<PathBuf> {
    let exts = path_exts_here();
    install_dirs_here(Tool::Codex)
        .iter()
        .flat_map(|dir| exts.iter().map(move |ext| dir.join(format!("codex{ext}"))))
        .collect()
}

fn resolve_in(setting: &str, path_var: Option<&OsStr>, fallbacks: &[PathBuf]) -> Result<PathBuf, String> {
    let name = match setting.trim() {
        "" => "codex",
        s => s,
    };
    let given = Path::new(name);
    if given.components().count() > 1 || given.is_absolute() {
        return if is_executable(given) {
            Ok(given.to_path_buf())
        } else {
            Err(BAD_OVERRIDE.to_string())
        };
    }
    if let Some(found) = path_var.and_then(|p| find_on_path(name, p)) {
        return Ok(found);
    }
    if name == "codex" {
        if let Some(found) = fallbacks.iter().find(|p| is_executable(p)) {
            return Ok(found.clone());
        }
    }
    Err(if name == "codex" { NOT_INSTALLED } else { BAD_OVERRIDE }.to_string())
}

/// Windows tries PATHEXT's extensions: npm installs `codex.cmd`, a native
/// install `codex.exe`.
pub(crate) fn find_on_path(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    find_on_path_with(name, path_var, &path_exts_here())
}

/// Absolute entries only: an empty or relative one (`""`, `.`, `bin`) would be
/// read from the working folder, so a cloned repo's binary could run instead.
pub(crate) fn find_on_path_with(name: &str, path_var: &OsStr, exts: &[String]) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| exts.iter().map(|ext| dir.join(format!("{name}{ext}"))).find(|p| is_executable(p)))
}

pub(crate) fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn is_npm_launcher(bin: &Path) -> bool {
    bin.canonicalize().is_ok_and(|path| path.ends_with("@openai/codex/bin/codex.js"))
}

pub(crate) fn npm_install_error(output: &str) -> Option<String> {
    output.lines().any(|line| line.trim_start().starts_with("Error: Missing optional dependency @openai/codex-"))
        .then(|| BROKEN_NPM.to_string())
}

/// `<bin> --version`, read once per binary. Keyed by the file's mtime too, so
/// an update in place (Codex.app updates itself) is read again.
async fn codex_version(bin: &Path) -> Result<Option<String>, String> {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, Option<SystemTime>), Option<String>>>> = OnceLock::new();
    let key = (bin.to_path_buf(), std::fs::metadata(bin).and_then(|m| m.modified()).ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Ok(hit);
    }
    let version = probe_version(bin).await?;
    if let Ok(mut c) = cache.lock() {
        c.insert(key, version.clone());
    }
    Ok(version)
}

async fn probe_version(bin: &Path) -> Result<Option<String>, String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.hide_console();
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // An npm install is a `#!/usr/bin/env node` script: it needs node on PATH.
    crate::runs::sidecar::augment_command_path(&mut cmd);
    let Ok(Ok(out)) = tokio::time::timeout(VERSION_TIMEOUT, cmd.output()).await else {
        return Ok(None);
    };
    if !out.status.success() {
        if let Some(error) = npm_install_error(&String::from_utf8_lossy(&out.stderr)) {
            return Err(error);
        }
        tracing::warn!(event = "codex_version_failed", bin = %bin.display(), status = %out.status);
        return Ok(None);
    }
    Ok(parse_codex_version(&String::from_utf8_lossy(&out.stdout)))
}

/// `codex-cli 0.133.0-alpha.1` → `0.133.0-alpha.1`.
fn parse_codex_version(out: &str) -> Option<String> {
    out.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.'))
        .map(str::to_string)
}

fn meets_minimum(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut nums = core.split('.').map(|n| n.parse::<u64>().ok());
    let mut next = || nums.next().flatten();
    match (next(), next()) {
        (Some(major), Some(minor)) => (major, minor, next().unwrap_or(0)) >= MIN_VERSION,
        // Unparseable: don't warn about a version we can't read.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer_codex_bin_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_bin(dir: &Path, name: &str, script: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    #[test]
    fn bare_codex_prefers_path_then_install_locations() {
        let root = scratch("resolve");
        let on_path = root.join("bin");
        let app = root.join("Codex.app");
        std::fs::create_dir_all(&on_path).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        let installed = fake_bin(&app, "codex", "#!/bin/sh\n");
        let fallbacks = [root.join("missing/codex"), installed.clone()];

        // Not on PATH: the first install location that exists.
        let empty = std::env::join_paths([root.join("nothing")]).unwrap();
        assert_eq!(resolve_in("codex", Some(&empty), &fallbacks).unwrap(), installed);
        assert_eq!(resolve_in("  ", None, &fallbacks).unwrap(), installed);

        // On PATH: PATH wins.
        let listed = fake_bin(&on_path, "codex", "#!/bin/sh\n");
        let path = std::env::join_paths([on_path.clone()]).unwrap();
        assert_eq!(resolve_in("codex", Some(&path), &fallbacks).unwrap(), listed);

        // A path is used as given, never replaced by another install.
        assert_eq!(resolve_in(installed.to_str().unwrap(), Some(&path), &[]).unwrap(), installed);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Removes what a test put under the cwd, even when it panics.
    struct CwdFiles(Vec<PathBuf>);
    impl Drop for CwdFiles {
        fn drop(&mut self) {
            for p in &self.0 {
                let _ = std::fs::remove_file(p);
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }

    #[test]
    fn relative_path_entries_are_ignored() {
        // Real files under the cwd (the crate dir under `cargo test`): a relative
        // entry can only pick a cwd binary when one exists there.
        let name = format!("fop-{}", std::process::id());
        let rel_dir = format!("fop-dir-{}", std::process::id());
        let _cleanup = CwdFiles(vec![PathBuf::from(&name), PathBuf::from(&rel_dir)]);
        fake_bin(Path::new("."), &name, "#!/bin/sh\n");
        std::fs::create_dir_all(&rel_dir).unwrap();
        fake_bin(Path::new(&rel_dir), &name, "#!/bin/sh\n");
        for entry in ["", ".", rel_dir.as_str()] {
            let path = std::env::join_paths([entry]).unwrap();
            assert_eq!(find_on_path(&name, &path), None, "PATH entry {entry:?}");
        }

        let root = scratch("relative");
        let absolute = fake_bin(&root, &name, "#!/bin/sh\n");
        let path = std::env::join_paths([PathBuf::new(), PathBuf::from("."), PathBuf::from(&rel_dir), root.clone()]).unwrap();
        assert_eq!(find_on_path(&name, &path), Some(absolute));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_ext_order_on_disk() {
        let root = scratch("exts");
        fake_bin(&root, "codex", "#!/bin/sh\n");
        let cmd = fake_bin(&root, "codex.cmd", "@echo off\n");
        let path = std::env::join_paths([root.clone()]).unwrap();
        let exts: Vec<String> = [".exe", ".cmd", ""].iter().map(|e| e.to_string()).collect();
        assert_eq!(find_on_path_with("codex", &path, &exts), Some(cmd));
        let exe = fake_bin(&root, "codex.exe", "");
        assert_eq!(find_on_path_with("codex", &path, &exts), Some(exe));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_binary_is_a_clear_error() {
        let root = scratch("missing");
        let path = std::env::join_paths([root.clone()]).unwrap();
        let err = resolve_in("codex", Some(&path), &[root.join("Codex.app/codex")]).unwrap_err();
        assert_eq!(err, NOT_INSTALLED);

        let gone = root.join("gone/codex");
        let err = resolve_in(gone.to_str().unwrap(), Some(&path), &[]).unwrap_err();
        assert_eq!(err, BAD_OVERRIDE);

        // A non-executable file is not a binary; another bare name never uses
        // the Codex install locations.
        std::fs::write(root.join("codex"), "").unwrap();
        #[cfg(unix)]
        assert!(resolve_in("codex", Some(&path), &[]).is_err());
        let other = fake_bin(&root, "codex2", "#!/bin/sh\n");
        assert!(resolve_in("codex-beta", None, &[other]).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_the_cli_version() {
        assert_eq!(parse_codex_version("codex-cli 0.133.0-alpha.1\n").as_deref(), Some("0.133.0-alpha.1"));
        assert_eq!(parse_codex_version("codex-cli 0.165.2").as_deref(), Some("0.165.2"));
        assert_eq!(parse_codex_version("codex-cli\n"), None);
        assert_eq!(parse_codex_version(""), None);
    }

    #[test]
    fn minimum_version_ignores_prerelease() {
        assert!(meets_minimum("0.133.0-alpha.1"));
        assert!(meets_minimum("0.133.0"));
        assert!(meets_minimum("0.165.2"));
        assert!(meets_minimum("1.0.0"));
        assert!(!meets_minimum("0.132.9"));
        assert!(!meets_minimum("0.99.0"));
        assert!(meets_minimum("garbage"));
    }

    #[test]
    fn log_lines_name_the_binary_and_warn_below_minimum() {
        let bin = |v: Option<&str>| CodexBin { path: PathBuf::from("/x/codex"), version: v.map(str::to_string), entry: None };
        assert_eq!(bin(Some("0.133.0-alpha.1")).log_lines(), "[log:info] [codex] codex-cli 0.133.0-alpha.1 at /x/codex\n");
        let old = bin(Some("0.120.0")).log_lines();
        assert!(old.starts_with("[log:info] [codex] codex-cli 0.120.0 at /x/codex\n[log:warn] "), "{old}");
        assert!(bin(None).log_lines().starts_with("[log:warn] [codex] could not read the version of /x/codex"));
    }

    fn sidecar_env(bin: &CodexBin) -> HashMap<String, String> {
        let mut cmd = tokio::process::Command::new("sidecar");
        bin.apply_env(&mut cmd);
        cmd.as_std()
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_string(), v?.to_str()?.to_string())))
            .collect()
    }

    #[test]
    fn an_npm_shim_hands_its_script_to_the_sidecar() {
        let shim = PathBuf::from(r"C:\Users\Jane Doe\AppData\Roaming\npm\codex.cmd");
        let entry = PathBuf::from(r"C:\Users\Jane Doe\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js");
        let npm = CodexBin { path: shim.clone(), version: Some("0.133.0".into()), entry: Some(entry.clone()) };
        let env = sidecar_env(&npm);
        assert_eq!(env.get("PUPPETEER_CODEX_PATH").map(String::as_str), shim.to_str());
        assert_eq!(env.get("PUPPETEER_CODEX_ENTRY").map(String::as_str), entry.to_str());
        let line = npm.log_lines();
        assert!(line.starts_with("[log:info] [codex] codex-cli 0.133.0 at ") && line.contains(&format!("(run as node {})", entry.display())), "{line}");
        let unknown = CodexBin { version: None, ..npm }.log_lines();
        assert!(unknown.contains(&format!("(run as node {})", entry.display())), "{unknown}");

        // A native binary: no entry, as before.
        let native = CodexBin { path: PathBuf::from("/x/codex"), version: None, entry: None };
        let env = sidecar_env(&native);
        assert_eq!(env.get("PUPPETEER_CODEX_PATH").map(String::as_str), Some("/x/codex"));
        assert!(!env.contains_key("PUPPETEER_CODEX_ENTRY") && !native.log_lines().contains("run as node"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn incomplete_npm_install_can_be_retried_after_repair() {
        let root = scratch("npm_repair");
        let pkg = root.join("node_modules/@openai/codex/bin");
        std::fs::create_dir_all(&pkg).unwrap();
        let launcher = fake_bin(&pkg, "codex.js", "#!/bin/sh\nif [ ! -f \"$0.ready\" ]; then echo 'Error: Missing optional dependency @openai/codex-darwin-arm64' >&2; exit 1; fi\necho 'codex-cli 0.133.0'\n");
        let setting = launcher.to_str().unwrap();
        assert_eq!(resolve_codex(setting).await.unwrap_err(), BROKEN_NPM);
        std::fs::write(pkg.join("codex.js.ready"), "").unwrap();
        assert_eq!(resolve_codex(setting).await.unwrap().version.as_deref(), Some("0.133.0"));
        std::fs::remove_file(pkg.join("codex.js.ready")).unwrap();
        assert_eq!(resolve_codex(setting).await.unwrap_err(), BROKEN_NPM);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn version_is_read_from_the_binary() {
        let root = scratch("version");
        let bin = fake_bin(&root, "codex", "#!/bin/sh\necho 'codex-cli 0.133.0-alpha.1'\n");
        assert_eq!(codex_version(&bin).await.unwrap().as_deref(), Some("0.133.0-alpha.1"));
        let failing = fake_bin(&root, "broken", "#!/bin/sh\nexit 3\n");
        assert_eq!(codex_version(&failing).await.unwrap(), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
