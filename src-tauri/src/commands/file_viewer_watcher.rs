//! Watches the files open in the file viewer, so the viewer can tell the user
//! when the text it shows no longer matches the disk (another editor, a
//! `git checkout`, an agent writing the file).
//!
//! One app-wide OS watcher, created on the first watched file and dropped with
//! the last. Each file's parent directory is watched **non-recursively** and
//! events are kept only when they name a watched file: an editor that saves by
//! writing a temp file and renaming it over the original still counts, while
//! the rest of the directory is ignored. Watches are counted per canonical path,
//! because the same file can be open in several viewers at once.
//!
//! On a debounced change it emits `file_viewer:changed` with `{ path }` (the
//! canonical path `start_file_viewer_watch` returned). The viewer then re-reads
//! the file and compares; nothing is reloaded here.

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

use super::files::{resolve_readable, worktrees::WorkTrees};
use crate::db::Db;
use crate::remote::fs_policy::RemoteFs;

/// Coalesce the burst of events an editor/tool emits while writing a file.
const DEBOUNCE: Duration = Duration::from_millis(400);

const CHANGED_EVENT: &str = "file_viewer:changed";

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

/// Watched files (canonical path → number of viewers showing it) and the
/// watcher, present only while at least one file is watched.
struct Watches<W> {
    watcher: Option<W>,
    files: HashMap<PathBuf, usize>,
}

impl<W> Default for Watches<W> {
    fn default() -> Self {
        Self { watcher: None, files: HashMap::new() }
    }
}

impl<W: DirWatch> Watches<W> {
    /// Count one more viewer of `file`; the first file of a directory starts
    /// watching it, creating the watcher with `make` when there is none.
    fn add(&mut self, file: PathBuf, make: impl FnOnce() -> Result<W, String>) -> Result<(), String> {
        if let Some(count) = self.files.get_mut(&file) {
            *count += 1;
            return Ok(());
        }
        let dir = file.parent().ok_or_else(|| format!("{} has no parent folder", file.display()))?;
        let dir_watched = self.files.keys().any(|f| f.parent() == Some(dir));
        if self.watcher.is_none() {
            self.watcher = Some(make()?);
        }
        if !dir_watched {
            if let Err(e) = self.watcher.as_mut().map_or(Ok(()), |w| w.watch_dir(dir)) {
                if self.files.is_empty() {
                    self.watcher = None;
                }
                return Err(e);
            }
        }
        self.files.insert(file, 1);
        Ok(())
    }

    /// Count one viewer less; the last file of a directory stops watching it,
    /// the last file of all drops the watcher (its consumer thread then ends).
    fn remove(&mut self, file: &Path) {
        let Some(count) = self.files.get_mut(file) else { return };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.files.remove(file);
        if let (Some(dir), Some(watcher)) = (file.parent(), self.watcher.as_mut()) {
            if !self.files.keys().any(|f| f.parent() == Some(dir)) {
                watcher.unwatch_dir(dir);
            }
        }
        if self.files.is_empty() {
            self.watcher = None;
        }
    }

    /// The watched files `event` touches. Access events (open / read / close)
    /// are skipped so the viewer's own re-read never reports itself.
    fn hits(&self, event: &Event) -> Vec<PathBuf> {
        if matches!(event.kind, EventKind::Access(_)) {
            return Vec::new();
        }
        let mut out: Vec<PathBuf> = Vec::new();
        for path in &event.paths {
            if let Some(file) = self.watched_file(path) {
                if !out.contains(&file) {
                    out.push(file);
                }
            }
        }
        out
    }

    /// `path` as a watched file: as reported, or with its folder canonicalized
    /// (the OS may report a folder through another spelling, e.g. a symlink).
    fn watched_file(&self, path: &Path) -> Option<PathBuf> {
        if self.files.contains_key(path) {
            return Some(path.to_path_buf());
        }
        let canonical = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
        self.files.contains_key(&canonical).then_some(canonical)
    }
}

/// Managed state: the one watcher shared by every open viewer.
#[derive(Default)]
pub struct FileViewerWatchers(Arc<Mutex<Watches<RecommendedWatcher>>>);

fn lock<W>(watches: &Mutex<Watches<W>>) -> MutexGuard<'_, Watches<W>> {
    watches.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Start watching one file the viewer shows. Same path rules as
