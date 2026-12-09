//! Claude Code on Windows needs Git Bash (`bash.exe`) to run its shell tool.
//! Without it the CLI dies with a raw error, so a Claude start checks first and
//! refuses with the coded `git_bash_missing` (UI text in `errors.json`).
//!
//! The rules are pure and cfg-free: the OS, the environment, the file check and
//! the PATH dirs come in as values and paths are text with `\`, so every host
//! runs the Windows cases. Existence is a file check: no `bash.exe` is spawned
//! (no console flash). Only a hit is cached; a miss is re-checked on the next
//! start, so installing Git needs no app restart.

use super::bin_locations::{current_os, Os};
use std::sync::Mutex;

pub(crate) const ENV: &str = "CLAUDE_CODE_GIT_BASH_PATH";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Preflight {
    NotApplicable,
    /// `export` is set only when the user's own value is not usable.
    Ready { export: Option<String> },
    Missing,
}

fn is_absolute_win(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with(r"\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
}

fn join_win(dir: &str, rest: &str) -> String {
    format!("{}\\{}", dir.trim_end_matches('\\'), rest)
}

/// The user's `CLAUDE_CODE_GIT_BASH_PATH`, when it is absolute and a file.
fn valid_user_value(env: &dyn Fn(&str) -> Option<String>, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    env(ENV).filter(|p| is_absolute_win(p) && exists(p))
}

pub(crate) fn user_env_valid(env: &dyn Fn(&str) -> Option<String>, exists: &dyn Fn(&str) -> bool) -> bool {
    valid_user_value(env, exists).is_some()
}

/// Where Git Bash is on Windows; `None` on other systems or when absent.
pub(crate) fn git_bash_path(
    os: Os,
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&str) -> bool,
    path_dirs: &[String],
) -> Option<String> {
    if os != Os::Windows {
        return None;
    }
    if let Some(p) = valid_user_value(env, exists) {
        return Some(p);
    }
    let installs = [
        ("ProgramFiles", r"Git\bin\bash.exe"),
        ("ProgramFiles(x86)", r"Git\bin\bash.exe"),
        ("LOCALAPPDATA", r"Programs\Git\bin\bash.exe"),
    ];
    for (var, rest) in installs {
        if let Some(root) = env(var).filter(|r| !r.is_empty()) {
            let p = join_win(&root, rest);
            if exists(&p) {
                return Some(p);
            }
        }
    }
    // Only a Git install counts: WSL's System32\bash.exe is not Git Bash.
    let dirs: Vec<String> = path_dirs.iter().filter_map(|d| normalize_dir(d)).collect();
    for d in &dirs {
        let p = join_win(d, "bash.exe");
        if p.to_lowercase().contains(r"\git\") && exists(&p) {
            return Some(p);
        }
    }
    // Git outside the standard dirs with only `Git\cmd` on PATH: git.exe marks the root.
    dirs.iter()
        .filter(|d| exists(&join_win(d, "git.exe")))
        .map(|d| join_win(&git_root(d), r"bin\bash.exe"))
        .find(|p| exists(p))
}

/// A PATH entry as `\` text: quotes dropped, `/` turned into `\`; `None` when empty.
fn normalize_dir(d: &str) -> Option<String> {
    let d = d.trim().trim_matches('"').replace('/', "\\");
    (!d.trim_end_matches('\\').is_empty()).then_some(d)
}

/// The Git root above the dir that holds `git.exe` (`cmd`, `bin`, `mingw64\bin`, ...).
fn git_root(dir: &str) -> String {
    let d = dir.trim_end_matches('\\');
    let lower = d.to_lowercase();
    for tail in [r"\mingw64\bin", r"\mingw32\bin", r"\usr\bin", r"\cmd", r"\bin"] {
        if lower.ends_with(tail) {
            return d[..d.len() - tail.len()].to_string();
        }
    }
    d.to_string()
}

pub(crate) fn decide(os: Os, user_env_valid: bool, found: Option<String>) -> Preflight {
    if os != Os::Windows {
        return Preflight::NotApplicable;
    }
    match (user_env_valid, found) {
        (true, _) => Preflight::Ready { export: None },
        (false, Some(p)) => Preflight::Ready { export: Some(p) },
        (false, None) => Preflight::Missing,
    }
}

pub(crate) fn refusal() -> String {
    format!("git_bash_missing: Git Bash was not found. Install Git for Windows or set {ENV}.")
}

/// Keep a hit for the rest of the app run; a miss asks the resolver again.
pub(crate) fn resolve_cached(
    cache: &Mutex<Option<String>>,
    resolver: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let mut slot = cache.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = resolver();
    }
    slot.clone()
}

/// `Ok(Some(path))`: pass it to the sidecar. `Ok(None)`: nothing to add.
pub(crate) fn preflight(
    os: Os,
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&str) -> bool,
    path_dirs: &[String],
    cache: &Mutex<Option<String>>,
) -> Result<Option<String>, String> {
    let valid = os == Os::Windows && user_env_valid(env, exists);
    let found = if os == Os::Windows && !valid {
        resolve_cached(cache, || git_bash_path(os, env, exists, path_dirs))
    } else {
        None
    };
    match decide(os, valid, found) {
        Preflight::NotApplicable | Preflight::Ready { export: None } => Ok(None),
        Preflight::Ready { export } => Ok(export),
        Preflight::Missing => Err(refusal()),
    }
}

static FOUND: Mutex<Option<String>> = Mutex::new(None);

/// The check for a Claude start, on this machine.
pub(crate) fn preflight_here() -> Result<Option<String>, String> {
    let path = std::env::var("PATH").unwrap_or_default();
    let dirs: Vec<String> = path.split(';').map(str::to_string).collect();
    preflight(
        current_os(),
        &|k| std::env::var(k).ok(),
        &|p| std::path::Path::new(p).is_file(),
        &dirs,
        &FOUND,
    )
}

/// Hand a found Git Bash to the sidecar (never set when the user's own works).
pub(crate) fn apply(cmd: &mut tokio::process::Command, git_bash: &Option<String>) {
    if let Some(p) = git_bash {
        cmd.env(ENV, p);
    }
}

#[cfg(test)]
#[path = "git_bash_tests.rs"]
mod tests;
