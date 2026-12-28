//! A fingerprint of the files the Claude CLI reads once, when its process
//! starts: CLAUDE.md and friends in the cwd and every parent folder (up to
//! the root, so past the git root too), the cwd's `.claude` and the config
//! dir's settings, rules, skills, agents, commands and hooks, and the
//! project's memory in the config dir. A warm process (`warm_idle`) still runs
//! on the copies it read, so a changed fingerprint means a follow-up needs a
//! new process.
//!
//! Only path, size and mtime are read, never the contents. A directory counts
//! by its entries (sorted by name: `read_dir` order differs between file
//! systems), not its own size or mtime, which Windows and Unix keep
//! differently. A file that can't be read hashes as a fixed marker.
//!
//! Known gaps, not looked at: the `.claude` of a parent folder or of the main
//! checkout (for a session in a git worktree); a memory folder the CLI keys
//! by the git root rather than the cwd; hidden subfolders, from which the CLI
//! still loads agents (`agents/.team/x.md`); and, for a cwd that is a
//! symlink, the parents of its real path, which the CLI walks instead.

use std::collections::HashMap;
use std::fs::Metadata;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Read from the cwd and every parent.
const MEMORY_FILES: [&str; 4] = ["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", "AGENTS.override.md"];
/// Read from the cwd's `.claude` / `.codex` and the config dir.
const CONFIG_ENTRIES: [&str; 11] = [
    "settings.json",
    "settings.local.json",
    "CLAUDE.md",
    "AGENTS.md",
    "rules",
    "skills",
    "agents",
    "commands",
    "output-styles",
    "prompts",
    "hooks",
];
/// Deeper entries are not walked, on purpose and without a log: a folder at
/// this depth counts only as a folder, so an edit below it is not seen.
/// Making that "no fingerprint" would turn off warm reuse for such trees.
const MAX_DEPTH: usize = 5;
/// Entries that exist, over all walked trees. More than this: no fingerprint.
const MAX_ENTRIES: usize = 2000;

/// The fingerprint of a Claude spawn in `cwd` under `config_dir`, or `None`
/// when there are too many files to look at: `warm_idle::compare` never
/// reuses a process on `None` rather than guess. Blocking I/O.
pub fn context_fingerprint(cwd: &Path, config_dir: Option<&Path>) -> Option<u64> {
    let fingerprint = fingerprint_within(cwd, config_dir, MAX_ENTRIES);
    if fingerprint.is_none() {
        tracing::warn!(event = "warm_context_unbounded", max_entries = MAX_ENTRIES);
    }
    fingerprint
}

/// [`context_of`] for a [`WarmKey`](crate::runs::warm_idle::WarmKey) that can
/// be reused; none when the session is not `eligible` or keep-warm is off,
/// where neither `compare` nor the park ever looks at it.
pub async fn context_for_key(db: &sqlx::SqlitePool, eligible: bool, cwd: &str, account_config_dir: Option<&str>) -> Option<u64> {
    if !eligible || !crate::runs::warm_idle::enabled(db).await {
        return None;
    }
    context_of(cwd, account_config_dir).await
}

/// [`context_fingerprint`] off the async workers, under the config dir a spawn
/// with `account_config_dir` reads (as `sidecar::apply_claude_config_dir`
/// sets it; none → the global one).
pub async fn context_of(cwd: &str, account_config_dir: Option<&str>) -> Option<u64> {
    let cwd = PathBuf::from(cwd);
    let config_dir = config_dir_for(account_config_dir);
    tokio::task::spawn_blocking(move || context_fingerprint(&cwd, config_dir.as_deref()))
        .await
        .map_err(|e| tracing::warn!(event = "warm_context_failed", error = %e))
        .ok()
        .flatten()
}

/// The config dir a spawn with `account_config_dir` reads: the account's,
/// trimmed; none or blank → the global one.
fn config_dir_for(account_config_dir: Option<&str>) -> Option<PathBuf> {
    account_config_dir
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(crate::commands::claude_accounts::global_claude_dir)
}

struct Walk {
    // Fixed keys: the spawn's and the resume's fingerprints must compare.
    hasher: std::collections::hash_map::DefaultHasher,
    left: usize,
    over: bool,
    /// Real paths of the directories walked, at the shallowest depth so far:
    /// a linked skill or rule is walked through its link, but a link back up
    /// the tree is not walked again, unless it reaches a folder shallower
    /// than before (where more of it fits under [`MAX_DEPTH`]).
    seen: HashMap<PathBuf, usize>,
}

