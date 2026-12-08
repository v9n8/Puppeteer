//! The real binary of a brokered tool, found on a search path the app trusts
//! (`augmented_path()`: node's dir, the login shell's PATH, the app's PATH),
//! never on the request's `PATH`. The shim dir is skipped, so the app never
//! runs a shim. On Windows names follow PATHEXT as cmd does, and a batch file
//! is refused: Rust can only start one through cmd.exe, which re-parses argv,
//! so a crafted argument could run another command with the credentials.
//!
//! Pure core (`search_dirs`, `find`) with the platform as a parameter, so the
//! Windows rules are tested on every OS; [`real_binary`] is the thin fs probe.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum ResolveError {
    NotFound,
    /// The first match is a `.bat` / `.cmd` (Windows).
    BatchRefused,
}

/// Default PATHEXT when the app env has none.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Lexical key of a PATH entry: quotes and trailing separators dropped,
/// case-folded on Windows.
fn dir_key(dir: &str, windows: bool) -> String {
    let d = dir.replace('"', "");
    let d = d.trim_end_matches(|c| c == '/' || (windows && c == '\\'));
    if windows {
        d.replace('/', "\\").to_lowercase()
    } else {
        d.to_string()
    }
}

/// Whether a PATH entry is absolute, by text: Unix `/…`; Windows `X:\`,
/// `X:/` or `\\…`. A relative entry (`.`, `bin`) would resolve against the
/// cwd the request picks, for the tool and for whatever it runs in turn.
fn is_absolute_entry(dir: &str, windows: bool) -> bool {
    if !windows {
        return dir.starts_with('/');
    }
    let b = dir.as_bytes();
    dir.starts_with("\\\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
}

/// Entries of `path_value` (OS separator: `;` on Windows, `:` elsewhere)
/// that are absolute and not `skip` (the shim dir, compared lexically and
/// through `same`, which the caller backs with canonical paths).
pub fn search_dirs(
    path_value: &str,
    skip: Option<&str>,
    windows: bool,
    same: impl Fn(&str, &str) -> bool,
) -> Vec<String> {
    let sep = if windows { ';' } else { ':' };
    let skip_key = skip.map(|s| dir_key(s, windows));
    path_value
        .split(sep)
        .map(|d| if windows { d.replace('"', "") } else { d.to_string() })
        .filter(|d| is_absolute_entry(d, windows))
        .filter(|d| match (skip, &skip_key) {
            (Some(s), Some(k)) => dir_key(d, windows) != *k && !same(d, s),
            _ => true,
        })
        .collect()
}

/// First runnable `tool` in `dirs`. Windows: within each dir, PATHEXT order
/// (`pathext` or the default); the first match that is a batch file is
/// refused rather than skipped, as the shim did.
pub fn find(
    tool: &str,
    dirs: &[String],
    windows: bool,
    pathext: Option<&str>,
    runnable: impl Fn(&Path) -> bool,
) -> Result<PathBuf, ResolveError> {
    find_in(tool, dirs, windows, pathext, runnable, false)
}

fn find_in(
    tool: &str,
    dirs: &[String],
    windows: bool,
    pathext: Option<&str>,
    runnable: impl Fn(&Path) -> bool,
    allow_batch: bool,
) -> Result<PathBuf, ResolveError> {
    let names: Vec<String> = if windows {
        pathext
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(DEFAULT_PATHEXT)
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| format!("{tool}{}", e.to_lowercase()))
            .collect()
    } else {
        vec![tool.to_string()]
    };
    for dir in dirs {
        for name in &names {
            let candidate = if windows {
                PathBuf::from(format!("{}\\{name}", dir.trim_end_matches(['\\', '/'])))
            } else {
                Path::new(dir).join(name)
            };
            if runnable(&candidate) {
                if windows && !allow_batch && is_batch(&candidate) {
                    return Err(ResolveError::BatchRefused);
                }
                return Ok(candidate);
            }
        }
    }
    Err(ResolveError::NotFound)
}

