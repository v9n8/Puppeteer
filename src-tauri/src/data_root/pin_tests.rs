use super::pin::{mark_notice_seen, pin, PinOutcome};
use super::test_support::{snapshot, TempTree};
use super::*;
use std::fs;

/// `home/Library/Application Support/<this build's id>`, created, with a `data.db` when `db`.
fn legacy_dir(home: &Path, debug: bool, db: bool) -> PathBuf {
    let dir = home.join("Library").join("Application Support").join(LEGACY_IDS[usize::from(debug)]);
    fs::create_dir_all(&dir).unwrap();
    if db {
        fs::write(dir.join("data.db"), b"db").unwrap();
    }
    dir
}

/// A fresh install: no marker, no legacy database; resolved, prepared and pinned.
fn fresh_install(home: &Path, debug: bool) -> (DataRoot, PinOutcome) {
    let legacy = legacy_dir(home, debug, false);
    let root = resolve(Some(home), &legacy, debug);
    assert_eq!(root.layout(), Layout::Home);
    prepare(&root).unwrap();
    let outcome = pin(&root);
    (root, outcome)
}

#[test]
fn a_fresh_install_writes_the_marker() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let (root, outcome) = fresh_install(&home, false);
    assert!(root.root().join(MARKER).is_file());
    assert_eq!(outcome, PinOutcome::default());
}

#[test]
fn a_legacy_database_appearing_later_keeps_home() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let (root, _) = fresh_install(&home, false);
    let legacy = legacy_dir(&home, false, true);
    let again = resolve(Some(&home), &legacy, false);
    assert_eq!(again, DataRoot::home(home.join(RELEASE_ROOT), legacy).with_home(Some(home.clone())));
    assert_eq!(again.root(), root.root());
}

#[test]
fn legacy_beside_offers_the_notice_once() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    fresh_install(&home, false);
    let legacy = legacy_dir(&home, false, true);
    let root = resolve(Some(&home), &legacy, false);

    let first = pin(&root);
    assert_eq!(first.legacy_beside.as_deref(), Some(legacy.as_path()));
    let notice = first.notice.expect("a notice on the first start beside legacy data");
    assert_eq!(notice.legacy_dir, legacy.display().to_string());
    assert_eq!(notice.home_root, root.root().display().to_string());

    mark_notice_seen(root.root()).unwrap();
    // A later start (the flag is on disk): still logged, no notice.
    let later = pin(&resolve(Some(&home), &legacy, false));
    assert_eq!(later.legacy_beside.as_deref(), Some(legacy.as_path()));
    assert_eq!(later.notice, None);
    // Seen twice (two windows, a second instance): still fine.
    mark_notice_seen(root.root()).unwrap();
}

#[test]
fn pinning_touches_nothing_but_the_marker_and_flag() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let legacy = legacy_dir(&home, false, false);
    let root = resolve(Some(&home), &legacy, false);
    prepare(&root).unwrap();
    fs::write(root.root().join("data.db"), b"home db").unwrap();
    fs::write(legacy.join("data.db"), b"legacy db").unwrap();
    fs::write(legacy.join("other.json"), b"{}").unwrap();
    let legacy_before = snapshot(&legacy);
    let home_before = snapshot(root.root());

    let outcome = pin(&root);
    mark_notice_seen(root.root()).unwrap();

    assert!(outcome.notice.is_some());
    assert_eq!(snapshot(&legacy), legacy_before);
    let mut home_after = snapshot(root.root());
    home_after.retain(|(rel, _, _)| rel != Path::new(MARKER) && rel != Path::new(NOTICE_SEEN));
    assert_eq!(home_after, home_before);
    assert!(root.root().join(MARKER).is_file() && root.root().join(NOTICE_SEEN).is_file());
}

#[cfg(unix)]
#[test]
fn a_marker_that_cannot_be_written_does_not_stop_startup() {
    use std::os::unix::fs::PermissionsExt;
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let legacy = legacy_dir(&home, false, false);
    let root = resolve(Some(&home), &legacy, false);
    prepare(&root).unwrap();
    fs::set_permissions(root.root(), fs::Permissions::from_mode(0o500)).unwrap();
    let outcome = pin(&root);
    fs::set_permissions(root.root(), fs::Permissions::from_mode(0o700)).unwrap();

    let error = outcome.pin_error.expect("the failed write is reported");
    assert!(error.contains(&root.root().join(MARKER).display().to_string()), "{error}");
    assert!(!root.root().join(MARKER).exists());
    assert_eq!(root.layout(), Layout::Home);
}

#[test]
fn legacy_layout_and_no_home_pin_nothing() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let legacy = legacy_dir(&home, false, true);
    let before = snapshot(&home);
    for root in [resolve(Some(&home), &legacy, false), resolve(None, &legacy, false)] {
        assert_eq!(root.layout(), Layout::Legacy);
        prepare(&root).unwrap();
        assert_eq!(pin(&root), PinOutcome::default());
    }
    assert_eq!(snapshot(&home), before);
    assert!(!home.join(RELEASE_ROOT).exists());
}

#[test]
fn a_second_pin_is_idempotent() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let (root, _) = fresh_install(&home, false);
    let before = snapshot(root.root());
    assert_eq!(pin(&root), PinOutcome::default());
    assert_eq!(snapshot(root.root()), before);
}

#[test]
fn debug_and_release_pin_their_own_root() {
    let tree = TempTree::new("data-root-pin");
    let home = tree.path().join("home");
    let (root, _) = fresh_install(&home, true);
    assert_eq!(root.root(), home.join(DEBUG_ROOT));
    assert!(home.join(DEBUG_ROOT).join(MARKER).is_file());
    assert!(!home.join(RELEASE_ROOT).exists());
}
