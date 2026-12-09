//! On-demand file-system watcher for the VSCode-style file-tree panel.
//!
//! Unlike [`crate::runs::session_watcher`] (which tails the transcript stores for
//! the whole app lifetime), this watcher is **scoped to what the user is actually
//! looking at**: the frontend starts it only while the Files tab is open and feeds
//! it the set of currently expanded+loaded directories. Each directory is watched
//! **non-recursively**, so heavy trees (`node_modules`, build output, …) are never
//! watched unless the user explicitly expands them.
//!
//! On a debounced change it emits `file_tree:changed` with `{ project_path, dir }`
//! (POSIX relative dir, `""` = root). The frontend reloads just that directory's
//! children if it is cached, so external edits (git checkout, another editor, a
//! terminal `mkdir`, …) show up without a manual reload.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// Coalesce the burst of events an editor/tool emits while writing files.
const DEBOUNCE: Duration = Duration::from_millis(400);

/// The OS side of a watch, behind a trait so the bookkeeping is testable
/// without real file-system events.
trait DirWatch {
    fn watch_dir(&mut self, dir: &Path) -> Result<(), String>;
    fn unwatch_dir(&mut self, dir: &Path);
}

impl DirWatch for RecommendedWatcher {
    fn watch_dir(&mut self, dir: &Path) -> Result<(), String> {
        self.watch(dir, RecursiveMode::NonRecursive)
            .map_err(|e| format!("failed to watch {}: {e}", dir.display()))
    }

    fn unwatch_dir(&mut self, dir: &Path) {
        let _ = self.unwatch(dir);
    }
}

/// One project's live watcher: the OS watcher handle, the dirs each window asked
/// for, and the union actually being watched. Several windows can show the same
/// project, so no window may overwrite or tear down another's dirs.
struct ProjectWatcher<W> {
    watcher: W,
    per_window: HashMap<String, HashSet<PathBuf>>,
    watched: HashSet<PathBuf>,
    /// Last failure message already logged, so a repeating failure logs once.
    last_error: Option<String>,
}

/// Dirs to start watching (wanted by some window, not yet watched) and dirs to
/// stop watching (watched, wanted by no window).
fn plan_sync(
    per_window: &HashMap<String, HashSet<PathBuf>>,
    watched: &HashSet<PathBuf>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let union: HashSet<&PathBuf> = per_window.values().flatten().collect();
    let to_watch = union.iter().filter(|d| !watched.contains(**d)).map(|d| (*d).clone()).collect();
    let to_unwatch = watched.iter().filter(|d| !union.contains(d)).cloned().collect();
    (to_watch, to_unwatch)
}

/// True when `error` is a new failure worth logging; updates `last` so the same
/// message is not logged again, and a clean sync (`None`) re-arms it.
fn should_log_error(last: &mut Option<String>, error: Option<&str>) -> bool {
    if last.as_deref() == error {
        return false;
    }
    *last = error.map(str::to_string);
    error.is_some()
}

/// Project path -> its watcher, plus the last watcher-create error per project
/// (no entry exists to hold it, so it is logged once from here); the lock-free
/// logic behind [`FileTreeWatchers`].
struct Registry<W>(HashMap<String, ProjectWatcher<W>>, HashMap<String, String>);

impl<W> Default for Registry<W> {
    fn default() -> Self {
        Self(HashMap::new(), HashMap::new())
    }
}

impl<W: DirWatch> Registry<W> {
    /// Record `window`'s desired dirs for `project` and sync the watcher to the
    /// union over all windows. A dir that fails to watch does not stop the others;
    /// the failures come back as one `Err` after the sync.
    fn set(
        &mut self,
        project: &str,
        window: &str,
        desired: HashSet<PathBuf>,
        make: impl FnOnce() -> Result<W, String>,
    ) -> Result<(), String> {
        if !self.0.contains_key(project) {
            let watcher = match make() {
                Ok(w) => {
                    self.1.remove(project);
                    w
                }
                Err(e) => {
                    let mut last = self.1.get(project).cloned();
                    if should_log_error(&mut last, Some(&e)) {
                        tracing::warn!(event = "file_tree_watch_failed", project = project, error = %e);
                    }
                    self.1.extend(last.map(|l| (project.to_string(), l)));
                    return Err(e);
                }
            };
            self.0.insert(
                project.to_string(),
                ProjectWatcher {
                    watcher,
                    per_window: HashMap::new(),
                    watched: HashSet::new(),
                    last_error: None,
                },
            );
        }
        let pw = self.0.get_mut(project).unwrap();
        pw.per_window.insert(window.to_string(), desired);
        let errors = Self::sync(pw);
        let message = (!errors.is_empty()).then(|| errors.join("; "));
        if should_log_error(&mut pw.last_error, message.as_deref()) {
            tracing::warn!(event = "file_tree_watch_failed", project = project, error = %message.as_deref().unwrap_or_default());
        }
        message.map_or(Ok(()), Err)
    }

    /// Drop `window`'s dirs for `project`; the watcher goes with the last window.
    fn stop(&mut self, project: &str, window: &str) {
        let Some(pw) = self.0.get_mut(project) else { return };
        pw.per_window.remove(window);
        Self::finish(&mut self.0, project);
    }

    /// A window went away without stopping: release everything it held.
    fn forget_window(&mut self, window: &str) {
        let projects: Vec<String> = self.0.keys().cloned().collect();
        for project in projects {
            self.stop(&project, window);
        }
    }