fn is_batch(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .or_else(|| path.to_str().and_then(|s| s.rsplit('.').next()))
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

/// `PATH` for the child and the dirs to search: `path_value` minus the shim dir.
pub fn child_search_dirs(path_value: &str, shim_dir: Option<&Path>) -> Vec<String> {
    let skip = shim_dir.map(|d| d.to_string_lossy().into_owned());
    let canon = |p: &str| std::fs::canonicalize(p).ok();
    search_dirs(path_value, skip.as_deref(), cfg!(windows), |a, b| {
        matches!((canon(a), canon(b)), (Some(x), Some(y)) if x == y)
    })
}

/// The real `tool` on `dirs` of this machine.
pub fn real_binary(tool: &str, dirs: &[String], pathext: Option<&str>) -> Result<PathBuf, ResolveError> {
    find(tool, dirs, cfg!(windows), pathext, |c| is_runnable(c))
}

/// A stdio MCP server's configured command. It is the user's own saved
/// config, never agent-chosen, so a Windows batch file (`npx.cmd`) is fine:
/// absolute → as is; with a path separator → against `cwd`; a bare name → on
/// `dirs` (PATHEXT on Windows).
pub fn command_binary(command: &str, cwd: &Path, dirs: &[String], pathext: Option<&str>) -> Result<PathBuf, ResolveError> {
    command_in(command, cwd, dirs, cfg!(windows), pathext, is_runnable)
}

fn command_in(
    command: &str,
    cwd: &Path,
    dirs: &[String],
    windows: bool,
    pathext: Option<&str>,
    runnable: impl Fn(&Path) -> bool,
) -> Result<PathBuf, ResolveError> {
    let p = Path::new(command);
    let has_sep = command.contains('/') || (windows && command.contains('\\'));
    if command.is_empty() {
        return Err(ResolveError::NotFound);
    }
    if p.is_absolute() || has_sep {
        let full = if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) };
        return if runnable(&full) { Ok(full) } else { Err(ResolveError::NotFound) };
    }
    find_in(command, dirs, windows, pathext, runnable, true)
}

