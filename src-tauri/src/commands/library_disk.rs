//! Library: the skills, rules, commands and agents the CLIs read, taken straight from the
//! disk. The file is the item: no table, no copy in Puppeteer's app data. A library is one engine
//! in Global (HOME's folders, Codex's home for its prompts and agents) or in one project (see
//! [`FOLDERS`], [`location`]). The old libraries are left untouched.
//!
//! The frontend passes back the selected library and the `path` its scan returned.
//! [`Roots::parse_at`] accepts only the shape of an item in that library's folders
//! (`<folder>/<name>/SKILL.md`, `<folder>/<name>.md`, a Codex agent's `.toml`), never `..`. A link is followed only where it may lead: inside its
//! folder, into Puppeteer's own library (an item the app installed), or elsewhere in the same
//! HOME / project but a credential store. A project link out of the project is refused, whatever
//! a cloned repo planted.
//!
//! Writes are atomic and refused when the file changed since it was read, as Memory's. A delete
//! removes a link and never what it points at; a real file or skill folder goes to the OS trash.
//! None is reachable from the phone Controller.

use crate::commands::files::copy_recursive;
use crate::commands::memory::{hash, project_root, write_atomic};
use crate::commands::project_links::tracked_names;
use crate::db::Db;
use crate::secret_paths::SecretPaths;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use tauri::{AppHandle, Manager, State};

mod agent_model;
pub mod codex;
pub mod config;
pub mod create;
pub(crate) mod location;
pub mod materialize;
pub(crate) mod replace;
#[cfg(test)]
mod scoped_tests;
use location::{roots, selected};
#[cfg(test)]
use location::parse;

/// Error prefix of a write refused because the file changed on disk since it was read.
pub const CONFLICT: &str = "library_conflict";
/// Error prefix of a duplicate refused because Global already has that name; the UI asks to
/// overwrite.
pub const EXISTS: &str = "library_exists";

/// Same limit as Memory: larger files aren't loaded into the editor.
const MAX_BYTES: u64 = 1024 * 1024;

/// Puppeteer's app data folders (any build) are named after this; their library folders below.
const APP_ID_PREFIX: &str = "io.github.v9n8.puppeteer";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryScope {
    Global,
    Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Skill,
    Rule,
    Command,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    File,
    /// Committed to the project's repo: an edit ends up in a commit.
    GitTracked,
    /// A link Puppeteer made into its old library: an edit changes every project using it.
    PuppeteerLink,
    Symlink,
}

/// A folder the CLIs read items of one kind from, relative to HOME or a project.
#[derive(Debug)]
struct Folder {
    kind: ItemKind,
    engine: &'static str,
    rel: &'static str,
}

/// The skill folders match `skills::SKILL_ENGINES`. Codex has no rule files: its instructions
/// are `AGENTS.md` (Memory). In Global its prompts and agents are in its home ([`location`]).
const FOLDERS: &[Folder] = &[
    Folder { kind: ItemKind::Skill, engine: "claude", rel: ".claude/skills" },
    Folder { kind: ItemKind::Skill, engine: "codex", rel: ".agents/skills" },
    Folder { kind: ItemKind::Rule, engine: "claude", rel: ".claude/rules" },
    Folder { kind: ItemKind::Command, engine: "claude", rel: ".claude/commands" },
    Folder { kind: ItemKind::Command, engine: "codex", rel: ".codex/prompts" },
    Folder { kind: ItemKind::Agent, engine: "claude", rel: ".claude/agents" },
    Folder { kind: ItemKind::Agent, engine: "codex", rel: ".codex/agents" },
];

impl Folder {
    /// The entry of item `name` in the folder: a skill's folder, or the markdown file.
    fn entry_name(&self, name: &str) -> String {
        match self.kind {
            ItemKind::Skill => name.to_string(),
            _ => format!("{name}{}", self.suffix()),
        }
    }

