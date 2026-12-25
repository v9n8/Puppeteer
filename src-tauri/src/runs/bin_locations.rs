//! Where to look for `codex` and `node` when PATH has neither, and which login
//! shell to ask for the user's PATH, per OS.
//!
//! The rules are pure: the OS and the environment come in as values, so the
//! Windows and Linux orders are pinned by tests on any host. Paths are built as
//! text with the target OS's separator for the same reason (a macOS host would
//! join `C:\…\Roaming` and `npm` with `/`). The `*_here` shims read the process.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// `Linux` stands for Linux and the other Unixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Os {
    Mac,
    Windows,
    Linux,
}

pub(crate) fn os_of(name: &str) -> Os {
    match name {
        "macos" => Os::Mac,
        "windows" => Os::Windows,
        _ => Os::Linux,
    }
}

pub(crate) fn current_os() -> Os {
    os_of(std::env::consts::OS)
}

/// The lists differ on macOS only: Codex.app ships its own CLI there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Codex,
    Node,
}

/// Default PATHEXT, and the extensions `Command::new` can start (npm also
/// writes a `codex.ps1`, which it cannot).
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";
const STARTABLE_EXTS: [&str; 4] = [".com", ".exe", ".bat", ".cmd"];

/// The login shell to probe; None = do not probe. Windows has no login shell
/// that prints a POSIX PATH; Linux often has no zsh.
pub(crate) fn login_shell(os: Os, shell_env: Option<&str>) -> Option<String> {
    let default = match os {
        Os::Windows => return None,
        Os::Mac => "/bin/zsh",
        Os::Linux => "/bin/bash",
    };
    Some(shell_env.filter(|s| !s.is_empty()).unwrap_or(default).to_string())
}

/// The newest of the `~/.nvm/versions/node/*` names by number, not by text
/// (`v10.1.0` beats `v9.0.0`). Names that are not `v?X.Y.Z` are skipped.
pub(crate) fn newest_nvm_version(names: &[String]) -> Option<&str> {
    names
        .iter()
        .filter_map(|n| Some((version_of(n)?, n.as_str())))
        .max_by_key(|(v, _)| *v)
        .map(|(_, n)| n)
}

fn version_of(name: &str) -> Option<(u64, u64, u64)> {
    let mut parts = name.strip_prefix('v').unwrap_or(name).split('.');
    let mut num = || parts.next()?.parse::<u64>().ok();
    let version = (num()?, num()?, num()?);
    parts.next().is_none().then_some(version)
}

/// Install folders searched after PATH, in order. `env` gives a variable; an
/// empty or relative value counts as unset, so nothing resolves against the cwd.
pub(crate) fn install_dirs(
    os: Os,
    tool: Tool,
    env: &dyn Fn(&str) -> Option<String>,
    nvm_versions: &[String],
) -> Vec<String> {
    let var = |name: &str| env(name).filter(|v| is_absolute_text(os, v));
    let join = |base: &str, rest: &[&str]| join_text(os, base, rest);
    let mut out = Vec::new();
    match os {
        Os::Mac => {
            if tool == Tool::Codex {
                out.push("/Applications/Codex.app/Contents/Resources".to_string());
                if let Some(home) = var("HOME") {
                    out.push(join(&home, &["Applications/Codex.app/Contents/Resources"]));
                }
            }
            out.push("/opt/homebrew/bin".to_string());
            out.push("/usr/local/bin".to_string());
        }
        Os::Windows => {
            let local = var("LOCALAPPDATA");
            out.extend(var("APPDATA").map(|d| join(&d, &["npm"])));
            out.extend(local.as_deref().map(|d| join(d, &["Programs", "nodejs"])));
            // nvm-windows points this link at the current version.
            out.extend(var("NVM_SYMLINK").or_else(|| var("ProgramFiles").map(|d| join(&d, &["nodejs"]))));
            out.extend(local.as_deref().map(|d| join(d, &["Volta", "bin"])));
        }
        Os::Linux => {
            if let Some(home) = var("HOME") {
                out.push(join(&home, &[".local", "bin"]));
                if let Some(v) = newest_nvm_version(nvm_versions) {
                    out.push(join(&home, &[".nvm", "versions", "node", v, "bin"]));
                }
                out.push(join(&home, &[".volta", "bin"]));
            }
            out.push("/usr/local/bin".to_string());
        }
    }
    out
}

/// Extensions tried after a bare name, in order. Windows: PATHEXT's startable
/// ones, then `""` (a name given with its extension). Elsewhere just `""`.
pub(crate) fn path_exts(os: Os, pathext: Option<&str>) -> Vec<String> {
    if os != Os::Windows {
        return vec![String::new()];
    }
    let list = pathext.filter(|v| !v.trim().is_empty()).unwrap_or(DEFAULT_PATHEXT);
    let mut out: Vec<String> = Vec::new();
    for ext in list.split(';').map(|e| e.trim().to_ascii_lowercase()) {
        if STARTABLE_EXTS.contains(&ext.as_str()) && !out.contains(&ext) {
            out.push(ext);
        }
    }
    out.push(String::new());
    out
}

