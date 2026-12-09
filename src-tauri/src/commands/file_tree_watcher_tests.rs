use super::*;
use std::cell::RefCell;
use std::rc::Rc;

type Log = Rc<RefCell<Vec<String>>>;

/// Records watch/unwatch calls; dirs listed in `fail` refuse to be watched.
struct FakeWatch {
    log: Log,
    fail: HashSet<PathBuf>,
}

impl DirWatch for FakeWatch {
    fn watch_dir(&mut self, dir: &Path) -> Result<(), String> {
        if self.fail.contains(dir) {
            return Err(format!("failed to watch {}: limit", dir.display()));
        }
        self.log.borrow_mut().push(format!("watch {}", dir.display()));
        Ok(())
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        self.log.borrow_mut().push(format!("unwatch {}", dir.display()));
    }
}

fn dirs(names: &[&str]) -> HashSet<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

fn fake(log: &Log, fail: &[&str]) -> Result<FakeWatch, String> {
    Ok(FakeWatch { log: log.clone(), fail: dirs(fail) })
}

fn sorted(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    v.sort();
    v
}

fn watched(reg: &Registry<FakeWatch>, project: &str) -> Vec<PathBuf> {
    sorted(reg.0[project].watched.iter().cloned().collect())
}

#[test]
fn per_window_sets_are_kept_separately() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "a", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    reg.set("p", "b", dirs(&["/p/docs"]), || fake(&log, &[])).unwrap();
    assert_eq!(reg.0["p"].per_window["a"], dirs(&["/p"]));
    assert_eq!(reg.0["p"].per_window["b"], dirs(&["/p/docs"]));
}

#[test]
fn watcher_watches_union_and_unwatches_only_unwanted() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "a", dirs(&["/p", "/p/src"]), || fake(&log, &[])).unwrap();
    reg.set("p", "b", dirs(&["/p/src", "/p/docs"]), || fake(&log, &[])).unwrap();
    // A collapses src: still wanted by B, so it stays; /p is wanted by nobody.
    reg.set("p", "a", dirs(&[]), || fake(&log, &[])).unwrap();
    assert_eq!(watched(&reg, "p"), vec![PathBuf::from("/p/docs"), PathBuf::from("/p/src")]);
    assert!(log.borrow().contains(&"unwatch /p".to_string()));
    assert!(!log.borrow().contains(&"unwatch /p/src".to_string()));
}

#[test]
fn window_b_set_does_not_remove_window_a_dirs() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "a", dirs(&["/p/src"]), || fake(&log, &[])).unwrap();
    reg.set("p", "b", dirs(&["/p/docs"]), || fake(&log, &[])).unwrap();
    assert!(watched(&reg, "p").contains(&PathBuf::from("/p/src")));
    assert!(!log.borrow().iter().any(|l| l.starts_with("unwatch")));
}

#[test]
fn stop_one_window_keeps_other_watching() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "a", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    reg.set("p", "b", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    reg.stop("p", "a");
    assert_eq!(watched(&reg, "p"), vec![PathBuf::from("/p")]);
}

#[test]
fn last_window_stop_drops_entry() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "a", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    reg.stop("p", "a");
    assert!(reg.0.is_empty());
}

#[test]
fn forget_window_removes_entries_and_recomputes_union() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "a", dirs(&["/p", "/p/src"]), || fake(&log, &[])).unwrap();
    reg.set("p", "b", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    reg.set("q", "a", dirs(&["/q"]), || fake(&log, &[])).unwrap();
    reg.forget_window("a");
    assert_eq!(watched(&reg, "p"), vec![PathBuf::from("/p")]);
    assert!(!reg.0.contains_key("q"), "project with no window left is dropped");
    reg.forget_window("b");
    assert!(reg.0.is_empty());
}

#[test]
fn plan_sync_two_callers_overlap_and_empty() {
    let mut pw: HashMap<String, HashSet<PathBuf>> = HashMap::new();
    pw.insert("a".into(), dirs(&["/p", "/p/src"]));
    pw.insert("b".into(), dirs(&["/p/src", "/p/docs"]));
    let (w, u) = plan_sync(&pw, &dirs(&["/p/src", "/old"]));
    assert_eq!(sorted(w), vec![PathBuf::from("/p"), PathBuf::from("/p/docs")]);
    assert_eq!(u, vec![PathBuf::from("/old")]);

    pw.remove("a"); // stop one
    let (w, u) = plan_sync(&pw, &dirs(&["/p", "/p/src", "/p/docs"]));
    assert!(w.is_empty());
    assert_eq!(u, vec![PathBuf::from("/p")]);

    pw.clear(); // empty set
    let (w, u) = plan_sync(&pw, &dirs(&["/p"]));
    assert!(w.is_empty());
    assert_eq!(u, vec![PathBuf::from("/p")]);
}

#[test]
fn failing_dir_is_reported_and_others_watched() {
    let log = Log::default();
    let mut reg = Registry::default();
    let err = reg.set("p", "a", dirs(&["/p", "/p/bad"]), || fake(&log, &["/p/bad"])).unwrap_err();
    assert!(err.contains("/p/bad"), "{err}");
    assert_eq!(watched(&reg, "p"), vec![PathBuf::from("/p")]);
}

#[test]
fn create_failure_returns_err() {
    let mut reg: Registry<FakeWatch> = Registry::default();
    let err = reg.set("p", "a", dirs(&["/p"]), || Err("no inotify".into())).unwrap_err();
    assert_eq!(err, "no inotify");
    assert!(reg.0.is_empty());
}

#[test]
fn create_error_is_remembered_per_project_and_cleared_on_success() {
    let log = Log::default();
    let mut reg: Registry<FakeWatch> = Registry::default();
    reg.set("p", "a", dirs(&["/p"]), || Err("no inotify".into())).unwrap_err();
    reg.set("p", "a", dirs(&["/p"]), || Err("no inotify".into())).unwrap_err();
    assert_eq!(reg.1.get("p").map(String::as_str), Some("no inotify"));
    assert!(!reg.1.contains_key("q"));
    reg.set("p", "a", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    assert!(reg.1.is_empty(), "a successful create re-arms the log");
}

#[test]
fn same_error_logged_once() {
    let mut last = None;
    assert!(should_log_error(&mut last, Some("boom")));
    assert!(!should_log_error(&mut last, Some("boom")));
    assert!(should_log_error(&mut last, Some("other")));
    assert!(!should_log_error(&mut last, None));
    assert!(should_log_error(&mut last, Some("other")), "success re-arms the log");
}

/// Destroyed events carry the window label, and `Webview::label()` is the
/// label the window's webview was built with (tauri-2.11.1
/// `webview/webview_window.rs:104-105` builds `WindowBuilder` and `WebviewBuilder`
/// from the same `label`), so `forget_window(&label)` matches `set(..., webview.label())`.
#[test]
fn window_label_keys_match_between_set_and_forget() {
    let log = Log::default();
    let mut reg = Registry::default();
    reg.set("p", "main", dirs(&["/p"]), || fake(&log, &[])).unwrap();
    reg.forget_window("main");
    assert!(reg.0.is_empty());
}
