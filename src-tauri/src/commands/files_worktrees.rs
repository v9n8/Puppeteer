//! The working trees of the git repository a viewer root belongs to: the main
//! one and every linked `git worktree`. An agent often runs
//! `git worktree add ../repo-123` and then links files in it; that folder sits
//! beside the project (often outside HOME) yet holds the same repository's
//! files, so the local file viewer may open them. A remote desktop never gets
//! here: it keeps its own allowlist.
//!
//! Read from git's own metadata files rather than a `git` process: `.git` (a
//! folder, or a `gitdir:` file in a linked tree), `commondir` and
//! `worktrees/<name>/gitdir`. A linked tree counts only when its entry, once
//! resolved, sits right in `<common git dir>/worktrees` (no symlink out of it)
//! and the tree's `.git` file points back at that entry — the link
//! `git worktree prune` checks. The main tree counts only when its `.git` is a
//! real folder and is the common git dir. So a stale entry, a folder recreated
//! in its place, a `.git` file or symlink naming another repository, or an
//! entry symlinked in from elsewhere adds nothing. A `worktrees` folder that is
//! itself a symlink fails closed: none of its entries count.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

/// The working trees of `root`'s repository, listed on first use and then kept:
/// one command call reads git's metadata at most once, however many paths it
/// checks.
pub(crate) struct WorkTrees<'a> {
    /// Canonical, as every caller in `files.rs` resolves it first.
    root: &'a Path,
    trees: OnceCell<Vec<PathBuf>>,
}

impl<'a> WorkTrees<'a> {
    pub(crate) fn new(root: &'a Path) -> Self {
        Self { root, trees: OnceCell::new() }
    }

    /// True when the canonical `path` lies inside one of the working trees.
    pub(super) fn allows(&self, path: &Path) -> bool {
        self.trees.get_or_init(|| list(self.root)).iter().any(|t| path.starts_with(t))
    }
}

/// Canonical working trees of the repository holding `root`; empty when there
/// is none or its metadata can't be read.
pub(crate) fn list(root: &Path) -> Vec<PathBuf> {
    let Some(tree) = root.ancestors().find(|dir| dir.join(".git").exists()) else {
        return Vec::new();
    };
    let Some((common, main)) = repository(tree) else {
        return Vec::new();
    };
    let mut trees = vec![tree.to_path_buf()];
    trees.extend(main);
    if let Ok(entries) = std::fs::read_dir(common.join("worktrees")) {
        trees.extend(entries.flatten().filter_map(|e| linked_tree(&e.path(), &common)));
    }
    // Never the whole disk, whatever a `.git` at `/` says.
    trees.retain(|t| t.parent().is_some());
    trees.sort();
    trees.dedup();
    trees
}

/// The common git dir of the repository the canonical `tree` belongs to, and
/// its main working tree (none for a bare repository), when `tree`'s `.git`
/// proves it: a real `.git` folder (`tree` is then the main tree), or a `.git`
/// file naming a `worktrees/<name>` entry that lists `tree` back and sits in
/// the `worktrees` folder of the common dir its `commondir` names. Anything
/// else — a symlinked `.git`, a `.git` file naming another repository's git
/// dir, an entry made up or symlinked in from elsewhere, a submodule — gives
/// None.
fn repository(tree: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let dot_git = tree.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;
    if meta.is_dir() {
        return Some((dot_git.canonicalize().ok()?, Some(tree.to_path_buf())));
    }
    if !meta.is_file() {
        return None;
    }
    let entry = gitdir_of(&dot_git)?;
    let rel = std::fs::read_to_string(entry.join("commondir")).ok()?;
    let common = entry.join(rel.trim()).canonicalize().ok()?;
    if linked_tree(&entry, &common)? != tree {
        return None;
    }
    // The main tree's own `.git` must be that very folder (a bare repository has none).
    let main = common.parent().filter(|m| {
        let git = m.join(".git");
        std::fs::symlink_metadata(&git).is_ok_and(|g| g.is_dir()) && git.canonicalize().is_ok_and(|g| g == common)
    });
    Some((common.clone(), main.map(Path::to_path_buf)))
}

