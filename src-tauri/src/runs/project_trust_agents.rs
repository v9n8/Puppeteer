//! A project agent (`.claude/agents/**/*.md`) can raise its own permission mode in its
//! frontmatter (`permissionMode: acceptEdits`), and the CLI applies it in a run that is not
//! untrusted: the agent then edits files with no prompt (AH-11 probe, CLI 2.1.346 / 2.1.352).
//! Untrusted drops the field, so counting it in the gate's hash is enough. Only the mode is
//! hashed: an approved agent stays approved when its body or tools change.
//!
//! Read from the folders the CLI loads agents from (`projectSources` in
//! `sidecar/run-settings.mjs`), sub-folders and hidden ones included. A link that leaves its
//! source folder, a broken one, or a file the gate can't read fails closed, as a settings
//! file does. The frontmatter is read both as YAML and line by line, and either reading
//! counts, since which parser the CLI uses is not known.

use crate::commands::library_disk::read_text;
use crate::secret_paths::SecretPaths;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The pseudo key a raising agent is shown and hashed under.
pub(super) const KEY: &str = "agents.permissionMode";
/// The keys looked up in an agent layer: never the settings keys, nor this one in a settings file.
pub(super) const KEYS: &[&str] = &[KEY];
/// Modes that grant nothing beyond the session's own.
const SAFE: [&str; 2] = ["default", "plan"];
/// Entries walked across every source folder, so a huge tree can't stall a start.
const MAX_ENTRIES: usize = 2000;

/// (name shown, name hashed, `{"agents":{"permissionMode": text}}`) of each agent file that
/// raises its mode; `None` when one can't or won't be read.
pub(super) fn layers(dir: &Path, secret: &SecretPaths) -> Option<Vec<(String, String, Map<String, Value>)>> {
    let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let (mut seen, mut budget) = (HashSet::new(), MAX_ENTRIES);
    let mut found: Vec<(String, String, String)> = Vec::new();
    for base in sources(&real, secret.home()) {
        let mut own = Vec::new();
        // Joined part by part: under a Windows `\\?\` path (what `canonicalize` returns) `/`
        // is no separator.
        let rel: PathBuf = [".claude", "agents"].iter().collect();
        walk(&base, &rel, secret, &mut seen, &mut budget, &mut own)?;
        for (rel, text) in own {
            let shown = if base == real { rel.clone() } else { base.join(&rel).display().to_string() };
            found.push((shown, rel, text));
        }
    }
    // Hashed under the name in its source folder, sorted, and an equal copy kept once: a
    // worker's worktree holds the committed copy and also sees the main checkout's, so it
    // matches what was approved in the project folder whatever order the folders come in.
    found.sort_by(|a, b| (&a.1, &a.2).cmp(&(&b.1, &b.2)));
    found.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2);
    let layer = |(shown, rel, text): (String, String, String)| {
        let mut map = Map::new();
        map.insert("agents".to_string(), json!({ "permissionMode": text }));
        (shown, rel, map)
    };
    Some(found.into_iter().map(layer).collect())
}

/// The real run folder and each parent up to the first holding `.git` (or the file-system
/// root), plus that one's main checkout in a worktree. HOME is skipped, not a stop: its
/// `.claude` is the user's own.
fn sources(real: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in real.ancestors() {
        out.push(dir.to_path_buf());
        if dir.join(".git").exists() {
            out.extend(super::worktree_main(dir));
            break;
        }
    }
    out.retain(|d| Some(d.as_path()) != home);
    out
}

/// Whether the real path of `lexical` may be read: reached with no link followed (a worker's
/// worktree lies in the app's data root, which `secret` denies), or inside `base` and out of
/// every credential store, as the Library's `folder_allowed`. A link that stays inside a denied
/// `base` is read too (a worker's in-repo link): both paths are canonical, so it reaches only
/// what lies in `base`, inside the same denied area the walk already reads with no link; a
/// credential store out of `base` stays out of reach, and one inside a `base` that is not
/// denied is refused by `denies(real)`.
fn allowed(real: &Path, lexical: &Path, base: &Path, secret: &SecretPaths) -> bool {
    real == lexical || (real.starts_with(base) && (!secret.denies(real) || secret.denies(base)))
}

