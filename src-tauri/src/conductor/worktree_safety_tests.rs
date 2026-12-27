//! The startup sweep and storage cleanup check worker worktrees unasked: a
//! repository's own config must not run a program there, and a worktree whose
//! commits only its `HEAD` holds must not be removed.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

/// A temp git repo with one commit and a worker worktree `w1`; removed on drop.
struct Fx {
    dir: PathBuf,
    project: PathBuf,
    wt: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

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

fn fixture() -> Fx {
    let dir = std::env::temp_dir().join(format!("puppeteer-wt-safe-{}", uuid::Uuid::new_v4()));
    let project = dir.join("repo");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), "a").unwrap();
    sh(&project, &["init", "-q"]);
    sh(&project, &["add", "."]);
    sh(&project, &["commit", "-qm", "init"]);
    let wt = create(&project, &dir.join("worktrees"), "w1").unwrap().unwrap();
    Fx { dir, project, wt }
}

#[cfg(unix)]
#[test]
fn fsmonitor_named_by_the_repo_never_runs_while_checking_a_worktree() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    let marker = f.dir.join("fsmonitor.ran");
    let script = f.dir.join("fsmonitor.sh");
    std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    sh(&f.project, &["config", "core.fsmonitor", &script.to_string_lossy()]);

    assert!(!has_unsaved_work(&f.wt));
    assert!(!marker.exists(), "the repository's fsmonitor ran");
}

#[test]
fn a_detached_head_with_commits_no_ref_holds_is_unsaved_work() {
    let f = fixture();
    sh(&f.wt, &["checkout", "-q", "--detach"]);
    std::fs::write(f.wt.join("b.txt"), "b").unwrap();
    sh(&f.wt, &["add", "."]);
    sh(&f.wt, &["commit", "-qm", "detached work"]);

    assert!(has_unsaved_work(&f.wt));
}

#[test]
fn a_detached_head_already_on_a_branch_is_not_unsaved_work() {
    let f = fixture();
    sh(&f.wt, &["checkout", "-q", "--detach"]);
    // Only the project's own branch still holds the worktree's `HEAD`.
    sh(&f.project, &["branch", "-D", &branch_for("w1")]);

    assert!(!has_unsaved_work(&f.wt));
}

/// Any ref keeps a commit from `git gc`, so the worktree can go.
#[test]
fn a_tag_or_a_stash_alone_keeps_a_detached_head_reachable() {
    let keeps: [&[&str]; 2] = [&["tag", "kept"], &["stash", "-q"]];
    for keep in keeps {
        let f = fixture();
        sh(&f.wt, &["checkout", "-q", "--detach"]);
        std::fs::write(f.wt.join("b.txt"), "b").unwrap();
        sh(&f.wt, &["add", "."]);
        sh(&f.wt, &["commit", "-qm", "detached work"]);
        if keep[0] == "stash" {
            // Something to stash: the stash's commits sit on top of `HEAD`.
            std::fs::write(f.wt.join("b.txt"), "changed").unwrap();
        }
        sh(&f.wt, keep);

        assert!(!has_unsaved_work(&f.wt), "{keep:?}");
    }
}

#[test]
fn an_unborn_head_counts_as_unsaved() {
    let f = fixture();
    sh(&f.wt, &["checkout", "-q", "--orphan", "fresh"]);
    sh(&f.wt, &["rm", "-rfq", "."]);

    assert!(has_unsaved_work(&f.wt));
}

#[test]
fn a_worktree_whose_filter_cannot_be_turned_off_counts_as_unsaved() {
    for name in [&b"a=b"[..], b"\xff"] {
        let f = fixture();
        let config = f.project.join(".git").join("config");
        let mut text = std::fs::read(&config).unwrap();
        text.extend([&b"[filter \""[..], name, b"\"]\n\tclean = x\n"].concat());
        std::fs::write(&config, text).unwrap();

        assert!(has_unsaved_work(&f.wt), "{}", name.escape_ascii());
    }
}

#[test]
fn worktree_git_calls_go_through_the_safe_config() {
    let source = include_str!("worktree.rs").replace("\r\n", "\n");
    let production = &source[..source.find("#[cfg(test)]").unwrap()];
    let own: Vec<usize> = production.match_indices("Command::new(\"git\")").map(|(at, _)| at).collect();
    assert_eq!(own.len(), 1, "own git commands outside the safe config: {own:?}");
    // Only the merge and the rescue commit before it keep the user's config (hooks, filters): they
    // write history the user keeps.
    let start = production.find("fn git_as_user").expect("fn git_as_user");
    let end = start + production[start..].find("\n}\n").unwrap();
    assert!((start..end).contains(&own[0]), "the only own git command is in git_as_user");
}

/// The rescue commit lands on the user's branch, so the repository's own clean
/// filter (git-crypt, git-lfs) must store the file, as the user's `git add` would.
#[test]
fn merge_stores_uncommitted_work_through_the_repository_clean_filter() {
    let f = fixture();
    sh(&f.project, &["config", "user.name", "t"]);
    sh(&f.project, &["config", "user.email", "t@t"]);
    // A git builtin, so the filter runs on Windows too.
    sh(&f.project, &["config", "filter.mark.clean", "git stripspace --comment-lines"]);
    std::fs::write(f.wt.join(".gitattributes"), "*.env filter=mark\n").unwrap();
    std::fs::write(f.wt.join("x.env"), "token=abc\n").unwrap();

    let outcome = merge(&f.project, &f.wt, "w1").unwrap();
    assert!(matches!(outcome, MergeOutcome::Merged { rescued: true, .. }), "{outcome:?}");
    let blob = Command::new("git").arg("-C").arg(&f.project).args(["show", "HEAD:x.env"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&blob.stdout), "# token=abc\n");
}