/// `read_project_file`; returns the canonical path, which the frontend passes
/// back to [`stop_file_viewer_watch`] and matches against the event payload.
#[tauri::command]
pub async fn start_file_viewer_watch(
    webview: tauri::Webview,
    db: State<'_, Db>,
    project_path: String,
    file_path: String,
    app: AppHandle,
    state: State<'_, FileViewerWatchers>,
) -> Result<String, String> {
    let policy = RemoteFs::for_caller(&webview, db.inner()).await?;
    let watches = state.0.clone();
    let make = {
        let watches = watches.clone();
        move || new_watcher(watches, app)
    };
    // Resolving lists the git worktrees from disk: keep it off the async runtime.
    let file = tokio::task::spawn_blocking(move || {
        start_watch(&watches, &project_path, &file_path, policy.as_ref(), make)
    })
    .await
    .map_err(|e| format!("join error: {e}"))??;
    Ok(file.to_string_lossy().into_owned())
}

/// Stop one viewer's watch. `path` is what [`start_file_viewer_watch`]
/// returned (a deleted file could not be resolved again); unknown = no-op.
#[tauri::command]
pub fn stop_file_viewer_watch(path: String, state: State<'_, FileViewerWatchers>) {
    lock(&state.0).remove(Path::new(&path));
}

/// The canonical file `read_project_file` would read for these arguments, or
/// why it would refuse.
fn resolve_target(project_path: &str, file_path: &str, policy: Option<&RemoteFs>) -> Result<PathBuf, String> {
    let root = Path::new(project_path)
        .canonicalize()
        .map_err(|e| format!("invalid project path: {e}"))?;
    let file = resolve_readable(&root, file_path, policy, &WorkTrees::new(&root))?;
    if file.is_dir() {
        return Err(format!("{file_path} is a directory, not a file"));
    }
    Ok(file)
}

/// Resolve `file_path` and count one more watch on it. A refused path returns
/// the resolve error and leaves the state untouched.
fn start_watch<W: DirWatch>(
    watches: &Mutex<Watches<W>>,
    project_path: &str,
    file_path: &str,
    policy: Option<&RemoteFs>,
    make: impl FnOnce() -> Result<W, String>,
) -> Result<PathBuf, String> {
    let file = resolve_target(project_path, file_path, policy)?;
    lock(watches).add(file.clone(), make)?;
    Ok(file)
}

fn new_watcher(
    watches: Arc<Mutex<Watches<RecommendedWatcher>>>,
    app: AppHandle,
) -> Result<RecommendedWatcher, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| format!("failed to create watcher: {e}"))?;
    std::thread::spawn(move || {
        run_consumer(rx, watches, DEBOUNCE, |path| {
            let _ = app.emit(CHANGED_EVENT, serde_json::json!({ "path": path.to_string_lossy() }));
        })
    });
    Ok(watcher)
}

