//! Source scan: every process the app starts hides its console window on
//! Windows (`HideConsole::hide_console`), except the allow-listed ones.
//! Text-based: test code is removed first, then each `Command::new(` must be
//! followed by `hide_console(` in the same builder chain / function.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Spawns that keep their console on purpose: (file under `src/`, the
/// `Command::new(...)` / `Command::from(...)` text, why).
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "commands/projects.rs",
        "Command::new(l.program)",
        "Open in terminal: the terminal gets its own console (CREATE_NEW_CONSOLE) on purpose",
    ),
    (
        "procs/dev_servers.rs",
        "Command::new(\"true\")",
        "never spawned: a scratch builder that only collects a dev server's environment",
    ),
    (
        "runs/ssh_access/win_agent.rs",
        "Command::from(ssh_add())",
        "wraps `ssh_add()`, which already hides its console; the flag survives the conversion",
    ),
];

/// The only files that may set creation flags or spell CREATE_NO_WINDOW.
const FLAG_FILES: &[&str] = &["procs/console.rs", "commands/projects.rs"];

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `#[cfg(test)]` / `#[cfg(all(test, ...))]`: compiled only for tests.
fn is_test_cfg(line: &str) -> bool {
    let t = line.trim();
    t == "#[cfg(test)]" || t.starts_with("#[cfg(all(test,")
}

fn strip_vis(item: &str) -> &str {
    ["pub(crate) ", "pub(super) ", "pub "].iter().fold(item, |t, v| t.strip_prefix(v).unwrap_or(t))
}

/// The directory a file's out-of-line `mod NAME;` children live in.
fn child_dir(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap();
    match file.file_name().unwrap().to_str().unwrap() {
        "mod.rs" | "lib.rs" | "main.rs" => dir.to_path_buf(),
        _ => dir.join(file.file_stem().unwrap()),
    }
}

/// Files of the out-of-line modules declared in `file` (all of them, or only
/// the ones under a test cfg).
fn declared_modules(file: &Path, src: &str, only_test: bool) -> Vec<PathBuf> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let decl = strip_vis(line.trim());
        let Some(name) = decl.strip_prefix("mod ").and_then(|r| r.strip_suffix(';')) else { continue };
        let attrs: Vec<&str> =
            lines[..i].iter().rev().map(|l| l.trim()).take_while(|l| l.starts_with("#[")).collect();
        if only_test && !attrs.iter().any(|a| is_test_cfg(a)) {
            continue;
        }
        let path_attr = attrs.iter().find_map(|a| a.strip_prefix("#[path = \"")?.strip_suffix("\"]"));
        match path_attr {
            Some(p) => out.push(file.parent().unwrap().join(p)),
            None => {
                let dir = child_dir(file);
                out.push(dir.join(format!("{name}.rs")));
                out.push(dir.join(name).join("mod.rs"));
            }
        }
    }
    out
}

/// Files compiled only for tests, and every module below them.
fn test_only_files(files: &[(PathBuf, String)]) -> BTreeSet<PathBuf> {
    let mut found: BTreeSet<PathBuf> =
        files.iter().flat_map(|(f, src)| declared_modules(f, src, true)).collect();
    loop {
        let more: Vec<PathBuf> = files
            .iter()
            .filter(|(f, _)| found.contains(f))
            .flat_map(|(f, src)| declared_modules(f, src, false))
            .filter(|p| !found.contains(p))
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

/// The file's production lines (1-based number, text): comments and inline
/// `#[cfg(test)] mod NAME { ... }` blocks removed.
fn production_lines(src: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let next = lines.get(i + 1).map(|l| l.trim()).unwrap_or("");
        let is_test_block = is_test_cfg(lines[i])
            && strip_vis(next).starts_with("mod ")
            && next.ends_with('{');
        if is_test_block {
            let mut depth = 0i32;
            i += 1;
            while i < lines.len() {
                depth += lines[i].matches('{').count() as i32 - lines[i].matches('}').count() as i32;
                i += 1;
                if depth <= 0 {
                    break;
                }
            }
            continue;
        }
        if !lines[i].trim_start().starts_with("//") {
            out.push((i + 1, lines[i]));
        }
        i += 1;
    }
    out
}

fn is_fn_item(line: &str) -> bool {
    let t = strip_vis(line.trim());
    ["async ", "const ", "unsafe "].iter().fold(t, |t, q| t.strip_prefix(q).unwrap_or(t)).starts_with("fn ")
}

/// (file under `src/`, production lines) of every non-test source file.
pub(crate) fn production_sources() -> Vec<(String, Vec<(usize, String)>)> {
    let root = src_dir();
    let mut paths = Vec::new();
    rust_files(&root, &mut paths);
    let files: Vec<(PathBuf, String)> =
        paths.into_iter().map(|p| (p.clone(), std::fs::read_to_string(&p).unwrap())).collect();
    let test_only = test_only_files(&files);
    files
        .iter()
        .filter(|(f, _)| !test_only.contains(f))
        .map(|(f, src)| {
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let lines = production_lines(src).into_iter().map(|(n, l)| (n, l.to_string())).collect();
            (rel, lines)
        })
        .collect()
}

/// `Command::from(` wraps an existing command, so it counts as a spawn too.
const SPAWN_MARKERS: [&str; 2] = ["Command::new(", "Command::from("];

#[test]
fn every_spawn_hides_its_console_on_windows() {
    let mut sites = 0;
    let mut missing = Vec::new();
    let mut used_allow = BTreeSet::new();
    for (file, lines) in production_sources() {
        for (k, (n, line)) in lines.iter().enumerate() {
            if SPAWN_MARKERS.iter().all(|m| !line.contains(m)) {
                continue;
            }
            sites += 1;
            if let Some(i) = ALLOWED.iter().position(|(f, text, _)| *f == file && line.contains(text)) {
                used_allow.insert(i);
                continue;
            }
            let mut rest = lines[k..].iter().map(|(_, l)| l.as_str());
            let first = rest.next().unwrap();
            let at = SPAWN_MARKERS.iter().filter_map(|m| first.find(m)).min().unwrap();
            let after_new = &first[at + 1..];
            let hidden = after_new.contains("hide_console(")
                || rest
                    .take_while(|l| SPAWN_MARKERS.iter().all(|m| !l.contains(m)) && !is_fn_item(l))
                    .any(|l| l.contains("hide_console("));
            if !hidden {
                missing.push(format!("{file}:{n}"));
            }
        }
    }
    assert!(sites > 40, "the scan saw only {sites} production spawns; the walker is broken");
    assert!(missing.is_empty(), "spawns without hide_console() (add it, or allow-list with a reason):\n{}", missing.join("\n"));
    let stale: Vec<_> = (0..ALLOWED.len()).filter(|i| !used_allow.contains(i)).map(|i| ALLOWED[i]).collect();
    assert!(stale.is_empty(), "allow-list entries that match nothing: {stale:?}");
}

#[test]
fn only_the_helper_and_the_terminal_launcher_set_creation_flags() {
    let mut found = Vec::new();
    for (file, lines) in production_sources() {
        if FLAG_FILES.contains(&file.as_str()) {
            continue;
        }
        for (n, line) in &lines {
            if line.contains("creation_flags(") || line.contains("0x0800_0000") {
                found.push(format!("{file}:{n}"));
            }
        }
    }
    assert!(found.is_empty(), "set creation flags through procs::console (flags() keeps the others):\n{}", found.join("\n"));
}
