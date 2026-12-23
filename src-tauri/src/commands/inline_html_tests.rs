use super::*;
use crate::data_root::test_support::TempTree;

const RUN: &str = "0b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";

/// A Legacy root and a project folder in `tree`.
fn legacy(tree: &TempTree) -> (DataRoot, PathBuf) {
    let project = tree.path().join("p");
    std::fs::create_dir_all(&project).unwrap();
    (DataRoot::legacy(tree.path().join("app-data")), project)
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn the_page_lands_in_the_run_s_inline_html_folder_named_by_its_hash() {
    let tree = TempTree::new("inline-html");
    let (root, project) = legacy(&tree);
    let html = "<!doctype html><p>chart</p>";
    let path = write_in(&root, &project, RUN, html).unwrap();
    let dir = root.run_dir(&project, RUN).join(INLINE_HTML_DIR);
    assert_eq!(path, dir.join(file_name(html)));
    let name = path.file_name().unwrap().to_str().unwrap();
    let stem = name.strip_suffix(".html").unwrap();
    assert_eq!(stem.len(), 16, "{name}");
    assert!(stem.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{name}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), with_csp(html));
}

#[test]
fn home_writes_into_the_root_s_run_folder() {
    let tree = TempTree::new("inline-html-home");
    let project = tree.path().join("p");
    std::fs::create_dir_all(&project).unwrap();
    let root = DataRoot::home(tree.path().join("home"), tree.path().join("app-data"));
    let path = write_in(&root, &project, RUN, "<p>x</p>").unwrap();
    assert!(path.starts_with(tree.path().join("home").join("runs").join(RUN).join(INLINE_HTML_DIR)), "{path:?}");
    assert!(!project.join(".puppeteer").exists());
}

#[test]
fn the_same_page_twice_is_one_file() {
    let tree = TempTree::new("inline-html-dedupe");
    let (root, project) = legacy(&tree);
    let first = write_in(&root, &project, RUN, "<p>same</p>").unwrap();
    let second = write_in(&root, &project, RUN, "<p>same</p>").unwrap();
    assert_eq!(first, second);
    let dir = first.parent().unwrap();
    assert_eq!(entries(dir), [file_name("<p>same</p>")]);
    write_in(&root, &project, RUN, "<p>other</p>").unwrap();
    assert_eq!(entries(dir).len(), 2);
}

#[test]
fn exactly_two_mib_is_accepted_one_byte_more_writes_nothing() {
    let tree = TempTree::new("inline-html-size");
    let (root, project) = legacy(&tree);
    let over = "a".repeat(MAX_INLINE_HTML_BYTES + 1);
    assert_eq!(write_in(&root, &project, RUN, &over), Err(Refusal::TooLarge));
    assert!(!root.run_dir(&project, RUN).exists(), "nothing created for a refused page");
    // Counted in UTF-8 bytes, not chars: a third as many chars, one byte over.
    let wide = format!("{}abc", "€".repeat(MAX_INLINE_HTML_BYTES / 3));
    assert_eq!(wide.len(), MAX_INLINE_HTML_BYTES + 1);
    assert_eq!(write_in(&root, &project, RUN, &wide), Err(Refusal::TooLarge));
    assert!(!root.run_dir(&project, RUN).exists());
    let exact = "a".repeat(MAX_INLINE_HTML_BYTES);
    let path = write_in(&root, &project, RUN, &exact).unwrap();
    assert!(path.is_file());
}

#[test]
fn a_run_id_that_is_no_run_id_is_refused() {
    let tree = TempTree::new("inline-html-ids");
    let (root, project) = legacy(&tree);
    let absolute = tree.path().join("abs").to_string_lossy().into_owned();
    for id in ["../x", "..", "", "zz-not-hex-zzzz", absolute.as_str(), "0b7c1d2e/../../x", "0b7c1d2e\\..\\x"] {
        assert_eq!(write_in(&root, &project, id, "<p>x</p>"), Err(Refusal::InvalidRun), "{id}");
    }
    assert!(!project.join(".puppeteer").exists());
    assert!(!tree.path().join("abs").exists());
}

#[test]
fn the_page_goes_with_its_run_folder() {
    let tree = TempTree::new("inline-html-delete");
    let (root, project) = legacy(&tree);
    let path = write_in(&root, &project, RUN, "<p>x</p>").unwrap();
    // A run delete / purge removes `run_dir(project path, id)` (commands/runs/trash_ops.rs).
    let run_dir = root.run_dir(&project, RUN);
    assert!(path.starts_with(&run_dir), "{path:?}");
    std::fs::remove_dir_all(&run_dir).unwrap();
    assert!(!run_dir.join(INLINE_HTML_DIR).exists());
}