/// Collects (`rel`, raised mode) under `base/rel`, `rel` written with `/`. `None` for a link
/// out, a broken link to an agent, an unreadable folder or agent, or too many entries.
fn walk(
    base: &Path,
    rel: &Path,
    secret: &SecretPaths,
    seen: &mut HashSet<PathBuf>,
    budget: &mut usize,
    out: &mut Vec<(String, String)>,
) -> Option<()> {
    let at = base.join(rel);
    if fs::symlink_metadata(&at).is_err() {
        return Some(());
    }
    let real = fs::canonicalize(&at).ok()?;
    if !allowed(&real, &at, base, secret) {
        return None;
    }
    if !real.is_dir() || !seen.insert(real.clone()) {
        return Some(());
    }
    let mut names: Vec<_> = fs::read_dir(&real).ok()?.map(|e| e.map(|e| e.file_name())).collect::<Result<_, _>>().ok()?;
    names.sort();
    for name in names {
        *budget = budget.checked_sub(1)?;
        let (child, child_rel) = (real.join(&name), rel.join(&name));
        let is_md = name.to_string_lossy().to_ascii_lowercase().ends_with(".md");
        match fs::metadata(&child) {
            Ok(meta) if meta.is_dir() => walk(base, &child_rel, secret, seen, budget, out)?,
            Ok(meta) if meta.is_file() && is_md => {
                let file = fs::canonicalize(&child).ok()?;
                if !allowed(&file, &child, base, secret) {
                    return None;
                }
                if let Some(raised) = mode(&read_text(&file).ok()?) {
                    let parts: Vec<_> = child_rel.iter().map(|p| p.to_string_lossy()).collect();
                    out.push((parts.join("/"), raised));
                }
            }
            // A broken link to an agent: its content is unknown.
            Err(_) if is_md => return None,
            // The CLI loads only `.md` files; a FIFO or socket is no agent either.
            _ => {}
        }
    }
    Some(())
}

/// The raised mode of one agent file as written (several readings joined), `None` when it
/// sets none, `default` or `plan`.
pub(super) fn mode(text: &str) -> Option<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (head, _) = crate::import::split_frontmatter(text)?;
    let mut found: Vec<String> = Vec::new();
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(head);
    if let Ok(serde_yaml::Value::Mapping(map)) = &yaml {
        match map.get("permissionMode") {
            None | Some(serde_yaml::Value::Null) => {}
            Some(serde_yaml::Value::String(s)) => found.push(s.clone()),
            // Shown as YAML; a value that can't be written still counts.
            Some(other) => found.push(serde_yaml::to_string(other).map_or_else(|_| "(not text)".to_string(), |s| s.trim().to_string())),
        }
    }
    for line in head.lines() {
        if let Some(value) = line_mode(line) {
            found.push(value);
        } else if yaml.is_err() && line.starts_with('"') && line.contains('\\') {
            // An escaped key (`"permission\u004Dode":`) in frontmatter YAML could not parse.
            found.push(line.trim().to_string());
        }
    }
    let mut kept: Vec<String> = Vec::new();
    for value in found {
        if !value.is_empty() && !SAFE.contains(&value.as_str()) && !kept.contains(&value) {
            kept.push(value);
        }
    }
    (!kept.is_empty()).then(|| kept.join(", "))
}

/// A line where `permissionMode` (quoted or not) is followed by `:`: the value of a plain
/// top-level key line, else the whole line (nested, flow or empty: counted as written).
fn line_mode(line: &str) -> Option<String> {
    const NAME: &str = "permissionMode";
    let after_key = |at: usize| {
        let rest = &line[at + NAME.len()..];
        let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
        rest.trim_start_matches([' ', '\t']).strip_prefix(':')
    };
    let (at, value) = line.match_indices(NAME).find_map(|(at, _)| after_key(at).map(|v| (at, v)))?;
    let key_first = at == 0 || (at == 1 && line.starts_with(['"', '\'']));
    let value = value.split(" #").next().unwrap_or("").split("\t#").next().unwrap_or("").trim();
    let unquoted = ['"', '\'']
        .iter()
        .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
        .unwrap_or(value);
    Some(if key_first && !unquoted.is_empty() { unquoted.to_string() } else { line.trim().to_string() })
}

#[cfg(test)]
#[path = "project_trust_agents_tests.rs"]
mod tests;