    /// The file an editor opens for the entry at `entry`.
    fn file_of(&self, entry: &Path) -> PathBuf {
        match self.kind {
            ItemKind::Skill => entry.join("SKILL.md"),
            _ => entry.to_path_buf(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LibraryItem {
    pub kind: ItemKind,
    pub engine: &'static str,
    pub scope: LibraryScope,
    pub name: String,
    /// The file to open, and the id every other command takes (a skill's `SKILL.md`).
    pub path: String,
    /// What a delete removes: the skill's folder, or the file.
    pub entry: String,
    /// From the frontmatter.
    pub description: String,
    /// Milliseconds since the epoch.
    pub mtime: Option<i64>,
    /// SHA-256 of the file, as `library_write` expects it back.
    pub hash: Option<String>,
    pub status: ItemStatus,
    /// Where the entry really is, when it is a link.
    pub link_target: Option<String>,
    /// Why it can't be opened here (a link out of the project, not UTF-8, too large).
    pub error: Option<String>,
    /// Opens, but its engine would not load it as is (an invalid Codex agent).
    pub warning: Option<String>,
    /// A Claude agent's frontmatter `model:`, when it has one.
    pub model: Option<String>,
    /// Settings › Model has `model` off: the CLI still runs the agent on it.
    pub model_off: bool,
}

#[derive(Debug, Serialize)]
pub struct LibraryFile {
    pub path: String,
    pub link_target: Option<String>,
    pub content: String,
    pub size: u64,
    pub hash: String,
}

/// Where items may be: HOME and Codex's home (Global), and every live project (canonical).
pub(crate) struct Roots {
    home: PathBuf,
    codex: PathBuf,
    shared_prompts: Option<PathBuf>,
    shared_config: Option<PathBuf>,
    codex_host: Option<PathBuf>,
    claude_global: Option<PathBuf>,
    projects: Vec<PathBuf>,
    secret: SecretPaths,
}

/// An item path, checked for shape only.
#[derive(Debug)]
struct Located {
    folder: &'static Folder,
    scope: LibraryScope,
    base: PathBuf,
    name: String,
}

/// Whether `path` (canonical) is in a Puppeteer build's skill / rule / agent / command library
/// (in an app data dir, or a home root).
fn in_puppeteer_library(path: &Path) -> bool {
    path.ancestors().any(|a| {
        a.file_name().is_some_and(|n| n.to_string_lossy().starts_with(APP_ID_PREFIX))
            && path
                .strip_prefix(a)
                .ok()
                .and_then(|r| r.iter().next())
                .is_some_and(|first| crate::data_root::LIBRARY_DIRS.iter().any(|d| first == *d))
    }) || crate::data_root::in_home_root_library(path)
}

/// Whether the folder `rel` of the base, really at `real`, lies where it may.
fn folder_allowed(real: &Path, real_base: &Path, rel: &Path, secret: &SecretPaths) -> bool {
    // `~/.codex/prompts` lies in a credential store (`~/.codex`): reached without a link, it is the
    // tool's own folder.
    real == real_base.join(rel) || (real.starts_with(real_base) && !secret.denies(real))
}

/// The real folder, with the real base, when it lies where it may.
fn open_folder(base: &Path, folder: &Folder, secret: &SecretPaths) -> Result<(PathBuf, PathBuf), String> {
    let at = base.join(folder.rel);
    let real_base = fs::canonicalize(base).map_err(|_| format!("Folder not found: {}", base.display()))?;
    let real = fs::canonicalize(&at).map_err(|_| format!("Folder not found: {}", at.display()))?;
    if folder_allowed(&real, &real_base, Path::new(folder.rel), secret) {
        Ok((real_base, real))
    } else {
        Err(format!("{} leads outside {} — Puppeteer won't open it", at.display(), base.display()))
    }
}

/// The real folder of `engine`'s `kind` in HOME or a project, where an import from another tool
/// writes (UX-56); with `create`, made when missing. Each part is checked before anything is
/// created in it, so a `.claude` a cloned repo links elsewhere gets nothing. Codex takes only
/// skill folders: the import's rules, commands and agents are Claude's formats.
pub(crate) fn import_folder(
    base: &Path,
    engine: &str,
    kind: ItemKind,
    secret: &SecretPaths,
    foreign: &[PathBuf],
    create: bool,
) -> Result<PathBuf, String> {
    let folder = FOLDERS
        .iter()
        .find(|f| f.kind == kind && f.engine == engine && (engine == "claude" || kind == ItemKind::Skill))
        .ok_or_else(|| format!("No {engine} folder takes an imported {kind:?}"))?;
    create::walk_folder(base, folder.rel, secret, foreign, create)?;
    open_folder(base, folder, secret).map(|(_, dir)| dir)
}

/// An item's entry on disk.
#[derive(Debug)]
struct Entry {
    /// In the real folder: what a delete acts on.
    at: PathBuf,
    /// `at` with links followed.
    real: PathBuf,
    /// The file to read and write, links followed.
    file: PathBuf,
    link: bool,
}

fn open_entry(base: &Path, folder: &Folder, name: &str, secret: &SecretPaths) -> Result<Entry, String> {
    let (real_base, dir) = open_folder(base, folder, secret)?;
    let entry_name = folder.entry_name(name);
    let shown = base.join(folder.rel).join(&entry_name);
    let at = dir.join(&entry_name);
    let meta = fs::symlink_metadata(&at).map_err(|_| format!("Not found: {}", shown.display()))?;
    let real = fs::canonicalize(&at)
        .map_err(|_| format!("{} is a link to something that doesn't exist", shown.display()))?;
    let file = fs::canonicalize(folder.file_of(&real))
        .map_err(|_| format!("Not found: {}", folder.file_of(&shown).display()))?;
    for p in [&real, &file] {
        let allowed = p.starts_with(&dir)
            || in_puppeteer_library(p)
            || (p.starts_with(&real_base) && !secret.denies(p));
        if !allowed {
            return Err(format!("{} leads outside {} — Puppeteer won't open it", shown.display(), base.display()));
        }
    }
    if !fs::metadata(&file).is_ok_and(|m| m.is_file()) {
        return Err(format!("{} is not a file", folder.file_of(&shown).display()));
    }
    Ok(Entry { at, real, file, link: meta.file_type().is_symlink() })
}

/// The file's text, refused when too large or not UTF-8 (a save would rewrite it).
pub(crate) fn read_text(file: &Path) -> Result<String, String> {
    let meta = fs::metadata(file).map_err(|e| format!("{}: {}", file.display(), e))?;
    if meta.len() > MAX_BYTES {
        return Err(format!("{} is too large to open here ({} bytes, limit {MAX_BYTES})", file.display(), meta.len()));
    }
    let bytes = fs::read(file).map_err(|e| format!("{}: {}", file.display(), e))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text", file.display()))
}

pub(crate) fn mtime_ms(file: &Path) -> Option<i64> {
    let modified = fs::metadata(file).and_then(|m| m.modified()).ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64)
}

fn item(
    base: &Path,
    scope: LibraryScope,
    folder: &'static Folder,
    name: &str,
    tracked: &HashSet<String>,
    roots: &Roots,
) -> LibraryItem {
    let entry_name = folder.entry_name(name);
    let shown = base.join(folder.rel).join(&entry_name);
    let mut it = LibraryItem {
        kind: folder.kind,
        engine: folder.engine,
        scope,
        name: name.to_string(),
        path: folder.file_of(&shown).display().to_string(),
        entry: shown.display().to_string(),
        description: String::new(),
        mtime: None,
        hash: None,
        status: if tracked.contains(&entry_name) { ItemStatus::GitTracked } else { ItemStatus::File },
        link_target: None,
        error: None,
        warning: None,
        model: None,
        model_off: false,
    };
    let loc = Located { folder, scope, base: base.to_path_buf(), name: name.to_string() };
    match roots.entry(&loc) {
        Ok(entry) => {
            if entry.link {
                it.status =
                    if in_puppeteer_library(&entry.real) { ItemStatus::PuppeteerLink } else { ItemStatus::Symlink };
                it.link_target = Some(entry.real.display().to_string());
            }
            it.mtime = mtime_ms(&entry.file);
            match read_text(&entry.file) {
                Ok(content) => {
                    it.hash = Some(hash(content.as_bytes()));
                    if folder.suffix() == ".toml" {
                        // Codex knows the agent by its declared name.
                        match codex::agent_fields(&content) {
                            Ok((title, description)) => (it.name, it.description) = (title, description),
                            // Still opened, edited and deleted: only a save of an invalid agent is refused.
                            Err(e) => it.warning = Some(e),
                        }
                    } else if folder.engine == "codex" && folder.kind == ItemKind::Skill && scope == LibraryScope::Global {
                        match codex::skill_fields(&content) {
                            Ok((name, description)) => (it.name, it.description) = (name, description),
                            Err(reason) => it.warning = Some(reason),
                        }
                    } else {
                        let fm = crate::import::frontmatter(&content);
                        it.description = fm.description;
                        if folder.kind == ItemKind::Agent && folder.engine == "claude" && !fm.model.is_empty() {
                            it.model = Some(fm.model);
                        }
                        if folder.engine == "codex" && folder.kind == ItemKind::Command {
                            it.warning = if codex::prompt_name_ok(name) {
                                codex::check_content(folder, &content).err()
                            } else {
                                Some("This name cannot be called as a Puppeteer prompt".into())
                            };
                        }
                    }
                }
                Err(e) => it.error = Some(e),
            }
        }
        Err(e) => {
            if fs::symlink_metadata(&shown).is_ok_and(|m| m.file_type().is_symlink()) {
                it.status = ItemStatus::Symlink;
            }
            it.error = Some(e);
        }
    }
    it
}

/// Every item of `engine`'s (all engines') folders in `scope` at `base`, by folder then name.
fn scan_at(base: &Path, scope: LibraryScope, engine: Option<&str>, roots: &Roots) -> Vec<LibraryItem> {
    let mut out = Vec::new();
    for (base, folder) in roots.folders(base, scope).filter(|(_, f)| engine.is_none_or(|e| f.engine == e)) {
        let Ok((_, dir)) = open_folder(base, folder, &roots.secret) else { continue };
        if scope == LibraryScope::Global && folder.engine == "codex" && folder.kind == ItemKind::Skill {
            out.extend(codex::skill_entries(&dir).iter()
                .filter(|name| roots.visible_entry(base, scope, folder, name))
                .map(|name| item(base, scope, folder, name, &HashSet::new(), roots)));
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let entry_name = e.file_name().to_str()?.to_string();
                if entry_name.starts_with('.') || !folder.file_of(&e.path()).is_file() {
                    return None;
                }
                match folder.kind {
                    ItemKind::Skill => Some(entry_name),
                    _ => entry_name.strip_suffix(folder.suffix()).filter(|n| !n.is_empty()).map(str::to_string),
                }
            })
            .collect();
        names.sort();
        let tracked = match scope {
            LibraryScope::Project => tracked_names(base, folder.rel),
            LibraryScope::Global => HashSet::new(),
        };
        out.extend(names.iter().filter(|name| roots.visible_entry(base, scope, folder, name))
            .map(|name| item(base, scope, folder, name, &tracked, roots)));
    }
    if scope == LibraryScope::Global && engine.is_none_or(|e| e == "codex") {
        codex::mark_disabled_skills(&mut out, roots);
    }
    out
}

fn read_at(loc: &Located, roots: &Roots) -> Result<LibraryFile, String> {
    let entry = roots.entry(loc)?;
    let content = read_text(&entry.file)?;
    Ok(LibraryFile {
        path: loc.folder.file_of(&loc.base.join(loc.folder.rel).join(loc.folder.entry_name(&loc.name))).display().to_string(),
        link_target: entry.link.then(|| entry.real.display().to_string()),
        size: content.len() as u64,
        hash: hash(content.as_bytes()),
        content,
    })
}

fn write_at(loc: &Located, content: &str, expected_hash: &str, roots: &Roots) -> Result<LibraryFile, String> {
    if loc.folder.engine == "codex" && loc.folder.kind == ItemKind::Rule {
        return Err("Codex execution rules are read-only in the Library".into());
    }
    codex::check_content(loc.folder, content)?;
    let entry = roots.entry(loc)?;
    let current = fs::read(&entry.file).map_err(|e| format!("{}: {}", entry.file.display(), e))?;
    if hash(&current) != expected_hash {
        return Err(format!("{CONFLICT}: {} changed on disk since it was opened", entry.file.display()));
    }
    if loc.scope == LibraryScope::Global && loc.folder.engine == "codex" && loc.folder.kind == ItemKind::Skill {
        let (name, _) = codex::skill_fields(content)?;
        let previous = std::str::from_utf8(&current).ok().and_then(|text| codex::skill_fields(text).ok());
        if previous.is_none_or(|(original, _)| original != name) && roots.codex_skill_conflict(&name, Some(&entry.at)) {
            return Err(format!("{EXISTS}: Codex already has a user skill named {name}"));
        }
    }
    write_atomic(&entry.file, content.as_bytes()).map_err(|e| format!("{}: {}", entry.file.display(), e))?;
    read_at(loc, roots)
}

/// Remove the link at `at`, never what it points at (a link to a folder is a directory entry on
/// Windows).
pub(crate) fn remove_link(at: &Path) -> Result<(), String> {
    fs::remove_file(at).or_else(|_| fs::remove_dir(at)).map_err(|e| format!("{}: {}", at.display(), e))
}

pub(crate) type Trash<'a> = &'a dyn Fn(&Path) -> Result<(), String>;

pub(crate) fn os_trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| format!("Delete failed: {e}"))
}