/// The canonical folder a `.git` file's `gitdir: <path>` line names (a
/// relative path starts at the file's folder).
fn gitdir_of(git_file: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(git_file).ok()?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    git_file.parent()?.join(target).canonicalize().ok()
}

/// The working tree a `worktrees/<name>` entry of the canonical `common` git
/// dir lists, while the resolved entry still sits right in `common/worktrees`
/// and the tree's `.git` points back at it. Without the first check any folder
/// holding a `gitdir` (made up, or symlinked in from another repository) could
/// name any tree. Its `gitdir` holds the tree's `.git` path, absolute or
/// relative to the entry (`worktree.useRelativePaths`).
fn linked_tree(entry: &Path, common: &Path) -> Option<PathBuf> {
    let entry = entry.canonicalize().ok()?;
    if entry.parent() != Some(common.join("worktrees").as_path()) {
        return None;
    }
    let text = std::fs::read_to_string(entry.join("gitdir")).ok()?;
    let tree = entry.join(text.trim()).parent()?.canonicalize().ok()?;
    (gitdir_of(&tree.join(".git"))? == entry).then_some(tree)
}

#[cfg(test)]
mod tests {
    use super::super::{read_within, stat_within, write_within};
    use super::*;
    use crate::remote::fs_policy::{RemoteFs, Roots};
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// `<tmp>/puppeteer-wt-<uuid>/` with `repo/` (one commit, `a.txt`), its
    /// linked worktree `wt/` holding `wt/report.md`, and an unrelated repo `other/`.
    fn fixture() -> PathBuf {
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!("puppeteer-wt-{}", uuid::Uuid::new_v4()));
        for name in ["repo", "other"] {
            let dir = base.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("a.txt"), name).unwrap();
            sh(&dir, &["init", "-q"]);
            sh(&dir, &["add", "."]);
            sh(&dir, &["commit", "-qm", "init"]);
        }
        sh(&base.join("repo"), &["worktree", "add", "-q", "-b", "side", "../wt"]);
        std::fs::write(base.join("wt/report.md"), "report").unwrap();
        base
    }

    #[test]
    fn a_linked_worktree_and_the_main_tree_reach_each_other() {
        let base = fixture();
        let (repo, wt) = (base.join("repo"), base.join("wt"));
        assert!(WorkTrees::new(&repo).allows(&wt.join("report.md")));
        assert!(WorkTrees::new(&wt).allows(&repo.join("a.txt")));
        // A project in a subfolder of the repository reaches the same trees.
        std::fs::create_dir(repo.join("sub")).unwrap();
        assert!(WorkTrees::new(&repo.join("sub")).allows(&wt.join("report.md")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn another_repository_or_no_repository_allows_nothing() {
        let base = fixture();
        let (repo, plain) = (base.join("repo"), base.join("plain"));
        std::fs::create_dir(&plain).unwrap();
        let trees = WorkTrees::new(&repo);
        assert!(!trees.allows(&base.join("other/a.txt")));
        assert!(!trees.allows(&base.join("plain")));
        assert!(!trees.allows(&base));
        assert!(!WorkTrees::new(&plain).allows(&repo.join("a.txt")));
        assert!(list(&plain).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A worktree deleted without `git worktree prune`, then a plain folder
    /// recreated at its place, and an entry forged to list a folder whose `.git`
    /// doesn't point back: none of them is a tree.
    #[test]
    fn a_stale_or_forged_entry_is_not_a_tree() {
        let base = fixture();
        let repo = base.join("repo");
        sh(&repo, &["worktree", "add", "-q", "-b", "gone", "../gone"]);
        std::fs::remove_dir_all(base.join("gone")).unwrap();
        assert_eq!(list(&repo), [repo.clone(), base.join("wt")]);
        std::fs::create_dir(base.join("gone")).unwrap();
        std::fs::write(base.join("gone/x.txt"), "x").unwrap();
        assert!(!WorkTrees::new(&repo).allows(&base.join("gone/x.txt")));

        let forged = repo.join(".git/worktrees/forged");
        std::fs::create_dir_all(&forged).unwrap();
        std::fs::write(forged.join("gitdir"), format!("{}\n", base.join("other/.git").display())).unwrap();
        assert!(!WorkTrees::new(&repo).allows(&base.join("other/a.txt")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A `.git` that doesn't belong both ways adds nothing: a file naming
    /// another repository's git dir, one naming a real worktree entry that
    /// lists another folder, and (unix) a symlink to another repository's `.git`.
    #[test]
    fn a_planted_dot_git_reaches_nothing() {
        let base = fixture();
        let other = base.join("other");
        let planted = [
            format!("gitdir: {}\n", other.join(".git").display()),
            format!("gitdir: {}\n", base.join("repo/.git/worktrees/wt").display()),
        ];
        for (i, text) in planted.iter().enumerate() {
            let proj = base.join(format!("proj{i}"));
            std::fs::create_dir(&proj).unwrap();
            std::fs::write(proj.join(".git"), text).unwrap();
            assert!(list(&proj).is_empty(), "{text}");
            assert!(!WorkTrees::new(&proj).allows(&other.join("a.txt")), "{text}");
            assert!(!WorkTrees::new(&proj).allows(&base.join("repo/a.txt")), "{text}");
        }
        #[cfg(unix)]
        {
            let proj = base.join("linked");
            std::fs::create_dir(&proj).unwrap();
            std::os::unix::fs::symlink(other.join(".git"), proj.join(".git")).unwrap();
            assert!(list(&proj).is_empty());
            assert!(!WorkTrees::new(&proj).allows(&other.join("a.txt")));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An entry must sit in the `worktrees` folder of the common dir it names:
    /// neither a made-up entry inside the project nor a real worktree whose
    /// entry's `commondir` was rewritten reaches another repository.
    #[test]
    fn an_entry_outside_its_common_dir_reaches_nothing() {
        let base = fixture();
        let other = base.join("other");
        let proj = base.join("proj");
        std::fs::create_dir_all(proj.join("fake")).unwrap();
        std::fs::write(proj.join(".git"), format!("gitdir: {}\n", proj.join("fake").display())).unwrap();
        std::fs::write(proj.join("fake/gitdir"), format!("{}\n", proj.join(".git").display())).unwrap();
        std::fs::write(proj.join("fake/commondir"), format!("{}\n", other.join(".git").display())).unwrap();
        assert!(list(&proj).is_empty());
        assert!(!WorkTrees::new(&proj).allows(&other.join("a.txt")));

        let wt = base.join("wt");
        std::fs::write(base.join("repo/.git/worktrees/wt/commondir"), format!("{}\n", other.join(".git").display())).unwrap();
        assert!(list(&wt).is_empty());
        assert!(!WorkTrees::new(&wt).allows(&other.join("a.txt")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Symlinks into another repository's `worktrees`, one entry or the whole
    /// folder, list none of its worktrees, from the main tree or a linked one.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_entry_or_worktrees_folder_reaches_nothing() {
        use std::os::unix::fs::symlink;
        let base = fixture();
        let (repo, wt, other) = (base.join("repo"), base.join("wt"), base.join("other"));
        sh(&other, &["worktree", "add", "-q", "-b", "side", "../otherwt"]);
        let foreign = base.join("otherwt/a.txt");

        symlink(other.join(".git/worktrees/otherwt"), repo.join(".git/worktrees/evil")).unwrap();
        for root in [&repo, &wt] {
            assert!(!WorkTrees::new(root).allows(&foreign), "{}", root.display());
            assert!(WorkTrees::new(root).allows(&repo.join("a.txt")), "{}", root.display());
        }
        std::fs::remove_file(repo.join(".git/worktrees/evil")).unwrap();

        // The whole folder, swapped for another repository's.
        let own = base.join("own-worktrees");
        std::fs::rename(repo.join(".git/worktrees"), &own).unwrap();
        symlink(other.join(".git/worktrees"), repo.join(".git/worktrees")).unwrap();
        for root in [&repo, &wt] {
            assert!(!WorkTrees::new(root).allows(&foreign), "{}", root.display());
        }
        // A repository's own `worktrees` moved behind a symlink: closed both ways.
        std::fs::remove_file(repo.join(".git/worktrees")).unwrap();
        symlink(&own, repo.join(".git/worktrees")).unwrap();
        assert!(!WorkTrees::new(&repo).allows(&wt.join("report.md")));
        assert!(!WorkTrees::new(&wt).allows(&repo.join("a.txt")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The trees are listed once per call: a worktree removed after the first
    /// check still counts for the rest of that call.
    #[test]
    fn the_trees_are_listed_once() {
        let base = fixture();
        let repo = base.join("repo");
        let trees = WorkTrees::new(&repo);
        assert!(trees.allows(&base.join("wt/report.md")));
        sh(&repo, &["worktree", "remove", "--force", "../wt"]);
        assert!(trees.allows(&base.join("wt/report.md")));
        assert!(!WorkTrees::new(&repo).allows(&base.join("wt/report.md")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn read_stat_and_write_reach_a_file_in_the_worktree() {
        let base = fixture();
        let repo = base.join("repo");
        let repo_s = repo.to_str().unwrap();
        let file = base.join("wt/report.md").to_string_lossy().into_owned();
        assert_eq!(read_within(repo_s, &file, None).unwrap().content, "report");
        assert_eq!(stat_within(repo_s, &[file.clone()], None).unwrap(), [true]);
        write_within(repo_s, &file, "edited", None).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "edited");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The probe a Session uses to choose its root, `stat_paths(worktree, [".git"])`:
    /// yes for the local UI, no for a remote desktop when the worktree sits in
    /// the app's data folder (where workers' worktrees live), so that caller
    /// keeps reading from the Project.
    #[test]
    fn the_worktree_probe_answers_no_to_a_remote_caller_in_app_data() {
        let base = fixture();
        let (repo, app_data) = (base.join("repo"), base.join("app-data"));
        std::fs::create_dir_all(app_data.join("worktrees")).unwrap();
        sh(&repo, &["worktree", "add", "-q", "-b", "w1", "../app-data/worktrees/w1"]);
        let wt = app_data.join("worktrees/w1");
        let wt_s = wt.to_str().unwrap();
        let probe = [".git".to_string()];
        assert_eq!(stat_within(wt_s, &probe, None).unwrap(), [true]);
        let roots = Roots { writable: vec![base.clone(), repo.clone()], ..Roots::default() };
        let secrets = crate::remote::guard::SecretPaths::new(Some(&base), Some(&app_data));
        let policy = RemoteFs::new(roots, Some(&base), secrets);
        assert_eq!(stat_within(wt_s, &probe, Some(&policy)).unwrap(), [false]);
        // The Project it falls back to stays readable.
        assert_eq!(stat_within(repo.to_str().unwrap(), &["a.txt".to_string()], Some(&policy)).unwrap(), [true]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A remote desktop allowed only the repository can't reach its worktree.
    #[test]
    fn a_remote_caller_does_not_reach_the_worktree() {
        let base = fixture();
        let repo = base.join("repo");
        let repo_s = repo.to_str().unwrap();
        let file = base.join("wt/report.md").to_string_lossy().into_owned();
        let roots = Roots { writable: vec![repo.clone()], ..Roots::default() };
        let policy = RemoteFs::new(roots, None, crate::remote::guard::SecretPaths::new(None, None));
        assert!(read_within(repo_s, &file, Some(&policy)).unwrap_err().contains("remote desktop"));
        assert_eq!(stat_within(repo_s, &[file.clone()], Some(&policy)).unwrap(), [false]);
        assert!(write_within(repo_s, &file, "PWNED", Some(&policy)).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "report");
        let _ = std::fs::remove_dir_all(&base);
    }
}
