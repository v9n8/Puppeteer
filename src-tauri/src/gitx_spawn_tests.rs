//! Source scan: production code spawns git through [`super::command`], so a
//! repository's own `core.fsmonitor`, filter drivers and hooks never run,
//! except the allow-listed calls. Plus repositories for the callers' tests.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::procs::hide_console_tests::production_sources;

/// Raw git spawns that may skip gitx: (file under `src/`, how many, why).
/// A count, not just the file, so a second raw call in an allowed file is caught.
const ALLOWED: &[(&str, usize, &str)] = &[
    ("gitx.rs", 1, "the helper itself: base() starts every safe call"),
    ("runs/current_state.rs", 2, "async twin of gitx: applies FILTER_QUERY / config_overrides and fsmonitor=false itself"),
    ("conductor/worktree.rs", 1, "git_as_user: the merge and its rescue commit run the user's own hooks and filters on purpose"),
    ("storage_cleanup/worktrees.rs", 1, "rev-parse / merge-base only: they do not read the index, so no fsmonitor (AUD2-C-01 probe)"),
    ("commands/projects.rs", 1, "remote get-url only: does not read the index, so no fsmonitor (AUD2-C-01 probe)"),
    ("conductor/worktree_scripts.rs", 1, "rev-parse --git-common-dir only: does not read the index, so no fsmonitor (AUD2-C-01 probe)"),
    ("runs/broker/exec/plan.rs", 1, "remote get-url only: no index read, env_clear"),
    ("runs/broker/exec/cli_config.rs", 1, "rev-parse --show-toplevel only: no index read, env_clear"),
];

/// The second marker catches git spawned through a binary resolved earlier
/// (`let git = real_binary("git", …)` then `Command::new(git)`).
const MARKERS: [&str; 2] = ["Command::new(\"git\")", "real_binary(\"git\""];

type Sources = [(String, Vec<(usize, String)>)];
type Allowed = [(&'static str, usize, &'static str)];

/// Raw git spawns in files over their allowance (`file:line`, every site of
/// such a file: which one is new cannot be told), and allow entries whose
/// file now has fewer than listed.
fn unlisted(sources: &Sources, allowed: &Allowed) -> (Vec<String>, Vec<String>) {
    let mut extra = Vec::new();
    let mut seen = vec![0; allowed.len()];
    for (file, lines) in sources {
        let is_site = |l: &str| MARKERS.iter().any(|m| l.contains(m));
        let sites: Vec<usize> = lines.iter().filter(|(_, l)| is_site(l)).map(|(n, _)| *n).collect();
        let entry = allowed.iter().position(|(f, _, _)| f == file);
        if let Some(i) = entry {
            seen[i] = sites.len();
        }
        if sites.len() > entry.map_or(0, |i| allowed[i].1) {
            extra.extend(sites.iter().map(|n| format!("{file}:{n}")));
        }
    }
    let stale = allowed
        .iter()
        .zip(&seen)
        .filter(|((_, count, _), seen)| *seen < count)
        .map(|((file, count, _), seen)| format!("{file}: {seen} of {count}"))
        .collect();
    (extra, stale)
}

#[test]
fn production_git_goes_through_gitx() {
    let (extra, stale) = unlisted(&production_sources(), ALLOWED);
    assert!(
        extra.is_empty(),
        "raw git spawn: Command::new(\"git\") or real_binary(\"git\" (use crate::gitx::command, or allow-list with a reason):\n{}",
        extra.join("\n")
    );
    assert!(stale.is_empty(), "allow-list entries with fewer raw git spawns than listed: {stale:?}");
}

#[test]
fn a_raw_git_spawn_outside_the_list_is_reported() {
    let src = |file: &str, lines: &[(usize, &str)]| {
        (file.to_string(), lines.iter().map(|(n, l)| (*n, l.to_string())).collect::<Vec<_>>())
    };
    let allowed: &Allowed = &[("a.rs", 1, "test")];
    let spawn = "    let out = std::process::Command::new(\"git\")";
    let (extra, stale) = unlisted(&[src("a.rs", &[(3, spawn)]), src("new.rs", &[(7, spawn), (8, "x")])], allowed);
    assert_eq!((extra, stale), (vec!["new.rs:7".to_string()], vec![]));

    let (extra, stale) = unlisted(&[src("a.rs", &[(3, spawn), (9, spawn)])], allowed);
    assert_eq!((extra, stale), (vec!["a.rs:3".to_string(), "a.rs:9".to_string()], vec![]));

    let (extra, stale) = unlisted(&[src("a.rs", &[(3, "x")])], allowed);
    assert_eq!((extra, stale), (vec![], vec!["a.rs: 0 of 1".to_string()]));

    let resolved = "    let git = super::resolve::real_binary(\"git\", dirs, None).ok()?;";
    let (extra, stale) = unlisted(&[src("a.rs", &[(3, spawn)]), src("broker.rs", &[(12, resolved)])], allowed);
    assert_eq!((extra, stale), (vec!["broker.rs:12".to_string()], vec![]));
}

/// A repository in a temp folder, removed on drop. `marker` is where the
/// [`fsmonitor_repo`] hook leaves its trace (outside the repository).
pub(crate) struct TempRepo {
    pub dir: PathBuf,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub marker: PathBuf,
    base: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository with `files` (each holding its own path) added to the index.
fn indexed(files: &[&str]) -> TempRepo {
    let base = std::env::temp_dir().join(format!("puppeteer-gitx-spawn-{}", uuid::Uuid::new_v4()));
    let dir = base.join("repo");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    for f in files {
        let path = dir.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, f).unwrap();
    }
    git(&dir, &["add", "-A"]);
    TempRepo { dir, marker: base.join("fsmonitor.ran"), base }
}

/// [`indexed`], with `core.fsmonitor` naming a script that touches `marker`.
/// Set last: any later git in the setup would run it.
#[cfg(unix)]
pub(crate) fn fsmonitor_repo(files: &[&str]) -> TempRepo {
    use std::os::unix::fs::PermissionsExt;
    let repo = indexed(files);
    let script = repo.base.join("fsmonitor.sh");
    std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", repo.marker.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&repo.dir, &["config", "core.fsmonitor", script.to_str().unwrap()]);
    repo
}

/// [`indexed`], with a filter driver whose name holds `=`: gitx cannot blank
/// it, so it refuses the repository.
pub(crate) fn refused_filter_repo(files: &[&str]) -> TempRepo {
    let repo = indexed(files);
    git(&repo.dir, &["config", "filter.a=b.clean", "cat"]);
    repo
}