    fn finish(map: &mut HashMap<String, ProjectWatcher<W>>, project: &str) {
        let Some(pw) = map.get_mut(project) else { return };
        if pw.per_window.is_empty() {
            map.remove(project);
        } else {
            Self::sync(pw);
        }
    }

    /// Watch/unwatch to match the union. Dirs that failed stay out of `watched`
    /// so the next sync retries them.
    fn sync(pw: &mut ProjectWatcher<W>) -> Vec<String> {
        let (to_watch, to_unwatch) = plan_sync(&pw.per_window, &pw.watched);
        let mut errors = Vec::new();
        for dir in to_watch {
            match pw.watcher.watch_dir(&dir) {
                Ok(()) => {
                    pw.watched.insert(dir);
                }
                Err(e) => errors.push(e),
            }
        }
        for dir in to_unwatch {
            pw.watcher.unwatch_dir(&dir);
            pw.watched.remove(&dir);
        }
        errors.sort();
        errors
    }
}

/// Managed state: at most one watcher per project path, shared by all windows.
#[derive(Default)]
pub struct FileTreeWatchers(Mutex<Registry<RecommendedWatcher>>);

impl FileTreeWatchers {
    /// Release every watch a destroyed window still held.
    pub fn forget_window(&self, label: &str) {
        self.0.lock().unwrap().forget_window(label);
    }
}

/// Start (or update) watching a project's file tree for the calling window.
/// `rel_dirs` is the full set of directories that window's panel shows expanded
/// (POSIX relative, `""` = root); the project watcher covers the union over all
/// windows. Idempotent: safe to call on every expand/collapse. Returns `Err` when
/// a watcher or a directory could not be watched (the rest are still watched).
#[tauri::command]
pub async fn set_file_tree_watch(
    webview: tauri::Webview,
    db: State<'_, crate::db::Db>,
    project_path: String,
    rel_dirs: Vec<String>,
    app: AppHandle,
    state: State<'_, FileTreeWatchers>,
) -> Result<(), String> {
    let root = PathBuf::from(&project_path)
        .canonicalize()
        .map_err(|e| format!("invalid project path: {e}"))?;
    // A remote desktop only watches what it may list.
    let policy = crate::remote::fs_policy::RemoteFs::for_caller(&webview, db.inner()).await?;
    crate::remote::fs_policy::read(policy.as_ref(), &root)?;

    // Resolve the desired dirs, confined to the project root and existing on disk.
    let mut desired: HashSet<PathBuf> = HashSet::new();
    for rel in &rel_dirs {
        let abs = if rel.is_empty() {
            root.clone()
        } else {
            root.join(rel)
        };
        if let Ok(c) = abs.canonicalize() {
            if c.starts_with(&root) && c.is_dir() {
                desired.insert(c);
            }
        }
    }

    let mut map = state.0.lock().unwrap();
    // Lazily create the watcher + its debounce/emit consumer thread on first use.
    map.set(&project_path, webview.label(), desired, || {
        let (tx, rx) = std::sync::mpsc::channel();
        let watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })
        .map_err(|e| format!("failed to create watcher: {e}"))?;
        spawn_consumer(rx, root.clone(), project_path.clone(), app);
        Ok(watcher)
    })
}

/// Stop the calling window's watch of a project's file tree. Called when the Files
/// tab is hidden, the project changes, or the panel unmounts. Other windows on the
/// same project keep receiving changes; dropping the last window's entry drops the
/// watcher, which lets its consumer thread exit (the channel sender goes with it).
#[tauri::command]
pub fn stop_file_tree_watch(
    webview: tauri::Webview,
    project_path: String,
    state: State<'_, FileTreeWatchers>,
) {
    state.0.lock().unwrap().stop(&project_path, webview.label());
}

/// Own the event channel: block for a change, drain a short debounce window, then
/// emit one `file_tree:changed` per affected directory. Exits when the watcher is
/// dropped (sender gone → `recv` errors).
fn spawn_consumer(
    rx: Receiver<notify::Result<notify::Event>>,
    root: PathBuf,
    project_path: String,
    app: AppHandle,
) {
    std::thread::spawn(move || loop {
        let first = match rx.recv() {
            Ok(ev) => ev,
            Err(_) => break, // watcher dropped — stop requested / app shutting down
        };
        let mut dirs: HashSet<String> = HashSet::new();
        collect(first, &root, &mut dirs);
        let deadline = Instant::now() + DEBOUNCE;
        while let Ok(ev) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            collect(ev, &root, &mut dirs);
        }
        for dir in dirs {
            let _ = app.emit(
                "file_tree:changed",
                serde_json::json!({ "project_path": project_path, "dir": dir }),
            );
        }
    });
}

/// Map a watcher event to the relative directories whose listing may have changed.
/// A non-recursive watch reports its children's paths, so the directory to reload
/// is each touched path's parent (relative to the project root, POSIX, `""` = root).
fn collect(res: notify::Result<notify::Event>, root: &Path, out: &mut HashSet<String>) {
    let Ok(event) = res else { return };
    for path in event.paths {
        let Some(parent) = path.parent() else { continue };
        let Ok(rel) = parent.strip_prefix(root) else {
            continue;
        };
        out.insert(rel.to_string_lossy().replace('\\', "/"));
    }
}

#[cfg(test)]
#[path = "file_tree_watcher_tests.rs"]
mod tests;
