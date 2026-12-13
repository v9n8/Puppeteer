//! The selected library: an engine, a scope and, for a project, its root. Every path a command
//! takes is matched against that one location before its entry on disk is looked at, and an
//! entry may not lead into the other engine's folders or another registered project: editing
//! there would change a library the user did not select.
use super::*;
use crate::commands::instruction_checks::codex_home;

/// Codex reads its user prompts and agents from its home (`CODEX_HOME`, else `~/.codex`).
pub(super) const CODEX_HOME_FOLDERS: &[Folder] = &[
    Folder { kind: ItemKind::Command, engine: "codex", rel: "prompts" },
    Folder { kind: ItemKind::Agent, engine: "codex", rel: "agents" },
];

pub(super) static CODEX_HOME_SKILLS: Folder = Folder { kind: ItemKind::Skill, engine: "codex", rel: "skills" };

pub(crate) fn engine_name(engine: &str) -> Result<&'static str, String> {
    match engine {
        "claude" => Ok("claude"),
        "codex" => Ok("codex"),
        other => Err(format!("Unknown library engine: {other}")),
    }
}

impl Folder {
    /// A Codex agent is a TOML file; every other file item is markdown.
    pub(super) fn suffix(&self) -> &'static str {
        if self.kind == ItemKind::Agent && self.engine == "codex" { ".toml" } else { ".md" }
    }
}

