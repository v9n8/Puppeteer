//! CLI transcripts no run owns: Claude `<store>/<slug>/<session>.jsonl` (with
//! its `<session>/` folder) and Codex rollouts, in every store of each engine.
//! A run in the Trash still owns its transcripts. The CLI can still resume an
//! unlinked transcript, so one written within the last hour is kept, and a
//! `memory/` folder is never one.

use super::filter::Scope;
use super::Row;
use crate::commands::codex_sessions::{all_rollout_files, read_session_meta};
use crate::commands::session_scope::{owner, project_may_hold, transcript_cwd, Project};
use crate::storage_cleanup::fs_safe::{newest_mtime, size_of};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Kept: written within the last hour.
pub(super) const KEPT_RECENT: &str = "recent";

/// What every run (trashed ones included) points at.
#[derive(Default)]
pub(super) struct Links {
    pub claude: HashSet<String>,
    pub codex: HashSet<String>,
    /// Cached transcript paths, as stored.
    pub transcripts: HashSet<String>,
}

impl Links {
    pub(super) async fn load(db: &crate::db::Db) -> Result<Self, String> {
        let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as("SELECT engine, session_id, transcript_path FROM runs")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
        let mut links = Self::default();
        for (engine, session, transcript) in rows {
            if let Some(session) = session.filter(|s| !s.is_empty()) {
                match engine.as_str() {
                    "claude" => links.claude.insert(session),
                    "codex" => links.codex.insert(session),
                    _ => false,
                };
            }
            links.transcripts.extend(transcript.filter(|t| !t.is_empty()));
        }
        Ok(links)
    }
}

/// The project a filter names, and every project to decide a folder on
/// (`session_scope`: the longest root wins).
pub(super) struct Owner {
    pub projects: Vec<Project>,
    pub project: Project,
}

impl Owner {
    /// The owner for a project filter; `None` without one.
    pub(super) async fn load(db: &crate::db::Db, project_id: Option<&str>) -> Result<Option<Self>, String> {
        let Some(id) = project_id else { return Ok(None) };
        let projects = crate::commands::session_scope::projects(db).await?;
        let project = projects.iter().find(|p| p.id == id).cloned().ok_or_else(|| format!("unknown project: {id}"))?;
        Ok(Some(Self { projects, project }))
    }

    fn holds(&self, cwd: Option<String>) -> bool {
        cwd.and_then(|cwd| owner(&cwd, &self.projects).map(|p| p.id.clone())).is_some_and(|id| id == self.project.id)
    }
}

/// One unlinked transcript: its files, the store they sit in, when it last changed.
pub(super) struct Found {
    pub root: PathBuf,
    /// Claude: the `.jsonl` and its `<session>/` folder; Codex: the rollout.
    pub paths: Vec<PathBuf>,
    pub changed: Option<SystemTime>,
    /// Codex: its index in [`Rollouts`], to check its links again.
    pub rollout: Option<usize>,
}

/// Unlinked Claude transcripts in `stores` (`<config>/projects`), leaving out
/// the folders in `skip` (the sidecars' temp folder: a row of its own).
pub(super) fn claude_row(stores: &[PathBuf], skip: &[String], links: &Links, scope: &Scope, owner: Option<&Owner>, fresh: SystemTime) -> Row {
    row_of(super::ROW_CLAUDE_UNLINKED, &claude_found(stores, skip, links, scope, owner), fresh)
}

/// What [`claude_row`] sizes.
pub(super) fn claude_found(stores: &[PathBuf], skip: &[String], links: &Links, scope: &Scope, owner: Option<&Owner>) -> Vec<Found> {
    let mut found = Vec::new();
    for store in stores {
        for dir in std::fs::read_dir(store).into_iter().flatten().flatten() {
            let name = dir.file_name().to_string_lossy().into_owned();
            if skip.contains(&name) || owner.is_some_and(|o| !project_may_hold(&name, &o.project.path)) {
                continue;
            }
            for entry in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                let file = entry.path();
                if !entry.file_type().is_ok_and(|t| t.is_file()) || file.extension().is_none_or(|e| e != "jsonl") || claude_linked(&file, links) {
                    continue;
                }
                let Some(session) = file.file_stem().and_then(|s| s.to_str()) else { continue };
                let folder = dir.path().join(session);
                let changed = newest_mtime(&file).into_iter().chain(newest_mtime(&folder)).max();
                if !changed.is_some_and(|t| scope.window.contains_time(t)) || owner.is_some_and(|o| !o.holds(transcript_cwd(&file))) {
                    continue;
                }
                found.push(Found { root: store.clone(), paths: vec![file, folder], changed, rollout: None });
            }
        }
    }
    found
}

/// Whether a run owns this Claude transcript: by its session id or its cached path.
pub(super) fn claude_linked(file: &Path, links: &Links) -> bool {
    file.file_stem().and_then(|s| s.to_str()).is_none_or(|session| links.claude.contains(session))
        || links.transcripts.contains(file.to_string_lossy().as_ref())
}

