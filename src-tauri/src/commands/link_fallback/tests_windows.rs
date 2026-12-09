//! The fallbacks on a real Windows file system, forced with
//! `symlink_allowed = false` so they run on an admin CI runner too.

use super::{create_link_with, LinkMade};
use crate::commands::project_links::{at_dest, ensure_symlink, no_copies, remove_installed, remove_link, AtDest, Linked};
use crate::storage_cleanup::fs_safe::remove_under;
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-fallback-{name}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A library folder with one file, and an empty project folder beside it.
fn library_and_project(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let base = tmp(name);
    let source = base.join("library").join("skill");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("SKILL.md"), "skill").unwrap();
    let project = base.join("project");
    fs::create_dir_all(&project).unwrap();
    (base, source, project)
}

#[test]
fn a_folder_becomes_a_junction_that_reads_back_as_its_target() {
    let (base, source, project) = library_and_project("junction");
    let dest = project.join("skill");
    assert_eq!(create_link_with(&source, &dest, false, true), Ok(LinkMade::Junction));
    assert!(fs::symlink_metadata(&dest).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_link(&dest).unwrap(), source);
    assert_eq!(fs::read_to_string(dest.join("SKILL.md")).unwrap(), "skill");
    assert_eq!(at_dest(&project, &dest, &source), AtDest::OwnLink);
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn applying_again_keeps_the_same_junction() {
    let (base, source, project) = library_and_project("junction-again");
    let dest = project.join("skill");
    create_link_with(&source, &dest, false, true).unwrap();
    let made_at = fs::symlink_metadata(&dest).unwrap().created().unwrap();
    assert_eq!(ensure_symlink(&project, &dest, &source, no_copies), Ok(Linked::Yes));
    assert_eq!(fs::symlink_metadata(&dest).unwrap().created().unwrap(), made_at);
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn removing_a_junction_keeps_the_target_files() {
    let (base, source, project) = library_and_project("junction-remove");
    let dest = project.join("skill");
    create_link_with(&source, &dest, false, true).unwrap();
    remove_link(&dest).unwrap();
    assert!(fs::symlink_metadata(&dest).is_err());
    assert!(source.join("SKILL.md").exists());
    create_link_with(&source, &dest, false, true).unwrap();
    remove_installed(&project, &dest, &source, no_copies).unwrap();
    assert!(fs::symlink_metadata(&dest).is_err());
    assert!(source.join("SKILL.md").exists());
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn the_cleanup_removes_a_junction_as_a_link() {
    let (base, source, project) = library_and_project("junction-cleanup");
    let dest = project.join("skill");
    create_link_with(&source, &dest, false, true).unwrap();
    remove_under(&project, &dest).unwrap();
    assert!(fs::symlink_metadata(&dest).is_err());
    assert!(source.join("SKILL.md").exists());
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_dangling_junction_is_repointed() {
    let (base, source, project) = library_and_project("junction-dangling");
    let gone = base.join("library").join("gone");
    fs::create_dir_all(&gone).unwrap();
    let dest = project.join("skill");
    create_link_with(&gone, &dest, false, true).unwrap();
    fs::remove_dir_all(&gone).unwrap();
    assert_eq!(ensure_symlink(&project, &dest, &source, no_copies), Ok(Linked::Yes));
    assert_eq!(fs::read_to_string(dest.join("SKILL.md")).unwrap(), "skill");
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_file_on_the_same_volume_becomes_a_hard_link() {
    let (base, source, project) = library_and_project("hardlink");
    let file = source.join("SKILL.md");
    let dest = project.join("SKILL.md");
    assert_eq!(create_link_with(&file, &dest, false, true), Ok(LinkMade::HardLink));
    assert!(!fs::symlink_metadata(&dest).unwrap().file_type().is_symlink());
    assert_eq!(ensure_symlink(&project, &dest, &file, no_copies), Ok(Linked::Yes));
    remove_link(&dest).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "skill");
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_file_on_another_volume_is_copied_with_a_note() {
    let (base, source, project) = library_and_project("copy");
    let file = source.join("SKILL.md");
    let dest = project.join("SKILL.md");
    let made = create_link_with(&file, &dest, false, false).unwrap();
    let LinkMade::Copied { note } = made else { panic!("expected a copy, got {made:?}") };
    assert!(note.contains("edits to the source are not followed"), "{note}");
    // A current copy is Puppeteer's: applying again leaves it, nothing is backed up.
    assert_eq!(ensure_symlink(&project, &dest, &file, no_copies), Ok(Linked::Yes));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "skill");
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_symlink_is_still_tried_first() {
    let (base, source, project) = library_and_project("symlink-first");
    let dest = project.join("skill");
    match create_link_with(&source, &dest, true, true).unwrap() {
        LinkMade::Symlink | LinkMade::Junction => assert_eq!(fs::read_link(&dest).unwrap(), source),
        other => panic!("a folder is never {other:?}"),
    }
    fs::remove_dir_all(&base).unwrap();
}