/// A link: removed, wherever it leads. A file or a skill's folder: to the trash.
fn delete_at(loc: &Located, roots: &Roots, trash: Trash) -> Result<(), String> {
    if loc.folder.engine == "codex" && loc.folder.kind == ItemKind::Rule {
        return Err("Codex execution rules are read-only in the Library".into());
    }
    let at = roots.dir(loc)?.join(loc.folder.entry_name(&loc.name));
    if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
        return remove_link(&at);
    }
    trash(&roots.entry(loc)?.at)
}

/// Copy a project's item into the same engine's Global folder of its kind, as an independent
/// entry: a link is copied as what it points at. A replaced entry survives a failed copy.
fn duplicate_at(loc: &Located, roots: &Roots, overwrite: bool, trash: Trash) -> Result<LibraryItem, String> {
    if loc.scope != LibraryScope::Project {
        return Err("Only a project's item can be duplicated to Global".to_string());
    }
    let source = roots.entry(loc)?;
    codex::check_content(loc.folder, &read_text(&source.file)?)?;
    replace::check_tree(&source.real)?;
    let (base, folder) = roots.folder(&roots.home, LibraryScope::Global, loc.folder);
    roots.ensure_folder(base, LibraryScope::Global, folder)?;
    let global = Located { folder, scope: LibraryScope::Global, base: base.to_path_buf(), name: loc.name.clone() };
    let dir = roots.dir(&global)?;
    let entry_name = folder.entry_name(&loc.name);
    let dest = dir.join(&entry_name);
    let shown = base.join(folder.rel).join(&entry_name);
    let existing = fs::symlink_metadata(&dest).is_ok().then_some(dest.as_path());
    if existing.is_some() {
        if fs::canonicalize(&dest).is_ok_and(|real| real == source.real) {
            return Err(format!("{} is already the global one", shown.display()));
        }
        if !overwrite {
            return Err(format!("{EXISTS}: {} already exists", shown.display()));
        }
    }
    replace::install(&dest, existing, trash, |new| copy_recursive(&source.real, new))?;
    Ok(item(base, LibraryScope::Global, folder, &loc.name, &HashSet::new(), roots))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Remote-callable, read-only: the items of HOME (`global`) or of a project, of one engine (both
/// when none: the composer's slash picker labels either engine's commands).
#[tauri::command]
pub async fn library_scan(
    app: AppHandle,
    db: State<'_, Db>,
    scope: LibraryScope,
    project_id: Option<String>,
    engine: Option<String>,
    codex_account_id: Option<String>,
) -> Result<Vec<LibraryItem>, String> {
    let engine = engine.as_deref().map(location::engine_name).transpose()?;
    let (roots, base) = roots(&app, db.inner(), scope, project_id.as_deref(), codex_account_id.as_deref()).await?;
    // Once per scan, not per item: the composer's slash picker scans often.
    let enabled = crate::model_policy::load_enabled(db.inner()).await;
    blocking(move || {
        let mut items = scan_at(&base, scope, engine, &roots);
        agent_model::mark_off_models(&mut items, &enabled);
        Ok(items)
    })
    .await
}

/// Remote-callable, read-only. This and the commands below take the selected library and a
/// `path` its scan returned; a path of any other library is refused.
#[tauri::command]
pub async fn library_read(
    app: AppHandle,
    db: State<'_, Db>,
    scope: LibraryScope,
    project_id: Option<String>,
    engine: String,
    path: String,
    codex_account_id: Option<String>,
) -> Result<LibraryFile, String> {
    let (roots, loc) = selected(&app, db.inner(), scope, project_id.as_deref(), &engine, &path, codex_account_id.as_deref()).await?;
    blocking(move || read_at(&loc, &roots)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn library_write(
    app: AppHandle,
    db: State<'_, Db>,
    scope: LibraryScope,
    project_id: Option<String>,
    engine: String,
    path: String,
    codex_account_id: Option<String>,
    content: String,
    expected_hash: String,
) -> Result<LibraryFile, String> {
    let (roots, loc) = selected(&app, db.inner(), scope, project_id.as_deref(), &engine, &path, codex_account_id.as_deref()).await?;
    blocking(move || write_at(&loc, &content, &expected_hash, &roots)).await
}

#[tauri::command]
pub async fn library_delete(
    app: AppHandle,
    db: State<'_, Db>,
    scope: LibraryScope,
    project_id: Option<String>,
    engine: String,
    path: String,
    codex_account_id: Option<String>,
) -> Result<(), String> {
    let (roots, loc) = selected(&app, db.inner(), scope, project_id.as_deref(), &engine, &path, codex_account_id.as_deref()).await?;
    blocking(move || delete_at(&loc, &roots, &os_trash)).await
}

#[tauri::command]
pub async fn library_duplicate_to_global(
    app: AppHandle,
    db: State<'_, Db>,
    scope: LibraryScope,
    project_id: Option<String>,
    engine: String,
    path: String,
    codex_account_id: Option<String>,
    overwrite: bool,
) -> Result<LibraryItem, String> {
    let (roots, loc) = selected(&app, db.inner(), scope, project_id.as_deref(), &engine, &path, codex_account_id.as_deref()).await?;
    blocking(move || duplicate_at(&loc, &roots, overwrite, &os_trash)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A temp HOME and a project (a git repo) under one canonical folder.
    struct Fixture {
        dir: PathBuf,
        roots: Roots,
    }

    impl Fixture {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("puppeteer-library-{}-{}", label, uuid::Uuid::new_v4()));
            fs::create_dir_all(dir.join("home")).unwrap();
            fs::create_dir_all(dir.join("proj")).unwrap();
            let dir = fs::canonicalize(dir).unwrap();
            let git = Command::new("git").arg("-C").arg(dir.join("proj")).args(["init", "-q"]).status();
            assert!(git.unwrap().success());
            let home = dir.join("home");
            let app_data = home.join("Library/Application Support").join(format!("{APP_ID_PREFIX}.test"));
            let secret = SecretPaths::new(Some(&home), Some(&app_data));
            let roots = Roots { shared_prompts: None, shared_config: None, codex_host: None, claude_global: None, codex: home.join(".codex"), home, projects: vec![dir.join("proj")], secret };
            Fixture { dir, roots }
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.dir.join(rel)
        }

        fn write(&self, rel: &str, content: &str) -> PathBuf {
            let path = self.path(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        fn locate(&self, rel: &str) -> Result<Located, String> {
            parse(&self.path(rel), &self.roots)
        }

        fn scan(&self, base: &str, scope: LibraryScope) -> Vec<LibraryItem> {
            scan_at(&self.path(base), scope, None, &self.roots)
        }

        /// Moves into `<dir>/trash/` instead of the OS trash.
        fn trash(&self) -> impl Fn(&Path) -> Result<(), String> + '_ {
            move |p: &Path| {
                let bin = self.path("trash");
                fs::create_dir_all(&bin).unwrap();
                fs::rename(p, bin.join(p.file_name().unwrap())).map_err(|e| e.to_string())
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn skill(description: &str) -> String {
        format!("---\nname: x\ndescription: {description}\n---\nBody\n")
    }

    /// (kind, engine, name, status, has an error) of each item.
    fn summary(items: &[LibraryItem]) -> Vec<(ItemKind, &str, &str, ItemStatus, bool)> {
        items.iter().map(|i| (i.kind, i.engine, i.name.as_str(), i.status, i.error.is_some())).collect()
    }

    #[test]
    fn global_scan_reads_every_home_folder() {
        use ItemKind::*;
        use ItemStatus::File;
        let fx = Fixture::new("global");
        fx.write("home/.claude/skills/review/SKILL.md", &skill("Reviews a diff"));
        fx.write("home/.agents/skills/deploy/SKILL.md", &skill("Ships it"));
        fx.write("home/.claude/rules/style.md", "---\ndescription: Tabs\n---\n");
        fx.write("home/.claude/commands/fix.md", "Fix it\n");
        fx.write("home/.codex/prompts/plan.md", "Plan\n");
        fx.write("home/.claude/agents/tester.md", "---\nname: tester\ndescription: Runs tests\n---\n");
        // Not items: no SKILL.md, not markdown, hidden.
        fs::create_dir_all(fx.path("home/.claude/skills/empty")).unwrap();
        fx.write("home/.claude/rules/notes.txt", "x");
        fx.write("home/.claude/commands/.draft.md", "x");

        let items = fx.scan("home", LibraryScope::Global);
        assert_eq!(
            summary(&items),
            vec![
                (Skill, "claude", "review", File, false),
                (Skill, "codex", "x", File, false),
                (Rule, "claude", "style", File, false),
                (Command, "claude", "fix", File, false),
                (Command, "codex", "plan", File, false),
                (Agent, "claude", "tester", File, false),
            ]
        );
        let review = &items[0];
        assert_eq!(review.path, fx.path("home/.claude/skills/review/SKILL.md").display().to_string());
        assert_eq!(review.entry, fx.path("home/.claude/skills/review").display().to_string());
        assert_eq!(review.description, "Reviews a diff");
        assert_eq!(review.hash.as_deref(), Some(hash(skill("Reviews a diff").as_bytes()).as_str()));
        assert!(review.mtime.is_some());
        assert!(items.iter().all(|i| i.scope == LibraryScope::Global));
    }

    #[test]
    fn project_scan_marks_git_tracked_files_and_lists_codex_project_prompts() {
        let fx = Fixture::new("project");
        fx.write("proj/.claude/rules/team.md", "Team\n");
        fx.write("proj/.claude/agents/mine.md", "Mine\n");
        fx.write("proj/.codex/prompts/plan.md", "Puppeteer's Codex sidecar reads project prompts\n");
        let add = Command::new("git").arg("-C").arg(fx.path("proj")).args(["add", ".claude/rules/team.md"]).status();
        assert!(add.unwrap().success());

        let items = fx.scan("proj", LibraryScope::Project);
        assert_eq!(
            summary(&items),
            vec![
                (ItemKind::Rule, "claude", "team", ItemStatus::GitTracked, false),
                (ItemKind::Command, "codex", "plan", ItemStatus::File, false),
                (ItemKind::Agent, "claude", "mine", ItemStatus::File, false),
            ]
        );
    }

    #[test]
    fn write_is_refused_when_the_file_changed_since_it_was_read() {
        let fx = Fixture::new("write");
        let file = fx.write("proj/.claude/commands/fix.md", "v1\n");
        let loc = fx.locate("proj/.claude/commands/fix.md").unwrap();
        let opened = read_at(&loc, &fx.roots).unwrap();
        assert_eq!((opened.content.as_str(), opened.size), ("v1\n", 3));

        let saved = write_at(&loc, "v2\n", &opened.hash, &fx.roots).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "v2\n");
        // A save from the stale buffer: refused, the newer file kept.
        let err = write_at(&loc, "stale\n", &opened.hash, &fx.roots).unwrap_err();
        assert!(err.starts_with(CONFLICT), "{err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "v2\n");
        // Changed outside the app.
        fs::write(&file, "theirs\n").unwrap();
        assert!(write_at(&loc, "mine\n", &saved.hash, &fx.roots).unwrap_err().starts_with(CONFLICT));
        assert_eq!(fs::read_to_string(&file).unwrap(), "theirs\n");
    }

    #[test]
    fn non_utf8_and_oversized_files_are_listed_but_not_opened() {
        let fx = Fixture::new("bad");
        fx.write("proj/.claude/rules/sjis.md", "");
        fs::write(fx.path("proj/.claude/rules/sjis.md"), b"\x93\xfa\x96\x7b\n").unwrap();
        fx.write("proj/.claude/rules/big.md", &"x".repeat(MAX_BYTES as usize + 1));
        let items = fx.scan("proj", LibraryScope::Project);
        assert!(items.iter().all(|i| i.error.is_some() && i.hash.is_none()), "{items:?}");
        assert!(read_at(&fx.locate("proj/.claude/rules/sjis.md").unwrap(), &fx.roots).is_err());
        assert!(read_at(&fx.locate("proj/.claude/rules/big.md").unwrap(), &fx.roots).is_err());
    }

    #[test]
    fn only_item_paths_under_home_or_a_live_project_are_accepted() {
        let fx = Fixture::new("paths");
        fx.write("home/.claude/.credentials.json", "SECRET");
        fx.write("home/.claude/settings.json", "{}");
        fx.write("home/.codex/auth.json", "SECRET");
        fx.write("elsewhere/.claude/rules/r.md", "x");
        for rel in [
            "home/.claude/.credentials.json",
            "home/.claude/settings.json",
            "home/.codex/auth.json",
            "home/.claude/skills/review",
            "home/.claude/skills/review/notes.md",
            "home/.claude/skills/review/SKILL.md/x",
            "home/.claude/rules/sub/r.md",
            "home/.claude/rules/.hidden.md",
            "home/.claude/rules/../../.codex/auth.json",
            "proj/.codex/prompts/plan.toml",
            "proj/.codex/agents/a.md",
            "elsewhere/.claude/rules/r.md",
        ] {
            assert!(fx.locate(rel).is_err(), "{rel}");
        }
        assert!(parse(Path::new(".claude/rules/r.md"), &fx.roots).is_err(), "relative");

        let rule = fx.locate("proj/.claude/rules/r.md").unwrap();
        assert_eq!((rule.folder.kind, rule.scope, rule.name.as_str()), (ItemKind::Rule, LibraryScope::Project, "r"));
        let prompt = fx.locate("home/.codex/prompts/plan.md").unwrap();
        assert_eq!((prompt.folder.engine, prompt.scope), ("codex", LibraryScope::Global));
        let skill = fx.locate("home/.agents/skills/deploy/SKILL.md").unwrap();
        assert_eq!((skill.folder.engine, skill.name.as_str()), ("codex", "deploy"));
    }

    #[test]
    fn codex_prompts_open_although_codex_home_is_a_credential_store() {
        let fx = Fixture::new("codex");
        fx.write("home/.codex/prompts/plan.md", "Plan\n");
        let loc = fx.locate("home/.codex/prompts/plan.md").unwrap();
        assert_eq!(read_at(&loc, &fx.roots).unwrap().content, "Plan\n");
    }

    #[test]
    fn duplicate_to_global_asks_before_overwriting() {
        let fx = Fixture::new("dup");
        fx.write("proj/.claude/skills/review/SKILL.md", &skill("Project's"));
        fx.write("proj/.claude/skills/review/scripts/run.sh", "echo\n");
        let loc = fx.locate("proj/.claude/skills/review/SKILL.md").unwrap();
        let trash = fx.trash();

        let copied = duplicate_at(&loc, &fx.roots, false, &trash).unwrap();
        assert_eq!((copied.scope, copied.description.as_str()), (LibraryScope::Global, "Project's"));
        assert_eq!(fs::read_to_string(fx.path("home/.claude/skills/review/scripts/run.sh")).unwrap(), "echo\n");

        // Same name in Global: a distinct error the UI asks on, nothing changed.
        fx.write("home/.claude/skills/review/SKILL.md", &skill("Global's"));
        let err = duplicate_at(&loc, &fx.roots, false, &trash).unwrap_err();
        assert!(err.starts_with(EXISTS), "{err}");
        assert!(fs::read_to_string(fx.path("home/.claude/skills/review/SKILL.md")).unwrap().contains("Global's"));

        // Overwrite: the old global folder goes to the trash first.
        duplicate_at(&loc, &fx.roots, true, &trash).unwrap();
        assert!(fs::read_to_string(fx.path("home/.claude/skills/review/SKILL.md")).unwrap().contains("Project's"));
        assert!(fs::read_to_string(fx.path("trash/review/SKILL.md")).unwrap().contains("Global's"));

        // A markdown item, into HOME's folder of the same kind (created when missing).
        fx.write("proj/.claude/agents/tester.md", "Tester\n");
        duplicate_at(&fx.locate("proj/.claude/agents/tester.md").unwrap(), &fx.roots, false, &trash).unwrap();
        assert_eq!(fs::read_to_string(fx.path("home/.claude/agents/tester.md")).unwrap(), "Tester\n");

        // A global item has nowhere to go.
        let global = fx.locate("home/.claude/agents/tester.md").unwrap();
        assert!(duplicate_at(&global, &fx.roots, true, &trash).is_err());
    }

    #[test]
    fn deleting_a_file_or_a_skill_moves_it_to_the_trash() {
        let fx = Fixture::new("delete");
        fx.write("proj/.claude/skills/review/SKILL.md", &skill("d"));
        fx.write("proj/.claude/skills/review/notes.md", "n");
        fx.write("home/.claude/commands/fix.md", "Fix\n");
        let trash = fx.trash();

        delete_at(&fx.locate("proj/.claude/skills/review/SKILL.md").unwrap(), &fx.roots, &trash).unwrap();
        assert!(!fx.path("proj/.claude/skills/review").exists());
        assert!(fx.path("trash/review/notes.md").is_file(), "the whole skill folder");

        delete_at(&fx.locate("home/.claude/commands/fix.md").unwrap(), &fx.roots, &trash).unwrap();
        assert!(!fx.path("home/.claude/commands/fix.md").exists());
        assert!(fx.path("trash/fix.md").is_file());

        // Already gone.
        assert!(delete_at(&fx.locate("home/.claude/commands/fix.md").unwrap(), &fx.roots, &trash).is_err());
    }

    #[cfg(unix)]
    mod links {
        use super::*;
        use std::os::unix::fs::symlink;

        fn library(fx: &Fixture) -> PathBuf {
            fx.path("home/Library/Application Support").join(format!("{APP_ID_PREFIX}.test"))
        }

        #[test]
        fn links_are_told_apart_and_followed_only_where_they_may_lead() {
            let fx = Fixture::new("links");
            let lib = library(&fx);
            fx.write(&format!("{}/skills/pdf/SKILL.md", lib.strip_prefix(&fx.dir).unwrap().display()), &skill("Library"));
            fs::create_dir_all(fx.path("proj/.claude/skills")).unwrap();
            fs::create_dir_all(fx.path("proj/.claude/commands")).unwrap();
            fs::create_dir_all(fx.path("proj/.claude/rules")).unwrap();
            // Puppeteer's own link into its library.
            symlink(lib.join("skills/pdf"), fx.path("proj/.claude/skills/pdf")).unwrap();
            // A link inside the project.
            fx.write("proj/docs/fix.md", "Fix\n");
            symlink(fx.path("proj/docs/fix.md"), fx.path("proj/.claude/commands/fix.md")).unwrap();
            // A link out of the project, and one into a credential store.
            fx.write("outside/leak.md", "SECRET");
            symlink(fx.path("outside/leak.md"), fx.path("proj/.claude/rules/leak.md")).unwrap();
            fx.write("home/.ssh/key.md", "SECRET");
            fs::create_dir_all(fx.path("home/.claude/rules")).unwrap();
            symlink(fx.path("home/.ssh/key.md"), fx.path("home/.claude/rules/key.md")).unwrap();
            // A dotfiles link in HOME is fine.
            fx.write("home/dotfiles/style.md", "Style\n");
            symlink(fx.path("home/dotfiles/style.md"), fx.path("home/.claude/rules/style.md")).unwrap();

            let project = fx.scan("proj", LibraryScope::Project);
            assert_eq!(
                summary(&project),
                vec![
                    (ItemKind::Skill, "claude", "pdf", ItemStatus::PuppeteerLink, false),
                    (ItemKind::Rule, "claude", "leak", ItemStatus::Symlink, true),
                    (ItemKind::Command, "claude", "fix", ItemStatus::Symlink, false),
                ]
            );
            assert_eq!(project[0].link_target.as_deref(), Some(lib.join("skills/pdf").display().to_string().as_str()));
            assert_eq!(project[0].description, "Library");
            assert!(project.iter().all(|i| !i.description.contains("SECRET")));

            let home = fx.scan("home", LibraryScope::Global);
            assert_eq!(
                summary(&home),
                vec![
                    (ItemKind::Rule, "claude", "key", ItemStatus::Symlink, true),
                    (ItemKind::Rule, "claude", "style", ItemStatus::Symlink, false),
                ]
            );

            for rel in ["proj/.claude/rules/leak.md", "home/.claude/rules/key.md"] {
                let loc = fx.locate(rel).unwrap();
                let err = read_at(&loc, &fx.roots).unwrap_err();
                assert!(err.contains("outside") && !err.contains("SECRET"), "{err}");
                assert!(write_at(&loc, "x", &hash(b"SECRET"), &fx.roots).is_err());
            }
            assert_eq!(fs::read_to_string(fx.path("outside/leak.md")).unwrap(), "SECRET");

            // Editing through Puppeteer's link edits the library file (the UI warns about it).
            let pdf = fx.locate("proj/.claude/skills/pdf/SKILL.md").unwrap();
            let opened = read_at(&pdf, &fx.roots).unwrap();
            assert_eq!(opened.link_target.as_deref(), Some(lib.join("skills/pdf").display().to_string().as_str()));
            write_at(&pdf, "edited\n", &opened.hash, &fx.roots).unwrap();
            assert_eq!(fs::read_to_string(lib.join("skills/pdf/SKILL.md")).unwrap(), "edited\n");
            assert!(fs::symlink_metadata(fx.path("proj/.claude/skills/pdf")).unwrap().file_type().is_symlink());
        }

        /// The data root resolved with HOME at the fixture's `home`.
        fn scoped_home(fx: &Fixture) -> crate::data_root::test_support::ScopedRoot {
            let data = crate::data_root::DataRoot::legacy(fx.path("app-data"));
            crate::data_root::test_support::ScopedRoot::new(data.with_home(Some(fx.path("home"))))
        }

        /// A link into a home root's library (either build's) is Puppeteer's own, and opens.
        #[test]
        fn links_into_a_home_root_library_are_puppeteer_links() {
            for root in [".puppeteer", ".puppeteer-dev"] {
                let fx = Fixture::new("home-root-links");
                let _home = scoped_home(&fx);
                let lib = fx.path("home").join(root);
                fx.write(&format!("home/{root}/skills/pdf/SKILL.md"), &skill("Library"));
                fs::create_dir_all(fx.path("proj/.claude/skills")).unwrap();
                symlink(lib.join("skills/pdf"), fx.path("proj/.claude/skills/pdf")).unwrap();

                let project = fx.scan("proj", LibraryScope::Project);
                assert_eq!(summary(&project), vec![(ItemKind::Skill, "claude", "pdf", ItemStatus::PuppeteerLink, false)], "{root}");
                let pdf = fx.locate("proj/.claude/skills/pdf/SKILL.md").unwrap();
                assert_eq!(read_at(&pdf, &fx.roots).unwrap().content, skill("Library"), "{root}");
            }
        }

        /// A link into a `.puppeteer` folder outside HOME's roots is a plain link out of the
        /// project: not Puppeteer's, not opened.
        #[test]
        fn links_into_another_puppeteer_folder_are_plain_links() {
            let fx = Fixture::new("repo-puppeteer-links");
            let _home = scoped_home(&fx);
            fx.write("team-kit/.puppeteer/skills/pdf/SKILL.md", &skill("SECRET"));
            fs::create_dir_all(fx.path("proj/.claude/skills")).unwrap();
            symlink(fx.path("team-kit/.puppeteer/skills/pdf"), fx.path("proj/.claude/skills/pdf")).unwrap();

            let project = fx.scan("proj", LibraryScope::Project);
            assert_eq!(summary(&project), vec![(ItemKind::Skill, "claude", "pdf", ItemStatus::Symlink, true)]);
            let pdf = fx.locate("proj/.claude/skills/pdf/SKILL.md").unwrap();
            let err = read_at(&pdf, &fx.roots).unwrap_err();
            assert!(err.contains("outside") && !err.contains("SECRET"), "{err}");
        }

        #[test]
        fn a_folder_linked_out_of_the_project_is_not_read() {
            let fx = Fixture::new("folder-out");
            fx.write("outside/rules/r.md", "SECRET");
            fs::create_dir_all(fx.path("proj/.claude")).unwrap();
            symlink(fx.path("outside/rules"), fx.path("proj/.claude/rules")).unwrap();
            assert!(fx.scan("proj", LibraryScope::Project).is_empty());
            let err = read_at(&fx.locate("proj/.claude/rules/r.md").unwrap(), &fx.roots).unwrap_err();
            assert!(err.contains("outside"), "{err}");

            // Codex's folder linked to Claude's: listed, but not opened as Codex's own.
            fx.write("proj/.claude/skills/review/SKILL.md", &skill("d"));
            fs::create_dir_all(fx.path("proj/.agents")).unwrap();
            symlink("../.claude/skills", fx.path("proj/.agents/skills")).unwrap();
            let names: Vec<_> = fx.scan("proj", LibraryScope::Project).into_iter().map(|i| (i.engine, i.error.is_some())).collect();
            assert_eq!(names, vec![("claude", false), ("codex", true)]);
        }

        #[test]
        fn deleting_a_link_never_touches_what_it_points_at() {
            let fx = Fixture::new("delete-link");
            let lib = library(&fx);
            fx.write(&format!("{}/skills/pdf/SKILL.md", lib.strip_prefix(&fx.dir).unwrap().display()), &skill("d"));
            fx.write(&format!("{}/agents/tester.md", lib.strip_prefix(&fx.dir).unwrap().display()), "Tester\n");
            fs::create_dir_all(fx.path("proj/.claude/skills")).unwrap();
            fs::create_dir_all(fx.path("proj/.claude/agents")).unwrap();
            symlink(lib.join("skills/pdf"), fx.path("proj/.claude/skills/pdf")).unwrap();
            symlink(lib.join("agents/tester.md"), fx.path("proj/.claude/agents/tester.md")).unwrap();
            let trash = |p: &Path| -> Result<(), String> { panic!("a link went to the trash: {}", p.display()) };

            delete_at(&fx.locate("proj/.claude/skills/pdf/SKILL.md").unwrap(), &fx.roots, &trash).unwrap();
            delete_at(&fx.locate("proj/.claude/agents/tester.md").unwrap(), &fx.roots, &trash).unwrap();
            assert!(fs::symlink_metadata(fx.path("proj/.claude/skills/pdf")).is_err());
            assert!(fs::symlink_metadata(fx.path("proj/.claude/agents/tester.md")).is_err());
            assert!(lib.join("skills/pdf/SKILL.md").is_file());
            assert!(lib.join("agents/tester.md").is_file());
        }

        #[test]
        fn duplicating_a_library_link_gives_global_its_own_copy() {
            let fx = Fixture::new("dup-link");
            let lib = library(&fx);
            fx.write(&format!("{}/skills/pdf/SKILL.md", lib.strip_prefix(&fx.dir).unwrap().display()), &skill("d"));
            fs::create_dir_all(fx.path("proj/.claude/skills")).unwrap();
            symlink(lib.join("skills/pdf"), fx.path("proj/.claude/skills/pdf")).unwrap();
            let trash = fx.trash();
            let loc = fx.locate("proj/.claude/skills/pdf/SKILL.md").unwrap();

            let copied = duplicate_at(&loc, &fx.roots, false, &trash).unwrap();
            assert_eq!(copied.status, ItemStatus::File);
            let dest = fx.path("home/.claude/skills/pdf");
            assert!(!fs::symlink_metadata(&dest).unwrap().file_type().is_symlink());
            assert!(dest.join("SKILL.md").is_file());

            // Global already links to the very same folder: nothing to copy, nothing trashed.
            fs::remove_dir_all(&dest).unwrap();
            symlink(lib.join("skills/pdf"), &dest).unwrap();
            assert!(duplicate_at(&loc, &fx.roots, true, &trash).unwrap_err().contains("already the global one"));
            assert!(lib.join("skills/pdf/SKILL.md").is_file());

            // Overwriting a global link to something else removes only the link.
            fx.write("home/dotfiles/pdf/SKILL.md", &skill("dotfiles"));
            fs::remove_file(&dest).unwrap();
            symlink(fx.path("home/dotfiles/pdf"), &dest).unwrap();
            duplicate_at(&loc, &fx.roots, true, &trash).unwrap();
            assert!(fx.path("home/dotfiles/pdf/SKILL.md").is_file());
            assert!(!fs::symlink_metadata(&dest).unwrap().file_type().is_symlink());
            assert!(!fx.path("trash").exists());
        }
    }
}
