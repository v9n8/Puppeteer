//! The Agents and Commands libraries: Claude Code subagents (`.claude/agents/<name>.md`) and slash
//! commands (`.claude/commands/<name>.md`), kept the way skills are.
//!
//! Each item is one markdown file in Puppeteer's library (`<app data>/agents/`,
//! `<app data>/commands/`). A project gets it as a symlink back to that file (`project_links`), so
//! editing the source updates every project. Claude only: Codex has no per-project folder for
//! either (its custom prompts live in `~/.codex/prompts` alone).
//!
//! Puppeteer never wrote copies of these, so a real file of the same name in a project is the
//! user's own: applying over it is refused as a conflict (skills move an unknown copy to the
//! backups instead, since the copy era left Puppeteer's own copies there), and removing only ever
//! deletes Puppeteer's link. A file git tracks is the repo's own and is left alone.
//!
//! No command of its own: settings backups and the kind's prop switch (`library_feature_sync`)
//! use these items. Switching a kind's prop off removes its links.

use crate::commands::project_links::{self, AtDest, Linked};
use crate::commands::rules::content_hash;
use crate::db::Db;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Agent,
    Command,
}

impl LibraryKind {
    /// The prop gating this kind.
    pub fn feature(self) -> &'static str {
        match self {
            LibraryKind::Agent => "library.agents",
            LibraryKind::Command => "library.commands",
        }
    }

    /// The library table; also the folder name under app data and under `.claude/`.
    pub(crate) fn table(self) -> &'static str {
        match self {
            LibraryKind::Agent => "agents",
            LibraryKind::Command => "commands",
        }
    }

    pub(crate) fn link_table(self) -> &'static str {
        match self {
            LibraryKind::Agent => "project_agents",
            LibraryKind::Command => "project_commands",
        }
    }

    pub(crate) fn id_column(self) -> &'static str {
        match self {
            LibraryKind::Agent => "agent_id",
            LibraryKind::Command => "command_id",
        }
    }

    fn label(self) -> &'static str {
        match self {
            LibraryKind::Agent => "Agent",
            LibraryKind::Command => "Command",
        }
    }
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct LibraryItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source_path: String,
    pub updated_at: String,
}

/// Where Claude reads an item in a project: `<project>/.claude/<agents|commands>/<name>.md`.
pub fn project_dest(kind: LibraryKind, project_path: &str, name: &str) -> PathBuf {
    Path::new(project_path).join(".claude").join(kind.table()).join(format!("{name}.md"))
}

pub(crate) fn library_dir(_app: &AppHandle, kind: LibraryKind) -> Result<PathBuf, String> {
    Ok(crate::data_root::root_dir().map_err(|e| e.to_string())?.join(kind.table()))
}

fn validate(kind: LibraryKind, name: &str, description: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("{} name cannot be empty", kind.label()));
    }
    if !name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return Err(format!(
            "{} name must only contain letters, numbers, hyphens, and underscores",
            kind.label()
        ));
    }
    if description.is_empty() {
        return Err("Description is required".to_string());
    }
    Ok(())
}

/// Link `source` into the project at `dest`. Returns the source's hash, or `None` where git tracks a
/// file of that name (the repo's own: left alone and not recorded as installed).
pub(crate) fn link_into(project_path: &str, dest: &Path, source: &Path) -> Result<Option<String>, String> {
    let root = Path::new(project_path);
    let real = fs::symlink_metadata(dest).is_ok_and(|m| !m.file_type().is_symlink());
    if real && project_links::at_dest(root, dest, source) != AtDest::GitTracked {
        return Err(format!(
            "{} already exists and was not made by Puppeteer — rename or remove it, then apply again",
            dest.display()
        ));
    }
    let hash = content_hash(&fs::read_to_string(source).unwrap_or_default());
    match project_links::ensure_symlink(root, dest, source, project_links::no_copies)? {
        Linked::Yes => Ok(Some(hash)),
        Linked::TrackedByGit => Ok(None),
    }
}

pub(crate) fn unlink_from(project_path: &str, dest: &Path, source: &Path) -> Result<(), String> {
    project_links::remove_own_link(Path::new(project_path), dest, source)
}