impl Roots {
    /// Where `folder` is read from in `scope`: under `base`, or under Codex's home.
    pub(super) fn folder<'a>(&'a self, base: &'a Path, scope: LibraryScope, folder: &'static Folder) -> (&'a Path, &'static Folder) {
        if scope == LibraryScope::Global && folder.engine == "codex" {
            if let Some(own) = CODEX_HOME_FOLDERS.iter().find(|f| f.kind == folder.kind) {
                if folder.kind == ItemKind::Command {
                    if let Some(shared) = &self.shared_prompts {
                        return (shared, own);
                    }
                }
                return (&self.codex, own);
            }
        }
        (base, folder)
    }

    pub(super) fn folders<'a>(&'a self, base: &'a Path, scope: LibraryScope) -> impl Iterator<Item = (&'a Path, &'static Folder)> + 'a {
        FOLDERS.iter().map(move |folder| self.folder(base, scope, folder)).chain(
            (scope == LibraryScope::Global).then_some((self.codex.as_path(), &CODEX_HOME_SKILLS))
        )
    }

    pub(super) fn config_home(&self) -> &Path {
        self.shared_config.as_deref().unwrap_or(&self.codex)
    }

    pub(crate) fn codex_skill_conflict(&self, name: &str, except: Option<&Path>) -> bool {
        for (base, folder) in self.folders(&self.home, LibraryScope::Global)
            .filter(|(_, f)| f.engine == "codex" && f.kind == ItemKind::Skill)
        {
            let Ok((_, dir)) = open_folder(base, folder, &self.secret) else { continue };
            for key in codex::skill_entries(&dir) {
                let loc = Located { folder, scope: LibraryScope::Global, base: base.to_path_buf(), name: key };
                let Ok(entry) = self.entry(&loc) else { continue };
                if except == Some(entry.at.as_path()) {
                    continue;
                }
                if read_text(&entry.file).ok().and_then(|text| codex::skill_fields(&text).ok())
                    .is_some_and(|(n, _)| n.eq_ignore_ascii_case(name))
                {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn prompt_destination(&self) -> PathBuf {
        self.shared_prompts.as_deref().unwrap_or(&self.codex).join("prompts")
    }

    pub(crate) fn import_global_folder(&self, kind: ItemKind, create: bool) -> Result<PathBuf, String> {
        let (base, folder) = match kind {
            ItemKind::Skill => (self.codex.as_path(), &CODEX_HOME_SKILLS),
            ItemKind::Command => (self.shared_prompts.as_deref().unwrap_or(&self.codex), &CODEX_HOME_FOLDERS[0]),
            _ => return Err(format!("No Codex Global folder takes an imported {kind:?}")),
        };
        if create {
            self.ensure_folder(base, LibraryScope::Global, folder)?;
        }
        self.dir(&Located { folder, scope: LibraryScope::Global, base: base.to_path_buf(), name: String::new() })
    }

    /// The item `path` names in `engine`'s `scope` library at `base`, checked for shape only.
    pub(super) fn parse_at(&self, base: &Path, scope: LibraryScope, engine: &str, path: &Path) -> Result<Located, String> {
        let refused = || format!("{} is not an item of this library", path.display());
        if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
            return Err(refused());
        }
        for (base, folder) in self.folders(base, scope).filter(|(_, f)| f.engine == engine) {
            let Ok(rest) = path.strip_prefix(base.join(folder.rel)) else { continue };
            let parts: Vec<&OsStr> = rest.iter().collect();
            let name = match (folder.kind, parts.as_slice()) {
                (ItemKind::Skill, [folders @ .., file]) if *file == "SKILL.md" && !folders.is_empty()
                    && (folders.len() == 1 || (engine == "codex" && scope == LibraryScope::Global))
                    && folders.iter().all(|part| !part.to_string_lossy().starts_with('.')) =>
                    rest.parent().and_then(Path::to_str),
                (ItemKind::Skill, _) => None,
                (_, [file]) => file.to_str().and_then(|f| f.strip_suffix(folder.suffix())),
                _ => None,
            };
            if let Some(name) = name.filter(|n| !n.is_empty() && !n.starts_with('.')) {
                return Ok(Located { folder, scope, base: base.to_path_buf(), name: name.to_string() });
            }
        }
        Err(refused())
    }

    /// What an entry of `engine`'s library rooted at `root` must not lead into ([`foreign_roots`]).
    pub(crate) fn foreign(&self, root: &Path, scope: LibraryScope, engine: &str) -> Vec<PathBuf> {
        foreign_roots(&self.home, &self.codex, &self.projects, root, scope, engine)
    }

    /// Make the folder `rel` under `base` ([`create::ensure_folder`]). Codex's home itself is made
    /// first when the host has none yet: under HOME part by part like any Library folder, a
    /// `CODEX_HOME` elsewhere as named. The base is never a client path.
    /// A part that leads into another library than `scope`'s of `folder`'s engine is refused before
    /// anything is made in it.
    pub(super) fn ensure_folder(&self, base: &Path, scope: LibraryScope, folder: &Folder) -> Result<(), String> {
        let root = if scope == LibraryScope::Global { &self.home } else { base };
        let foreign = self.foreign(root, scope, folder.engine);
        if base == self.codex && fs::symlink_metadata(&self.codex).is_err() {
            match self.codex.strip_prefix(&self.home).ok().and_then(Path::to_str) {
                Some(in_home) => create::walk_folder(&self.home, in_home, &self.secret, &foreign, true)?,
                None => fs::create_dir_all(&self.codex).map_err(|e| format!("{}: {}", self.codex.display(), e))?,
            }
        }
        create::walk_folder(base, folder.rel, &self.secret, &foreign, true)
    }

    /// Refuse when one of `paths` (canonical), reached at `place` (lexical, under the canonical
    /// base), lies in another library than `loc`'s ([`reaches_foreign`]).
    fn own(&self, loc: &Located, paths: &[&Path], place: &Path) -> Result<(), String> {
        let root = if loc.scope == LibraryScope::Global { &self.home } else { &loc.base };
        if reaches_foreign(paths, &self.foreign(root, loc.scope, loc.folder.engine), place) {
            let shown = loc.base.join(loc.folder.rel).join(loc.folder.entry_name(&loc.name));
            return Err(format!("{} leads into another engine's or project's library — open it there", shown.display()));
        }
        Ok(())
    }

    /// `loc`'s folder where it is reached, under the canonical base: what [`Self::own`] compares with.
    fn place(loc: &Located, real_base: &Path) -> PathBuf {
        real_base.join(loc.folder.rel)
    }

    /// The real folder of `loc`'s kind, when it lies in `loc`'s own library.
    pub(super) fn dir(&self, loc: &Located) -> Result<PathBuf, String> {
        let (real_base, dir) = open_folder(&loc.base, loc.folder, &self.secret)?;
        self.own(loc, &[&dir], &Self::place(loc, &real_base))?;
        Ok(dir)
    }

    /// The item's entry, when it and what it leads to lie in `loc`'s own library. In Codex's
    /// home a link stays in its own folder (or Puppeteer's library): the rest of that folder is
    /// Codex's state and login, and a `CODEX_HOME` outside HOME is no credential store to
    /// [`SecretPaths`].
    pub(super) fn entry(&self, loc: &Located) -> Result<Entry, String> {
        let entry = open_entry(&loc.base, loc.folder, &loc.name, &self.secret)?;
        let real_base = fs::canonicalize(&loc.base).map_err(|e| e.to_string())?;
        let place = Self::place(loc, &real_base).join(loc.folder.entry_name(&loc.name));
        self.own(loc, &[&entry.real, &entry.file], &place)?;
        if loc.base == self.codex || self.shared_prompts.as_ref() == Some(&loc.base) {
            let dir = self.dir(loc)?;
            if [&entry.real, &entry.file].iter().any(|p| !p.starts_with(&dir) && !in_puppeteer_library(p)) {
                let shown = loc.base.join(loc.folder.rel).join(loc.folder.entry_name(&loc.name));
                return Err(format!("{} leads elsewhere in Codex's home — Puppeteer won't open it", shown.display()));
            }
        }
        Ok(entry)
    }
}

/// What an entry of `engine`'s library rooted at `root` must not lead into (canonical): the other
/// engine's folders and instruction file (Codex's home for Claude's Global), and any registered
/// project (`projects`, canonical) inside `root` other than `root` itself.
pub(crate) fn foreign_roots(home: &Path, codex: &Path, projects: &[PathBuf], root: &Path, scope: LibraryScope, engine: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match engine {
        "claude" => vec![root.join(".agents"), root.join(".codex"), root.join("AGENTS.md")],
        _ => vec![root.join(".claude"), root.join("CLAUDE.md"), home.join(".claude")],
    };
    if scope == LibraryScope::Global && engine == "claude" {
        out.push(codex.to_path_buf());
    }
    let mut out: Vec<PathBuf> = out.iter().filter_map(|p| fs::canonicalize(p).ok()).collect();
    if let Ok(root) = fs::canonicalize(root) {
        out.extend(projects.iter().filter(|p| **p != root && (scope == LibraryScope::Global || p.starts_with(&root))).cloned());
    }
    out
}

/// Whether one of `paths` (canonical) lies in a `foreign` root, other than one that also holds
/// `place`, where the paths are reached: a project registered around the library folder itself
/// (a `~/.claude` kept in git) is that folder's own, while a link into it is not.
pub(crate) fn reaches_foreign(paths: &[&Path], foreign: &[PathBuf], place: &Path) -> bool {
    paths.iter().any(|p| foreign.iter().any(|f| p.starts_with(f) && !place.starts_with(f)))
}

/// The live projects' folders, canonical (a missing one left out).
pub(crate) async fn live_projects(db: &Db) -> Result<Vec<PathBuf>, String> {
    Ok(sqlx::query_scalar::<_, String>("SELECT path FROM projects WHERE deleted_at IS NULL")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect())
}

/// The roots of the selected scope, and its base: HOME, or the live project `project_id`.
pub(crate) async fn roots(app: &AppHandle, db: &Db, scope: LibraryScope, project_id: Option<&str>, codex_account_id: Option<&str>) -> Result<(Roots, PathBuf), String> {
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let host = codex_home().unwrap_or_else(|| home.join(".codex"));
    let codex = if let Some(id) = codex_account_id {
        if scope != LibraryScope::Global {
            return Err("A Codex account is only selectable in Global".to_string());
        }
        crate::commands::codex_accounts::library_home(db, id).await?
    } else {
        host.clone()
    };
    let (mut roots, base) = roots_at(db, home, codex, SecretPaths::for_app(app), scope, project_id).await?;
    roots.shared_prompts = crate::commands::codex_accounts::shared_home_for(&roots.codex, &host, "prompts");
    roots.shared_config = crate::commands::codex_accounts::shared_home_for(&roots.codex, &host, "config.toml");
    Ok((roots, base))
}

/// [`roots`] with HOME, Codex's home and the credential stores given.
pub(super) async fn roots_at(
    db: &Db,
    home: PathBuf,
    codex: PathBuf,
    secret: SecretPaths,
    scope: LibraryScope,
    project_id: Option<&str>,
) -> Result<(Roots, PathBuf), String> {
    let base = match (scope, project_id) {
        (LibraryScope::Global, None) => home.clone(),
        (LibraryScope::Project, Some(id)) => project_root(db, id).await?,
        (LibraryScope::Global, Some(_)) => return Err("Global takes no project".to_string()),
        (LibraryScope::Project, None) => return Err("A project is required".to_string()),
    };
    if !base.is_dir() {
        return Err(format!("Folder not found: {}", base.display()));
    }
    let projects = live_projects(db).await?;
    Ok((Roots { home, codex, projects, secret, shared_prompts: None, shared_config: None }, base))
}

/// The roots, and the item `path` names in the selected library.
pub(super) async fn selected(
    app: &AppHandle,
    db: &Db,
    scope: LibraryScope,
    project_id: Option<&str>,
    engine: &str,
    path: &str,
    codex_account_id: Option<&str>,
) -> Result<(Roots, Located), String> {
    let engine = engine_name(engine)?;
    let (roots, base) = roots(app, db, scope, project_id, codex_account_id).await?;
    let loc = roots.parse_at(&base, scope, engine, Path::new(path))?;
    Ok((roots, loc))
}

/// The item `path` names in any library of `roots`: tests address items by path alone.
#[cfg(test)]
pub(super) fn parse(path: &Path, roots: &Roots) -> Result<Located, String> {
    let bases = std::iter::once((&roots.home, LibraryScope::Global)).chain(roots.projects.iter().map(|p| (p, LibraryScope::Project)));
    for (base, scope) in bases {
        for engine in ["claude", "codex"] {
            if let Ok(loc) = roots.parse_at(base, scope, engine, path) {
                return Ok(loc);
            }
        }
    }
    Err(format!("{} is not an item of a library", path.display()))
}