fn is_runnable(candidate: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(candidate) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(files: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |c: &Path| files.contains(&c.to_str().unwrap())
    }

    fn never(_: &str, _: &str) -> bool {
        false
    }

    #[test]
    fn unix_skips_the_shim_dir_and_never_reads_the_request_path() {
        let dirs = search_dirs("/shim:/usr/bin::/opt/bin/", Some("/shim/"), false, never);
        assert_eq!(dirs, vec!["/usr/bin", "/opt/bin/"]);
        let got = find("gh", &dirs, false, None, on(&["/shim/gh", "/opt/bin/gh"]));
        assert_eq!(got, Ok(PathBuf::from("/opt/bin/gh")));
        assert_eq!(find("gh", &dirs, false, None, on(&[])), Err(ResolveError::NotFound));
    }

    #[test]
    fn relative_entries_are_dropped() {
        let dirs = search_dirs(".:bin:./x:../y:/usr/bin:~/bin", None, false, never);
        assert_eq!(dirs, vec!["/usr/bin"]);
        let dirs = search_dirs(r".;bin;.\x;C:relative;\\srv\tools;C:\gh;d:/az", None, true, never);
        assert_eq!(dirs, vec![r"\\srv\tools", r"C:\gh", "d:/az"]);
    }

    #[test]
    fn shim_dir_matched_through_canonical_paths_too() {
        let dirs = search_dirs("/link:/usr/bin", Some("/real/shim"), false, |a, b| a == "/link" && b == "/real/shim");
        assert_eq!(dirs, vec!["/usr/bin"]);
    }

    #[test]
    fn windows_follows_pathext_and_compares_dirs_case_insensitively() {
        let dirs = search_dirs(r#"C:\Shim\;"C:\Program Files\gh";C:\Windows"#, Some(r"c:\shim"), true, never);
        assert_eq!(dirs, vec![r"C:\Program Files\gh", r"C:\Windows"]);
        let got = find("gh", &dirs, true, Some(".COM;.EXE;.BAT;.CMD"), on(&[r"C:\Program Files\gh\gh.exe"]));
        assert_eq!(got, Ok(PathBuf::from(r"C:\Program Files\gh\gh.exe")));
        // The extensionless shim script is never a match on Windows.
        assert_eq!(find("gh", &dirs, true, None, on(&[r"C:\Windows\gh"])), Err(ResolveError::NotFound));
    }

    #[test]
    fn windows_batch_first_match_is_refused() {
        let dirs = vec![r"C:\Windows".to_string(), r"C:\az".to_string()];
        let got = find("az", &dirs, true, None, on(&[r"C:\Windows\az.cmd", r"C:\az\az.exe"]));
        assert_eq!(got, Err(ResolveError::BatchRefused));
        let got = find("tf", &dirs, true, Some(".BAT;.EXE"), on(&[r"C:\az\tf.bat"]));
        assert_eq!(got, Err(ResolveError::BatchRefused));
        // A `.cmd` named file off Windows is just a file. (Joined as the Unix
        // branch joins it, so the test host's separator does not matter.)
        let unix_cmd = Path::new("/bin").join("x.cmd");
        assert_eq!(find("x.cmd", &["/bin".to_string()], false, None, |c: &Path| c == unix_cmd), Ok(unix_cmd.clone()));
    }

    #[cfg(unix)]
    #[test]
    fn mcp_commands_resolve_from_the_saved_config() {
        let dirs = vec!["/usr/bin".to_string(), "/opt/node/bin".to_string()];
        let on_disk = on(&["/opt/node/bin/npx", "/w/./bin/srv", "/abs/srv"]);
        assert_eq!(command_in("npx", Path::new("/w"), &dirs, false, None, &on_disk), Ok(PathBuf::from("/opt/node/bin/npx")));
        assert_eq!(command_in("./bin/srv", Path::new("/w"), &dirs, false, None, &on_disk), Ok(PathBuf::from("/w/./bin/srv")));
        assert_eq!(command_in("/abs/srv", Path::new("/w"), &dirs, false, None, &on_disk), Ok(PathBuf::from("/abs/srv")));
        assert_eq!(command_in("nope", Path::new("/w"), &dirs, false, None, &on_disk), Err(ResolveError::NotFound));
        assert_eq!(command_in("", Path::new("/w"), &dirs, false, None, &on_disk), Err(ResolveError::NotFound));
        // Windows: `npx` is `npx.cmd`, which a user's MCP config may start.
        let wdirs = vec![r"C:\Program Files\nodejs".to_string()];
        let win = on(&[r"C:\Program Files\nodejs\npx.cmd"]);
        assert_eq!(command_in("npx", Path::new(r"C:\w"), &wdirs, true, None, &win), Ok(PathBuf::from(r"C:\Program Files\nodejs\npx.cmd")));
        // A brokered CLI's batch file is still refused.
        assert_eq!(find("npx", &wdirs, true, None, &win), Err(ResolveError::BatchRefused));
    }

    // The exec bit only exists on Unix; elsewhere any file is runnable.
    #[cfg(unix)]
    #[test]
    fn real_binary_needs_an_executable_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pp-resolve-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("gh")).unwrap(); // a dir named gh
        let other = dir.join("bin");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("gh"), "#!/bin/sh\n").unwrap();
        let dirs = vec![dir.to_string_lossy().into_owned(), other.to_string_lossy().into_owned()];
        assert_eq!(real_binary("gh", &dirs, None), Err(ResolveError::NotFound));
        std::fs::set_permissions(other.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(real_binary("gh", &dirs, None), Ok(other.join("gh")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
