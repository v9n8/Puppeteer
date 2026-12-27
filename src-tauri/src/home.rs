//! The user's home folder, resolved the same way everywhere.
//!
//! Windows usually has no `HOME`, so reading it alone made session mirror,
//! session import, AWS SSO profiles and `~` paths do nothing there. `HOME` still
//! wins when set (Git Bash / MSYS set it), without path conversion.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::runs::bin_locations::{current_os, Os};

/// `HOME` on every OS; on Windows then `USERPROFILE`, then `HOMEDRIVE` +
/// `HOMEPATH`. Empty values count as unset. Unix never falls back to the
/// Windows variables.
pub(crate) fn home_dir_from(env: impl Fn(&str) -> Option<OsString>, os: Os) -> Option<PathBuf> {
    let nonempty = |key: &str| env(key).filter(|v| !v.is_empty());
    if let Some(home) = nonempty("HOME") {
        return Some(home.into());
    }
    if os != Os::Windows {
        return None;
    }
    if let Some(profile) = nonempty("USERPROFILE") {
        return Some(profile.into());
    }
    // Both or nothing: HOMEPATH alone would be a path relative to the cwd.
    match (nonempty("HOMEDRIVE"), nonempty("HOMEPATH")) {
        (Some(mut drive), Some(path)) => {
            drive.push(path);
            Some(drive.into())
        }
        _ => None,
    }
}

static MISSED: AtomicBool = AtomicBool::new(false);

/// True the first time only, so a missing home is logged once per process,
/// not on every call.
fn first_miss(flag: &AtomicBool) -> bool {
    !flag.swap(true, Ordering::Relaxed)
}

/// The home folder of this process, or None (callers keep their silent return).
pub(crate) fn home_dir() -> Option<PathBuf> {
    let home = home_dir_from(|key| std::env::var_os(key), current_os());
    if home.is_none() && first_miss(&MISSED) {
        tracing::warn!(event = "home_dir_missing", "no home folder: HOME / USERPROFILE / HOMEDRIVE+HOMEPATH unset");
    }
    home
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;

    fn resolve(vars: &[(&str, &str)], os: Os) -> Option<PathBuf> {
        let map: HashMap<String, OsString> = vars.iter().map(|(k, v)| (k.to_string(), OsString::from(v))).collect();
        home_dir_from(|key| map.get(key).cloned(), os)
    }

    #[test]
    fn home_dir_from_table() {
        let some = |p: &str| Some(PathBuf::from(p));
        let cases: &[(&[(&str, &str)], Os, Option<PathBuf>)] = &[
            (&[("HOME", "/c/Users/u")], Os::Windows, some("/c/Users/u")),
            (&[("USERPROFILE", r"C:\Users\u")], Os::Windows, some(r"C:\Users\u")),
            (&[("HOME", "/c/Users/u"), ("USERPROFILE", r"C:\Users\u")], Os::Windows, some("/c/Users/u")),
            (&[("HOMEDRIVE", "C:"), ("HOMEPATH", r"\Users\u")], Os::Windows, some(r"C:\Users\u")),
            (&[("HOMEPATH", r"\Users\u")], Os::Windows, None),
            (&[("HOMEDRIVE", "C:")], Os::Windows, None),
            (&[], Os::Windows, None),
            (&[("HOME", ""), ("USERPROFILE", r"C:\Users\u")], Os::Windows, some(r"C:\Users\u")),
            (&[("USERPROFILE", ""), ("HOMEDRIVE", "C:"), ("HOMEPATH", r"\Users\u")], Os::Windows, some(r"C:\Users\u")),
            (&[("HOME", "/home/u")], Os::Linux, some("/home/u")),
            (&[("HOME", "/Users/u")], Os::Mac, some("/Users/u")),
            (&[("USERPROFILE", "/home/u")], Os::Linux, None),
            (&[("USERPROFILE", "/Users/u"), ("HOMEDRIVE", "C:"), ("HOMEPATH", "x")], Os::Mac, None),
            (&[("HOME", "")], Os::Linux, None),
        ];
        for (vars, os, want) in cases {
            assert_eq!(&resolve(vars, *os), want, "{vars:?} on {os:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_home_survives() {
        use std::os::unix::ffi::OsStrExt;
        let raw = std::ffi::OsStr::from_bytes(b"/home/\xff");
        let got = home_dir_from(|key| (key == "HOME").then(|| raw.to_os_string()), Os::Linux);
        assert_eq!(got.as_deref().map(|p| p.as_os_str()), Some(raw));
    }

    #[test]
    fn first_miss_only_once() {
        let flag = AtomicBool::new(false);
        assert!(first_miss(&flag));
        assert!(!first_miss(&flag));
        assert!(!first_miss(&flag));
    }

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// An inline test module starts at `#[cfg(test)]` followed by `mod x {` and ends at its
    /// matching `}`; code after it is still production. A `#[cfg(test)]` on a `use` or
    /// `#[path]` line skips nothing. Braces are counted per line, which is enough for test modules.
    fn production_lines(src: &str) -> Vec<(usize, &str)> {
        let lines: Vec<&str> = src.lines().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let is_test_mod = lines[i].trim() == "#[cfg(test)]"
                && lines.get(i + 1).is_some_and(|next| {
                    let next = next.trim_start();
                    next.starts_with("mod ") && next.trim_end().ends_with('{')
                });
            if !is_test_mod {
                out.push((i + 1, lines[i]));
                i += 1;
                continue;
            }
            let mut depth = 0i32;
            i += 1;
            while i < lines.len() {
                depth += lines[i].matches('{').count() as i32 - lines[i].matches('}').count() as i32;
                i += 1;
                if depth <= 0 {
                    break;
                }
            }
        }
        out
    }

    /// Built with concat! so this file does not match its own needles. `var_os(` also
    /// catches `use std::env::var_os`; bare `var("HOME")` is not a needle (seam closures
    /// are named `var`). std's `home_dir` ignores `HOME` on Windows; its needle has no `(`
    /// so a `use` of it counts too.
    fn offending(src: &str) -> Vec<usize> {
        let needles = [concat!("env::var", "(\"HOME\")"), concat!("var_os", "(\"HOME\")"), concat!("env::home", "_dir")];
        production_lines(src).into_iter().filter(|(_, l)| needles.iter().any(|n| l.contains(n))).map(|(n, _)| n).collect()
    }

    #[test]
    fn the_home_scan_flags_a_bare_var_os_but_not_a_seam_closure() {
        let bare = concat!("use std::env::var_os; let h = var_os", "(\"HOME\");");
        assert_eq!(offending(bare), vec![1]);
        assert_eq!(offending(concat!("let h = std::env::var", "(\"HOME\");")), vec![1]);
        assert_eq!(offending(concat!("let h = std::env::var_os", "(\"HOME\");")), vec![1]);
        assert!(offending(concat!("let h = var", "(\"HOME\");")).is_empty());
        assert_eq!(offending(concat!("let h = std::env::home", "_dir();")), vec![1]);
        assert!(offending("let h = crate::home::home_dir();").is_empty());
    }

    #[test]
    fn no_home_env_reads_outside_home_rs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &mut files);
        let mut offenders = Vec::new();
        for path in files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "home.rs" || name.ends_with("tests.rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            for n in offending(&src) {
                offenders.push(format!("{}:{n}", path.strip_prefix(&root).unwrap().display()));
            }
        }
        assert!(offenders.is_empty(), "read the home through crate::home::home_dir():\n{}", offenders.join("\n"));
    }
}
