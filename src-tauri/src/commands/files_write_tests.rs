//! Where the file viewer's editor may save: the project, its worktrees and the
//! system temp dir, never the rest of HOME (reads keep the wider preview roots).

use super::*;

/// A fresh, empty folder under the system temp dir.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-write-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The file sits in a throwaway folder inside the real HOME, not in a fake HOME:
/// `home_dir()` reads the process-wide `HOME`, and setting it here would race
/// every other test thread that reads it. The project lives in that folder too,
/// outside temp, so the project root itself (not the temp root) must allow its
/// own save.
#[test]
fn a_file_in_home_outside_the_project_is_not_written() {
    let Some(home) = crate::home::home_dir() else {
        eprintln!("skip: no home folder in this environment");
        return;
    };
    let tests = home.join(".cache").join("puppeteer-tests");
    let dir = tests.join(uuid::Uuid::new_v4().to_string());
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("skip: cannot create {}: {e}", dir.display());
        return;
    }
    let file = dir.join("h.txt");
    std::fs::write(&file, "keep").unwrap();
    // HOME inside the system temp dir (some sandboxes) is a write root anyway.
    if temp_root_allows(&file.canonicalize().unwrap()) {
        eprintln!("skip: HOME is under the system temp dir");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("p.txt"), "old").unwrap();
    // HOME itself a git working tree (a dotfiles repo): its worktree is a write root.
    if !worktrees::list(&project.canonicalize().unwrap()).is_empty() {
        eprintln!("skip: HOME is inside a git working tree");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    let res = write_within(project.to_str().unwrap(), file.to_str().unwrap(), "x");
    let own = write_within(project.to_str().unwrap(), "p.txt", "new");
    let after = (std::fs::read_to_string(&file), std::fs::read_to_string(project.join("p.txt")));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir(&tests);

    assert_eq!(res, Err("Refusing to write a file outside the project".to_string()));
    assert_eq!(after.0.unwrap(), "keep");
    assert_eq!(own, Ok(()));
    assert_eq!(after.1.unwrap(), "new");
}

#[test]
fn files_in_the_project_and_in_temp_are_still_written() {
    let project = scratch("project");
    let outside = scratch("outside");
    std::fs::write(project.join("p.txt"), "old").unwrap();
    std::fs::write(outside.join("t.txt"), "old").unwrap();
    let temp_file = outside.join("t.txt");

    let in_project = write_within(project.to_str().unwrap(), "p.txt", "new");
    let in_temp = write_within(project.to_str().unwrap(), temp_file.to_str().unwrap(), "new");
    let after = (std::fs::read_to_string(project.join("p.txt")), std::fs::read_to_string(&temp_file));
    let _ = std::fs::remove_dir_all(&project);
    let _ = std::fs::remove_dir_all(&outside);

    assert_eq!(in_project, Ok(()));
    assert_eq!(in_temp, Ok(()));
    assert_eq!(after.0.unwrap(), "new");
    assert_eq!(after.1.unwrap(), "new");
}