/// Unlinked Codex rollouts: no run holds their thread or the thread they were
/// spawned from.
pub(super) fn codex_row(rollouts: &Rollouts, links: &Links, scope: &Scope, owner: Option<&Owner>, fresh: SystemTime) -> Row {
    row_of(super::ROW_CODEX_UNLINKED, &codex_found(rollouts, links, scope, owner), fresh)
}

/// What [`codex_row`] sizes.
pub(super) fn codex_found(rollouts: &Rollouts, links: &Links, scope: &Scope, owner: Option<&Owner>) -> Vec<Found> {
    let linked = rollouts.linked(links);
    let mut found = Vec::new();
    for (i, rollout) in rollouts.files.iter().enumerate() {
        if linked.contains(&i) {
            continue;
        }
        let changed = newest_mtime(&rollout.path);
        if !changed.is_some_and(|t| scope.window.contains_time(t)) || owner.is_some_and(|o| !o.holds(rollout.cwd.clone())) {
            continue;
        }
        found.push(Found { root: rollout.root.clone(), paths: vec![rollout.path.clone()], changed, rollout: Some(i) });
    }
    found
}

/// A row of what was found: one written at or after `fresh` is kept.
fn row_of(id: &'static str, found: &[Found], fresh: SystemTime) -> Row {
    let mut row = Row::new(id);
    for item in found {
        if item.changed.is_some_and(|t| t >= fresh) {
            row.keep(KEPT_RECENT);
            continue;
        }
        for path in &item.paths {
            row.add(size_of(path));
        }
    }
    row
}

/// One rollout and what its first line says.
pub(super) struct Rollout {
    pub path: PathBuf,
    /// The store it was found in.
    root: PathBuf,
    /// Its thread: `session_meta.id`, else the id ending the file name.
    id: Option<String>,
    /// The thread it was spawned or forked from.
    parent: Option<String>,
    cwd: Option<String>,
}

/// Every rollout of every Codex store, each read once.
pub(super) struct Rollouts {
    files: Vec<Rollout>,
    by_thread: HashMap<String, Vec<usize>>,
    children: HashMap<String, Vec<usize>>,
}

impl Rollouts {
    pub(super) fn read(roots: &[PathBuf]) -> Self {
        let mut files = Vec::new();
        for root in roots {
            for path in all_rollout_files(root) {
                let payload = read_session_meta(&path).and_then(|v| v.get("payload").cloned());
                let text = |key: &str| payload.as_ref().and_then(|p| p.get(key)).and_then(|v| v.as_str()).map(str::to_string);
                let id = text("id").or_else(|| thread_in_name(&path));
                let parent = text("parent_thread_id").or_else(|| text("forked_from_id"));
                files.push(Rollout { id, parent, cwd: text("cwd"), path, root: root.clone() });
            }
        }
        let (mut by_thread, mut children): (HashMap<String, Vec<usize>>, HashMap<String, Vec<usize>>) = Default::default();
        for (i, rollout) in files.iter().enumerate() {
            if let Some(id) = &rollout.id {
                by_thread.entry(id.clone()).or_default().push(i);
            }
            if let Some(parent) = &rollout.parent {
                children.entry(parent.clone()).or_default().push(i);
            }
        }
        Self { files, by_thread, children }
    }

    /// A thread's rollouts: its own and those spawned from it, transitively,
    /// leaving out a child that is a session of its own (with its children),
    /// as a delete does (`codex_sessions::codex_thread_files`).
    pub(super) fn thread_files(&self, thread: &str, sessions: &HashSet<String>) -> Vec<&Path> {
        self.reach([thread], |id| id == thread || !sessions.contains(id)).into_iter().map(|i| self.files[i].path.as_path()).collect()
    }

    /// The rollouts some run owns.
    pub(super) fn linked(&self, links: &Links) -> HashSet<usize> {
        let mut linked = self.reach(links.codex.iter().map(String::as_str), |_| true);
        linked.extend(self.files.iter().enumerate().filter(|(_, r)| links.transcripts.contains(r.path.to_string_lossy().as_ref())).map(|(i, _)| i));
        linked
    }

    /// Rollouts of `threads` and of the threads spawned from them that `follow` takes.
    fn reach<'a>(&self, threads: impl IntoIterator<Item = &'a str>, follow: impl Fn(&str) -> bool) -> HashSet<usize> {
        let mut found = HashSet::new();
        let mut queue: Vec<String> = threads.into_iter().map(str::to_string).collect();
        let mut seen: HashSet<String> = queue.iter().cloned().collect();
        while let Some(thread) = queue.pop() {
            found.extend(self.by_thread.get(&thread).into_iter().flatten());
            for &child in self.children.get(&thread).into_iter().flatten() {
                let Some(id) = &self.files[child].id else { continue };
                if follow(id) && seen.insert(id.clone()) {
                    queue.push(id.clone());
                }
            }
        }
        found
    }
}