fn row_to_item(row: &sqlx::sqlite::SqliteRow) -> LibraryItem {
    LibraryItem {
        id: row.get("id"),
        name: row.get("name"),
        description: row.get("description"),
        source_path: row.get("source_path"),
        updated_at: row.get("updated_at"),
    }
}

pub async fn list_items(db: &Db, kind: LibraryKind) -> Result<Vec<LibraryItem>, String> {
    let sql = format!("SELECT id, name, description, source_path, updated_at FROM {} ORDER BY name", kind.table());
    let rows = sqlx::query(&sql).fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows.iter().map(row_to_item).collect())
}

async fn find_item(db: &Db, kind: LibraryKind, id: &str) -> Result<LibraryItem, String> {
    let sql = format!("SELECT id, name, description, source_path, updated_at FROM {} WHERE id = ?", kind.table());
    sqlx::query(&sql)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .map(|row| row_to_item(&row))
        .ok_or_else(|| format!("{} not found", kind.label()))
}

async fn project_path(db: &Db, project_id: &str) -> Result<String, String> {
    sqlx::query_scalar("SELECT path FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Project not found".to_string())
}

/// (id, name, path) of every project the item is applied to.
async fn applied_projects(db: &Db, kind: LibraryKind, item_id: &str) -> Result<Vec<(String, String, String)>, String> {
    let sql = format!(
        "SELECT p.id, p.name, p.path FROM {} l JOIN projects p ON p.id = l.project_id WHERE l.{} = ? ORDER BY p.name",
        kind.link_table(),
        kind.id_column()
    );
    let rows = sqlx::query(&sql).bind(item_id).fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows.iter().map(|r| (r.get("id"), r.get("name"), r.get("path"))).collect())
}