fn fingerprint_within(cwd: &Path, config_dir: Option<&Path>, max_entries: usize) -> Option<u64> {
    let mut walk = Walk { hasher: Default::default(), left: max_entries, over: false, seen: HashMap::new() };
    for dir in cwd.ancestors() {
        for name in MEMORY_FILES {
            let path = dir.join(name);
            hash_entry(&path, &lookup(&path), &mut walk.hasher);
        }
    }
    let mcp = cwd.join(".mcp.json");
    hash_entry(&mcp, &lookup(&mcp), &mut walk.hasher);
    let homes = [Some(cwd.join(".claude")), Some(cwd.join(".codex")), config_dir.map(Path::to_path_buf)];
    for home in homes.into_iter().flatten() {
        for entry in CONFIG_ENTRIES {
            walk_into(&home.join(entry), 0, &mut walk);
        }
    }
    if let Some(config_dir) = config_dir {
        // The CLI's auto memory; the transcripts beside it change every turn. Only a memory
        // folder that exists counts: for a cut name the folder appears with the first turn, and
        // an absent memory must hash the same before and after.
        let store = config_dir.join("projects");
        let memory = crate::commands::claude_project_dir::account_project_dir(&store, &cwd.to_string_lossy())
            .map(|dir| dir.join("memory"))
            .filter(|memory| lookup(memory).is_some());
        if let Some(memory) = memory {
            walk_into(&memory, 0, &mut walk);
        }
    }
    (!walk.over).then(|| walk.hasher.finish())
}

/// What is at `path`: `None` when nothing (or it can't be looked at),
/// `Some(None)` for a link whose target can't be read. One `symlink_metadata`,
/// and a `metadata` only for a link.
fn lookup(path: &Path) -> Option<Option<Metadata>> {
    let own = std::fs::symlink_metadata(path).ok()?;
    Some(if own.file_type().is_symlink() { std::fs::metadata(path).ok() } else { Some(own) })
}

/// Hash what a change to `path` shows in: its path, whether it is there, and
/// for a file its size and mtime (through a link: the link's target).
fn hash_entry(path: &Path, found: &Option<Option<Metadata>>, hasher: &mut impl Hasher) {
    path.as_os_str().as_encoded_bytes().hash(hasher);
    match found {
        None => 0u8.hash(hasher),
        // A dangling link differs from nothing; denied or missing stays fixed.
        Some(None) => 3u8.hash(hasher),
        Some(Some(meta)) if meta.is_dir() => 1u8.hash(hasher),
        Some(Some(meta)) => {
            2u8.hash(hasher);
            meta.len().hash(hasher);
            // None where the file system keeps no mtime: the size still counts.
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .hash(hasher);
        }
    }
}

fn walk_into(path: &Path, depth: usize, walk: &mut Walk) {
    let found = lookup(path);
    if found.is_none() {
        hash_entry(path, &found, &mut walk.hasher);
        return;
    }
    if walk.left == 0 {
        walk.over = true;
        return;
    }
    walk.left -= 1;
    hash_entry(path, &found, &mut walk.hasher);
    let is_dir = matches!(&found, Some(Some(meta)) if meta.is_dir());
    if depth >= MAX_DEPTH || !is_dir {
        return;
    }
    // A path that can't be resolved is walked anyway: depth bounds it.
    if let Ok(real) = std::fs::canonicalize(path) {
        if walk.seen.get(&real).is_some_and(|&before| before <= depth) {
            return;
        }
        walk.seen.insert(real, depth);
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for child in listing(entries.filter_map(|e| e.ok().map(|e| e.path()))) {
        walk_into(&child, depth + 1, walk);
        if walk.over {
            return;
        }
    }
}

/// A folder's entries to walk, sorted by name. Hidden ones are left out:
/// tools keep large or busy ones there (a skill sync's `.trash` of thousands
/// of entries, Finder's `.DS_Store`, `.git`), which would use up the budget
/// or change the fingerprint without any instruction file changing.
fn listing(entries: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut children: Vec<PathBuf> =
        entries.filter(|p| p.file_name().is_some_and(|n| !n.as_encoded_bytes().starts_with(b"."))).collect();
    children.sort();
    children
}

#[cfg(test)]
#[path = "warm_context_tests.rs"]
mod tests;