/// Own the event channel: block for a change, drain the `debounce` window, then
/// `emit` once per watched file touched. Ends when the watcher is dropped
/// (sender gone → `recv` errors).
fn run_consumer<W: DirWatch>(
    rx: Receiver<notify::Result<Event>>,
    watches: Arc<Mutex<Watches<W>>>,
    debounce: Duration,
    emit: impl Fn(&Path),
) {
    while let Ok(first) = rx.recv() {
        let mut changed: HashSet<PathBuf> = HashSet::new();
        let mut collect = |res: notify::Result<Event>| {
            if let Ok(event) = res {
                changed.extend(lock(&watches).hits(&event));
            }
        };
        collect(first);
        let deadline = Instant::now() + debounce;
        while let Ok(res) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            collect(res);
        }
        for path in &changed {
            emit(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, ModifyKind, RenameMode};
    use std::cell::RefCell;

    type Calls = Arc<Mutex<Vec<(&'static str, PathBuf)>>>;

    /// Records every watch / unwatch, also after the watcher itself is dropped.
    struct FakeWatch(Calls);

    impl DirWatch for FakeWatch {
        fn watch_dir(&mut self, dir: &Path) -> Result<(), String> {
            self.0.lock().unwrap().push(("watch", dir.to_path_buf()));
            Ok(())
        }
        fn unwatch_dir(&mut self, dir: &Path) {
            self.0.lock().unwrap().push(("unwatch", dir.to_path_buf()));
        }
    }

    fn fake(calls: &Calls) -> impl FnOnce() -> Result<FakeWatch, String> {
        let calls = calls.clone();
        move || Ok(FakeWatch(calls))
    }

    fn event(kind: EventKind, paths: &[&Path]) -> Event {
        paths.iter().fold(Event::new(kind), |ev, p| ev.add_path(p.to_path_buf()))
    }

    fn dir() -> PathBuf {
        PathBuf::from("/work/docs")
    }

    fn watching(files: &[&str]) -> Watches<FakeWatch> {
        let calls = Calls::default();
        let mut w = Watches::default();
        for f in files {
            w.add(dir().join(f), fake(&calls)).unwrap();
        }
        w
    }

    #[test]
    fn an_event_for_another_file_in_the_same_dir_is_ignored() {
        let w = watching(&["a.md"]);
        let other = dir().join("b.md");
        assert!(w.hits(&event(EventKind::Modify(ModifyKind::Any), &[&other])).is_empty());
        let own = dir().join("a.md");
        assert_eq!(w.hits(&event(EventKind::Modify(ModifyKind::Any), &[&own])), vec![own]);
    }

    #[test]
    fn a_temp_file_renamed_over_the_target_counts_as_a_change() {
        let w = watching(&["a.md"]);
        let (tmp, target) = (dir().join(".a.md.tmp"), dir().join("a.md"));
        let rename = event(EventKind::Modify(ModifyKind::Name(RenameMode::Both)), &[&tmp, &target]);
        assert_eq!(w.hits(&rename), vec![target.clone()]);
        let create = event(EventKind::Create(CreateKind::File), &[&target]);
        assert_eq!(w.hits(&create), vec![target]);
    }

    #[test]
    fn access_events_are_ignored() {
        let w = watching(&["a.md"]);
        let target = dir().join("a.md");
        assert!(w.hits(&event(EventKind::Access(notify::event::AccessKind::Any), &[&target])).is_empty());
    }

    #[test]
    fn the_dir_stays_watched_until_the_last_stop() {
        let calls = Calls::default();
        let mut w = Watches::default();
        let (a, b) = (dir().join("a.md"), dir().join("b.md"));
        w.add(a.clone(), fake(&calls)).unwrap();
        w.add(a.clone(), fake(&calls)).unwrap();
        w.add(b.clone(), fake(&calls)).unwrap();
        assert_eq!(*calls.lock().unwrap(), vec![("watch", dir())], "one watch per dir");

        w.remove(&b);
        w.remove(&a);
        assert_eq!(calls.lock().unwrap().len(), 1, "a.md is still open once");
        assert!(w.watcher.is_some());

        w.remove(&a);
        assert_eq!(calls.lock().unwrap().last(), Some(&("unwatch", dir())));
        assert!(w.watcher.is_none(), "the OS watcher goes with the last file");
        assert!(w.files.is_empty());

        w.remove(&a); // a stop after the last one is a no-op
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_burst_inside_the_debounce_window_emits_once() {
        let watches = Arc::new(Mutex::new(watching(&["a.md"])));
        let target = dir().join("a.md");
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..5 {
            tx.send(Ok(event(EventKind::Modify(ModifyKind::Any), &[&target]))).unwrap();
        }
        drop(tx); // the loop must also end once the watcher is gone
        let emitted = RefCell::new(Vec::new());
        run_consumer(rx, watches, Duration::from_millis(50), |p| emitted.borrow_mut().push(p.to_path_buf()));
        assert_eq!(emitted.into_inner(), vec![target]);
    }

    #[test]
    fn a_path_outside_the_allowed_roots_is_refused() {
        let project = env!("CARGO_MANIFEST_DIR");
        assert!(resolve_target(project, "no-such-file.md", None).is_err());
        #[cfg(unix)]
        {
            let depth = Path::new(project).components().count();
            let escape = format!("{}etc/hosts", "../".repeat(depth));
            for path in ["/etc/hosts", escape.as_str()] {
                let err = resolve_target(project, path, None).unwrap_err();
                assert_eq!(err, "Refusing to read a file outside the project", "{path}");
                let watches = Mutex::new(Watches::<FakeWatch>::default());
                let calls = Calls::default();
                assert!(start_watch(&watches, project, path, None, fake(&calls)).is_err());
                assert!(lock(&watches).files.is_empty());
                assert!(lock(&watches).watcher.is_none());
            }
        }
    }

    #[test]
    fn a_file_in_the_project_resolves_to_its_canonical_path() {
        let path = std::env::temp_dir().join(format!("puppeteer-viewer-watch-{}.md", uuid::Uuid::new_v4()));
        std::fs::write(&path, "# a\n").unwrap();
        let res = resolve_target(env!("CARGO_MANIFEST_DIR"), path.to_str().unwrap(), None);
        let canonical = path.canonicalize();
        let _ = std::fs::remove_file(&path);
        assert_eq!(res.unwrap(), canonical.unwrap());
        assert!(resolve_target(env!("CARGO_MANIFEST_DIR"), "src", None).is_err(), "a directory is not a file");
    }

    #[test]
    fn the_commands_are_registered_and_local_only() {
        let lib = concat!(include_str!("../lib.rs"), include_str!("../handlers.rs"));
        for name in ["start_file_viewer_watch", "stop_file_viewer_watch"] {
            assert!(lib.contains(&format!("file_viewer_watcher::{name},")), "{name} is not in generate_handler!");
            assert!(crate::remote::guard::is_local_only_command(name), "{name}");
            assert!(!crate::remote::guard::audited_command(name), "{name}");
        }
        assert!(lib.contains("FileViewerWatchers::default()"), "the watcher state is not managed");
    }
}