/// Link an item into every project that has it, recording what was installed. Returns one message
/// per project that failed.
pub async fn sync_to_projects(db: &Db, kind: LibraryKind, item_id: &str) -> Result<Vec<String>, String> {
    let item = find_item(db, kind, item_id).await?;
    let source = Path::new(&item.source_path);
    let update = format!(
        "UPDATE {} SET synced_hash_claude = ? WHERE project_id = ? AND {} = ?",
        kind.link_table(),
        kind.id_column()
    );
    let mut failures = Vec::new();
    for (project_id, name, path) in applied_projects(db, kind, item_id).await? {
        match link_into(&path, &project_dest(kind, &path, &item.name), source) {
            Ok(hash) => {
                sqlx::query(&update)
                    .bind(&hash)
                    .bind(&project_id)
                    .bind(item_id)
                    .execute(db)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    Ok(failures)
}

pub async fn apply_item(db: &Db, kind: LibraryKind, project_id: &str, item_id: &str) -> Result<(), String> {
    let item = find_item(db, kind, item_id).await?;
    let path = project_path(db, project_id).await?;
    let hash = link_into(&path, &project_dest(kind, &path, &item.name), Path::new(&item.source_path))?;
    let sql = format!(
        "INSERT INTO {table} (project_id, {col}, synced_hash_claude, applied_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(project_id, {col}) DO UPDATE SET
            synced_hash_claude = excluded.synced_hash_claude,
            applied_at = excluded.applied_at",
        table = kind.link_table(),
        col = kind.id_column()
    );
    sqlx::query(&sql)
        .bind(project_id)
        .bind(item_id)
        .bind(&hash)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Names of the items applied to a project, as a settings backup carries them.
pub(crate) async fn applied_names(db: &Db, kind: LibraryKind, project_id: &str) -> Result<Vec<String>, String> {
    let sql = format!(
        "SELECT i.name FROM {link} l JOIN {table} i ON i.id = l.{col} WHERE l.project_id = ? ORDER BY i.name",
        link = kind.link_table(),
        table = kind.table(),
        col = kind.id_column()
    );
    sqlx::query_scalar(&sql).bind(project_id).fetch_all(db).await.map_err(|e| e.to_string())
}

/// Create or overwrite (by name) a library item from a settings backup. A differing local file is
/// moved to the legacy backups first. `sync`: re-link the projects that use an overwritten item
/// (off while the kind's prop is off, so the import leaves projects alone).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn import_backup_item(
    db: &Db,
    kind: LibraryKind,
    lib_dir: &Path,
    id_hint: &str,
    name: &str,
    description: &str,
    content: &str,
    sync: bool,
) -> Result<(crate::commands::settings_backup::Upsert, Vec<String>), String> {
    use crate::commands::settings_backup::Upsert;
    validate(kind, name, description)?;

    let sql = format!("SELECT id, description, source_path FROM {} WHERE name = ? COLLATE NOCASE", kind.table());
    let local = sqlx::query(&sql).bind(name).fetch_optional(db).await.map_err(|e| e.to_string())?;
    let path = match &local {
        Some(row) => PathBuf::from(row.get::<String, _>("source_path")),
        None => lib_dir.join(format!("{name}.md")),
    };

    let same_content = fs::read_to_string(&path).ok().as_deref() == Some(content);
    if let Some(row) = &local {
        if same_content && row.get::<String, _>("description") == description {
            return Ok((Upsert::Unchanged, Vec::new()));
        }
    }
    if !same_content {
        if path.exists() {
            project_links::back_up_library_orphan(&path, kind.table())?;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&path, content).map_err(|e| e.to_string())?;
    }

    let now = chrono::Utc::now().to_rfc3339();
    match local {
        Some(row) => {
            let id: String = row.get("id");
            let sql = format!("UPDATE {} SET description = ?, updated_at = ? WHERE id = ?", kind.table());
            sqlx::query(&sql)
                .bind(description)
                .bind(&now)
                .bind(&id)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
            let failures = if sync { sync_to_projects(db, kind, &id).await? } else { Vec::new() };
            Ok((Upsert::Updated, failures))
        }
        None => {
            let sql = format!("SELECT 1 FROM {} WHERE id = ?", kind.table());
            let id_taken: Option<i64> =
                sqlx::query_scalar(&sql).bind(id_hint).fetch_optional(db).await.map_err(|e| e.to_string())?;
            let id = if id_hint.is_empty() || id_taken.is_some() { Uuid::new_v4().to_string() } else { id_hint.to_string() };
            let sql = format!(
                "INSERT INTO {} (id, name, description, source_path, updated_at) VALUES (?, ?, ?, ?, ?)",
                kind.table()
            );
            sqlx::query(&sql)
                .bind(&id)
                .bind(name)
                .bind(description)
                .bind(path.to_string_lossy().to_string())
                .bind(&now)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
            Ok((Upsert::Created, Vec::new()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::project_links::{create_symlink, symlinks_or_skip};
    use sqlx::sqlite::SqlitePoolOptions;
    use std::process::Command;
    use LibraryKind::{Agent, Command as Cmd};

    struct Fixture {
        db: Db,
        project: PathBuf,
        lib: PathBuf,
    }

    impl Fixture {
        /// In-memory DB with real migrations, project `p1` (a git repo) at `<tmp>/proj` and the
        /// libraries under `<tmp>/lib`.
        async fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("puppeteer-items-{}-{}", label, Uuid::new_v4()));
            let project = dir.join("proj");
            fs::create_dir_all(&project).unwrap();
            assert!(Command::new("git").arg("-C").arg(&project).args(["init", "-q"]).status().unwrap().success());
            let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
            sqlx::migrate!("./migrations").run(&db).await.unwrap();
            sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', ?, '2026-01-01')")
                .bind(project.to_string_lossy().to_string())
                .execute(&db)
                .await
                .unwrap();
            Fixture { db, project, lib: dir.join("lib") }
        }

        fn lib(&self, kind: LibraryKind) -> PathBuf {
            self.lib.join(kind.table())
        }

        /// A library item with the id `name`, made the way a backup import makes one.
        async fn create(&self, kind: LibraryKind, name: &str, content: &str) -> LibraryItem {
            import_backup_item(&self.db, kind, &self.lib(kind), name, name, "d", content, false).await.unwrap();
            find_item(&self.db, kind, name).await.unwrap()
        }

        async fn hash(&self, kind: LibraryKind, item_id: &str) -> Option<Option<String>> {
            let sql = format!(
                "SELECT synced_hash_claude FROM {} WHERE project_id = 'p1' AND {} = ?",
                kind.link_table(),
                kind.id_column()
            );
            sqlx::query_scalar(&sql).bind(item_id).fetch_optional(&self.db).await.unwrap()
        }
    }

    #[tokio::test]
    async fn a_backup_name_differing_only_in_case_is_the_local_item() {
        let f = Fixture::new("case").await;
        for kind in [Agent, Cmd] {
            f.create(kind, "reviewer", "mine").await;
            f.create(kind, "critic", "other").await;

            // A backup's `Reviewer` is the local `reviewer`, not a second row on the same file.
            import_backup_item(&f.db, kind, &f.lib(kind), "", "Reviewer", "d", "restored", false).await.unwrap();
            let names: Vec<String> = list_items(&f.db, kind).await.unwrap().into_iter().map(|i| i.name).collect();
            assert_eq!(names, vec!["critic", "reviewer"]);
        }
    }

    /// A backup file is untrusted: its name becomes a path under the library folder, so a name that
    /// could leave the folder (or an item without a description) must be refused before any write.
    #[tokio::test]
    async fn a_backup_item_with_a_bad_name_or_no_description_writes_nothing() {
        let f = Fixture::new("validate").await;
        let tmp = f.lib.parent().unwrap().to_path_buf();
        for kind in [Agent, Cmd] {
            for (name, description) in [("../x", "d"), ("a/b", "d"), ("", "d"), ("ok", "")] {
                let res = import_backup_item(&f.db, kind, &f.lib(kind), "", name, description, "body", false).await;
                assert!(res.is_err(), "{kind:?} {name:?} {description:?} was accepted");
            }
            assert!(list_items(&f.db, kind).await.unwrap().is_empty(), "{kind:?}: a row was inserted");
        }
        assert!(!f.lib.exists(), "a file was written under the library folder");
        assert!(!tmp.join("x.md").exists(), "a file was written next to the library folder");
    }

    #[tokio::test]
    async fn apply_links_into_claude() {
        if !symlinks_or_skip("apply_links_into_claude") { return; }
        let f = Fixture::new("apply").await;
        for (kind, folder) in [(Agent, ".claude/agents"), (Cmd, ".claude/commands")] {
            let item = f.create(kind, "fix", "body").await;
            apply_item(&f.db, kind, "p1", &item.id).await.unwrap();
            apply_item(&f.db, kind, "p1", &item.id).await.unwrap();

            let dest = f.project.join(folder).join("fix.md");
            assert_eq!(fs::read_link(&dest).unwrap(), PathBuf::from(&item.source_path));
            assert_eq!(f.hash(kind, &item.id).await, Some(Some(content_hash("body"))));
        }
    }

    #[tokio::test]
    async fn a_file_of_the_same_name_is_a_conflict_and_never_touched() {
        if !symlinks_or_skip("a_file_of_the_same_name_is_a_conflict_and_never_touched") { return; }
        let f = Fixture::new("conflict").await;
        let item = f.create(Agent, "fix", "library").await;
        let dest = f.project.join(".claude/agents/fix.md");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();

        // The user's own file: refused, kept, nothing recorded.
        fs::write(&dest, "mine").unwrap();
        let err = apply_item(&f.db, Agent, "p1", &item.id).await.unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(fs::read_to_string(&dest).unwrap(), "mine");
        assert_eq!(f.hash(Agent, &item.id).await, None);

        // A link to something else: refused too.
        fs::remove_file(&dest).unwrap();
        let other = f.project.join("other.md");
        fs::write(&other, "other").unwrap();
        create_symlink(&other, &dest).unwrap();
        assert!(apply_item(&f.db, Agent, "p1", &item.id).await.is_err());
        assert_eq!(fs::read_link(&dest).unwrap(), other);
    }

    #[tokio::test]
    async fn a_file_git_tracks_is_the_repos_own() {
        let f = Fixture::new("tracked").await;
        let item = f.create(Cmd, "deploy", "library").await;
        let dest = f.project.join(".claude/commands/deploy.md");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, "team version").unwrap();
        assert!(Command::new("git").arg("-C").arg(&f.project).args(["add", ".claude"]).status().unwrap().success());

        apply_item(&f.db, Cmd, "p1", &item.id).await.unwrap();
        assert_eq!(f.hash(Cmd, &item.id).await, Some(None), "applied, not installed");
        assert_eq!(fs::read_to_string(&dest).unwrap(), "team version");
    }
}