pub(crate) fn is_absolute_text(os: Os, path: &str) -> bool {
    if os != Os::Windows {
        return path.starts_with('/');
    }
    let b = path.as_bytes();
    path.starts_with(r"\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
}

fn join_text(os: Os, base: &str, rest: &[&str]) -> String {
    let sep = if os == Os::Windows { '\\' } else { '/' };
    let mut out = base.trim_end_matches(['/', sep]).to_string();
    for part in rest {
        out.push(sep);
        out.push_str(part);
    }
    out
}

/// [`install_dirs`] for this process; reads `~/.nvm/versions/node` on Linux only.
pub(crate) fn install_dirs_here(tool: Tool) -> Vec<PathBuf> {
    let os = current_os();
    let nvm = if os == Os::Linux { nvm_versions_here() } else { Vec::new() };
    install_dirs(os, tool, &|name| std::env::var(name).ok(), &nvm)
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

fn nvm_versions_here() -> Vec<String> {
    let Some(home) = crate::home::home_dir() else {
        return Vec::new();
    };
    std::fs::read_dir(Path::new(&home).join(".nvm/versions/node"))
        .map(|dir| dir.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
        .unwrap_or_default()
}

/// [`path_exts`] for this process.
pub(crate) fn path_exts_here() -> Vec<String> {
    path_exts(current_os(), std::env::var("PATHEXT").ok().as_deref())
}

/// `node` when the login shell did not name one. macOS: the first `dir/node`
/// file. Elsewhere `node` on PATH first (Windows never has a probe node), then
/// the install folders.
pub(crate) fn node_fallback_in(os: Os, path_var: Option<&OsStr>, dirs: &[PathBuf], exts: &[String]) -> Option<PathBuf> {
    if os != Os::Mac {
        if let Some(found) = path_var.and_then(|p| super::codex_bin::find_on_path_with("node", p, exts)) {
            return Some(found);
        }
    }
    dirs.iter()
        .flat_map(|dir| exts.iter().map(move |ext| dir.join(format!("node{ext}"))))
        .find(|p| p.is_file())
}

pub(crate) fn node_fallback() -> Option<PathBuf> {
    let path = super::sidecar::augmented_path();
    node_fallback_in(current_os(), path.as_deref(), &install_dirs_here(Tool::Node), &path_exts_here())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn os_names_map_to_the_three_families() {
        assert_eq!(os_of("macos"), Os::Mac);
        assert_eq!(os_of("windows"), Os::Windows);
        assert_eq!(os_of("linux"), Os::Linux);
        assert_eq!(os_of("freebsd"), Os::Linux);
    }

    #[test]
    fn install_dirs_pin_the_macos_order() {
        let home = [("HOME", "/Users/u")];
        assert_eq!(
            install_dirs(Os::Mac, Tool::Codex, &env_of(&home), &[]),
            [
                "/Applications/Codex.app/Contents/Resources",
                "/Users/u/Applications/Codex.app/Contents/Resources",
                "/opt/homebrew/bin",
                "/usr/local/bin",
            ]
        );
        assert_eq!(
            install_dirs(Os::Mac, Tool::Codex, &env_of(&[]), &[]),
            ["/Applications/Codex.app/Contents/Resources", "/opt/homebrew/bin", "/usr/local/bin"]
        );
        // nvm folders are never read on macOS: the login shell finds that node.
        let nvm = names(&["v20.0.0"]);
        assert_eq!(install_dirs(Os::Mac, Tool::Node, &env_of(&home), &nvm), ["/opt/homebrew/bin", "/usr/local/bin"]);
    }

    #[test]
    fn install_dirs_pin_the_windows_order() {
        let mut vars = vec![
            ("APPDATA", r"C:\Users\u\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
            ("ProgramFiles", r"C:\Program Files"),
        ];
        let expected = [
            r"C:\Users\u\AppData\Roaming\npm",
            r"C:\Users\u\AppData\Local\Programs\nodejs",
            r"C:\Program Files\nodejs",
            r"C:\Users\u\AppData\Local\Volta\bin",
        ];
        assert_eq!(install_dirs(Os::Windows, Tool::Codex, &env_of(&vars), &[]), expected);
        assert_eq!(install_dirs(Os::Windows, Tool::Node, &env_of(&vars), &[]), expected);

        vars.push(("NVM_SYMLINK", r"C:\nvm4w\nodejs"));
        assert_eq!(install_dirs(Os::Windows, Tool::Codex, &env_of(&vars), &[])[2], r"C:\nvm4w\nodejs");

        assert!(install_dirs(Os::Windows, Tool::Codex, &env_of(&[]), &[]).is_empty());
        let relative = [("APPDATA", "relative"), ("LOCALAPPDATA", r"\\server\share\Local")];
        assert_eq!(
            install_dirs(Os::Windows, Tool::Codex, &env_of(&relative), &[]),
            [r"\\server\share\Local\Programs\nodejs", r"\\server\share\Local\Volta\bin"]
        );
    }

    #[test]
    fn install_dirs_pin_the_linux_order() {
        let home = [("HOME", "/home/u")];
        let nvm = names(&["v9.0.0", "v10.1.0", "v10.0.2"]);
        let expected = ["/home/u/.local/bin", "/home/u/.nvm/versions/node/v10.1.0/bin", "/home/u/.volta/bin", "/usr/local/bin"];
        assert_eq!(install_dirs(Os::Linux, Tool::Codex, &env_of(&home), &nvm), expected);
        assert_eq!(install_dirs(Os::Linux, Tool::Node, &env_of(&home), &nvm), expected);
        assert_eq!(
            install_dirs(Os::Linux, Tool::Codex, &env_of(&home), &[]),
            ["/home/u/.local/bin", "/home/u/.volta/bin", "/usr/local/bin"]
        );
        assert_eq!(install_dirs(Os::Linux, Tool::Codex, &env_of(&[]), &nvm), ["/usr/local/bin"]);
        assert_eq!(install_dirs(Os::Linux, Tool::Codex, &env_of(&[("HOME", "")]), &nvm), ["/usr/local/bin"]);
    }

    #[test]
    fn path_exts_follow_pathext_on_windows() {
        assert_eq!(path_exts(Os::Windows, None), [".com", ".exe", ".bat", ".cmd", ""]);
        assert_eq!(path_exts(Os::Windows, Some(".EXE;.PS1;.CMD;.exe")), [".exe", ".cmd", ""]);
        assert_eq!(path_exts(Os::Windows, Some("")), [".com", ".exe", ".bat", ".cmd", ""]);
        assert_eq!(path_exts(Os::Mac, Some(".EXE")), [""]);
        assert_eq!(path_exts(Os::Linux, None), [""]);
    }

    #[test]
    fn nvm_newest_is_by_semver() {
        assert_eq!(newest_nvm_version(&names(&["v9.0.0", "v10.1.0", "v10.0.2"])), Some("v10.1.0"));
        assert_eq!(newest_nvm_version(&names(&["system", "v1.2", ".DS_Store", "v1.2.3.4", "v8.1.0"])), Some("v8.1.0"));
        assert_eq!(newest_nvm_version(&names(&["system", "v1.2"])), None);
        assert_eq!(newest_nvm_version(&[]), None);
    }

    #[test]
    fn login_shell_per_os() {
        assert_eq!(login_shell(Os::Windows, Some("/bin/bash")), None);
        assert_eq!(login_shell(Os::Windows, None), None);
        assert_eq!(login_shell(Os::Linux, Some("/usr/bin/fish")).as_deref(), Some("/usr/bin/fish"));
        assert_eq!(login_shell(Os::Linux, None).as_deref(), Some("/bin/bash"));
        assert_eq!(login_shell(Os::Linux, Some("")).as_deref(), Some("/bin/bash"));
        assert_eq!(login_shell(Os::Mac, None).as_deref(), Some("/bin/zsh"));
        assert_eq!(login_shell(Os::Mac, Some("/bin/bash")).as_deref(), Some("/bin/bash"));
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    #[test]
    fn node_fallback_order() {
        let root = std::env::temp_dir().join(format!("puppeteer_bin_locations_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let on_path = touch(&root.join("path"), "node");
        let installed = touch(&root.join("install"), "node");
        let dirs = [root.join("missing"), root.join("install")];
        let path = std::env::join_paths([root.join("path")]).unwrap();
        let unix = [String::new()];

        // macOS: install folders only, as before; PATH is the probe's business.
        assert_eq!(node_fallback_in(Os::Mac, Some(&path), &dirs, &unix), Some(installed.clone()));
        // Linux: PATH wins over the install folders.
        assert_eq!(node_fallback_in(Os::Linux, Some(&path), &dirs, &unix), Some(on_path));
        assert_eq!(node_fallback_in(Os::Linux, None, &dirs, &unix), Some(installed));
        assert_eq!(node_fallback_in(Os::Linux, None, &dirs[..1], &unix), None);
        // Windows: `node.exe` in an install folder.
        let exe = touch(&root.join("win"), "node.exe");
        let win_exts = path_exts(Os::Windows, None);
        assert_eq!(node_fallback_in(Os::Windows, None, &[root.join("missing"), root.join("win")], &win_exts), Some(exe));
        let _ = std::fs::remove_dir_all(&root);
    }
}