#[test]
fn the_policy_comes_first_after_the_doctype() {
    let meta = format!("<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{INLINE_HTML_CSP}\">");
    // No doctype: the policy is the first thing in the file.
    assert_eq!(with_csp("<script>x()</script>"), format!("{meta}<script>x()</script>"));
    assert_eq!(with_csp(""), meta);
    // A doctype keeps its place (standards mode), the policy right after it.
    assert_eq!(with_csp("<!DOCTYPE html><p>a</p>"), format!("<!DOCTYPE html>{meta}<p>a</p>"));
    let odd = "\u{feff}  \n<!doctype HTML>\n<html><script>x()</script>";
    assert_eq!(with_csp(odd), format!("\u{feff}  \n<!doctype HTML>{meta}\n<html><script>x()</script>"));
    // Only one BOM and ASCII whitespace come before a doctype for the parser;
    // anything else opens <body>, so the policy must come before it.
    for lead in ["\u{a0}", "\u{b}", "\u{feff}\u{feff}", "\u{2003}", "\u{3000}", "\u{85}"] {
        let page = format!("{lead}<!doctype html><script>fetch('https://example.com')</script>");
        assert_eq!(with_csp(&page), format!("{meta}{page}"), "{lead:?}");
    }
    // Text that only looks like a doctype later on is the page's own.
    assert_eq!(with_csp("<p>a</p><!doctype html>"), format!("{meta}<p>a</p><!doctype html>"));
    assert_eq!(with_csp("<!doc"), format!("{meta}<!doc"));
}

#[test]
fn the_policy_blocks_network_files_and_forms() {
    let csp = INLINE_HTML_CSP;
    for directive in ["default-src 'none'", "connect-src 'none'", "form-action 'none'", "frame-src 'none'", "base-uri 'none'", "object-src 'none'", "worker-src 'none'"] {
        assert!(csp.contains(directive), "{directive}");
    }
    for banned in ["'self'", "asset:", "http", "*", "ipc"] {
        assert!(!csp.contains(banned), "{banned} in {csp}");
    }
    // The written file carries it before any byte of the page.
    let tree = TempTree::new("inline-html-csp");
    let (root, project) = legacy(&tree);
    let page = "<script>fetch('https://example.com')</script>";
    let written = std::fs::read_to_string(write_in(&root, &project, RUN, page).unwrap()).unwrap();
    let policy_at = written.find("Content-Security-Policy").unwrap();
    assert!(policy_at < written.find(page).unwrap());
    assert!(written.ends_with(page));
}

#[test]
fn write_inline_html_is_not_a_remote_action() {
    use crate::remote::command::is_allowed_action;
    assert!(!is_allowed_action("write_inline_html"));
}

#[cfg(unix)]
#[test]
fn a_symlinked_run_or_pages_folder_is_refused_and_nothing_written_outside() {
    use std::os::unix::fs::symlink;
    let tree = TempTree::new("inline-html-link");
    let (root, project) = legacy(&tree);
    let out = tree.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let runs = root.runs_dir(&project);
    std::fs::create_dir_all(&runs).unwrap();
    // The run folder is a link.
    symlink(&out, runs.join(RUN)).unwrap();
    assert_eq!(write_in(&root, &project, RUN, "<p>x</p>"), Err(Refusal::Refused));
    assert!(entries(&out).is_empty(), "nothing created in the link's target");
    // The pages folder is a link.
    let other = "9a8b7c6d-0000-4000-8000-000000000000";
    std::fs::create_dir_all(runs.join(other)).unwrap();
    symlink(&out, runs.join(other).join(INLINE_HTML_DIR)).unwrap();
    assert_eq!(write_in(&root, &project, other, "<p>x</p>"), Err(Refusal::Refused));
    assert!(entries(&out).is_empty());
}

#[cfg(unix)]
#[test]
fn a_link_planted_at_the_page_name_is_replaced_not_followed() {
    use std::os::unix::fs::symlink;
    let tree = TempTree::new("inline-html-planted");
    let (root, project) = legacy(&tree);
    let html = "<p>x</p>";
    let dir = root.run_dir(&project, RUN).join(INLINE_HTML_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let target = tree.path().join("secret.txt");
    std::fs::write(&target, b"keep").unwrap();
    symlink(&target, dir.join(file_name(html))).unwrap();
    let path = write_in(&root, &project, RUN, html).unwrap();
    let meta = std::fs::symlink_metadata(&path).unwrap();
    assert!(meta.file_type().is_file(), "a regular file now");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), with_csp(html));
    assert_eq!(std::fs::read(&target).unwrap(), b"keep", "the link's target untouched");
}