/// `rollout-<time>-<thread uuid>.jsonl` → the uuid.
fn thread_in_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let id = stem.get(stem.len().checked_sub(36)?..)?;
    uuid::Uuid::parse_str(id).is_ok().then(|| id.to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, temp_dir, write};
    use std::time::Duration;

    const T1: &str = "11111111-1111-1111-1111-111111111111";
    const T2: &str = "22222222-2222-2222-2222-222222222222";
    const T3: &str = "33333333-3333-3333-3333-333333333333";
    const T4: &str = "44444444-4444-4444-4444-444444444444";

    pub(in crate::storage_cleanup::breakdown) fn rollout(root: &Path, thread: &str, parent: Option<&str>, cwd: &str) -> PathBuf {
        // Joined part by part and JSON-encoded, so a Windows path matches a walk and parses.
        let path = root.join("2026").join("10").join("01").join(format!("rollout-2026-10-01T00-00-00-{thread}.jsonl"));
        let mut payload = serde_json::json!({ "id": thread, "cwd": cwd });
        if let Some(p) = parent {
            payload["parent_thread_id"] = p.into();
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::json!({ "type": "session_meta", "payload": payload }).to_string() + "\n").unwrap();
        path
    }

    fn fresh() -> SystemTime {
        SystemTime::now() - Duration::from_secs(3600)
    }

    #[test]
    fn a_thread_takes_its_children_but_not_a_child_that_is_a_session() {
        let root = temp_dir("rollouts");
        let own = rollout(&root, T1, None, "/p");
        let child = rollout(&root, T2, Some(T1), "/p");
        let grandchild = rollout(&root, T3, Some(T2), "/p");
        rollout(&root, T4, Some(T1), "/p");
        let rollouts = Rollouts::read(std::slice::from_ref(&root));
        let sessions: HashSet<String> = [T1.to_string(), T4.to_string()].into();
        let mut files = rollouts.thread_files(T1, &sessions);
        files.sort();
        let mut want = vec![own.as_path(), child.as_path(), grandchild.as_path()];
        want.sort();
        assert_eq!(files, want);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_an_old_rollout_no_run_owns_is_unlinked() {
        let root = temp_dir("rollouts-unlinked");
        for path in [rollout(&root, T1, None, "/p"), rollout(&root, T2, Some(T1), "/p"), rollout(&root, T3, None, "/p")] {
            backdate(&path, days_ago(40));
        }
        let recent = rollout(&root, T4, None, "/p");
        let links = Links { codex: [T1.to_string()].into(), ..Default::default() };
        let row = codex_row(&Rollouts::read(std::slice::from_ref(&root)), &links, &Scope::default(), None, fresh());
        assert_eq!((row.file_count, row.kept_items, row.kept_reason.as_deref()), (1, 1, Some(KEPT_RECENT)), "T3 goes, T4 is kept");
        let by_path = Links { transcripts: [recent.to_string_lossy().into_owned()].into(), ..links };
        let row = codex_row(&Rollouts::read(std::slice::from_ref(&root)), &by_path, &Scope::default(), None, fresh());
        assert_eq!((row.file_count, row.kept_items), (1, 0), "a run's cached path owns it too");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_unlinked_claude_transcript_goes_with_its_folder_and_memory_is_never_one() {
        let store = temp_dir("claude-unlinked");
        let slug = store.join("-p");
        for rel in ["gone.jsonl", "gone/subagents/a.jsonl", "linked.jsonl", "by-path.jsonl", "memory/MEMORY.md", "notes.txt"] {
            write(&slug.join(rel));
            backdate(&slug.join(rel), days_ago(40));
        }
        for dir in ["gone/subagents", "gone"] {
            backdate(&slug.join(dir), days_ago(40));
        }
        write(&slug.join("new.jsonl"));
        write(&store.join("-tmp/junk.jsonl"));
        let links = Links {
            claude: ["linked".to_string()].into(),
            transcripts: [slug.join("by-path.jsonl").to_string_lossy().into_owned()].into(),
            ..Default::default()
        };
        let row = claude_row(std::slice::from_ref(&store), &["-tmp".to_string()], &links, &Scope::default(), None, fresh());
        assert_eq!((row.file_count, row.size_bytes), (2, 2), "gone.jsonl and its folder");
        assert_eq!((row.kept_items, row.kept_reason.as_deref()), (1, Some(KEPT_RECENT)), "new.jsonl");
        let window = Scope { window: crate::storage_cleanup::breakdown::Window::before(days_ago(50).into()), ..Default::default() };
        assert_eq!(claude_row(std::slice::from_ref(&store), &[], &links, &window, None, fresh()).file_count, 0, "older than the window");
        std::fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn a_thread_id_is_read_from_a_rollout_name() {
        assert_eq!(thread_in_name(Path::new(&format!("/r/rollout-2026-10-01T00-00-00-{T1}.jsonl"))).as_deref(), Some(T1));
        assert_eq!(thread_in_name(Path::new("/r/rollout-x.jsonl")), None);
    }
}
