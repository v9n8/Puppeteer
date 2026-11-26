use crate::commands::project_links::{self, Linked};
use crate::commands::agents_block;
use crate::db::Db;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};
use uuid::Uuid;
use walkdir::WalkDir;

pub(crate) fn skills_dir(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap().join("skills")
}

pub fn skill_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

pub(crate) fn validate_skill_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Skill name cannot be empty".to_string());
    }
    if !name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return Err("Skill name must only contain letters, numbers, hyphens, and underscores".to_string());
    }
    Ok(())
}

fn validate_target(target: &str) -> Result<(), String> {
    match target {
        "claude" | "codex" | "both" => Ok(()),
        _ => Err("target must be one of: claude, codex, both".to_string()),
    }
}

pub fn applies_claude(target: &str) -> bool {
    target == "claude" || target == "both"
}
pub fn applies_codex(target: &str) -> bool {
    target == "codex" || target == "both"
}

/// Engines a skill is switched on for in one project (`project_skills.enabled_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEngines {
    pub claude: bool,
    pub codex: bool,
}

impl SkillEngines {
    pub const NONE: SkillEngines = SkillEngines { claude: false, codex: false };

    /// A skill's `target` is only the default for a project it is newly applied to.
    pub fn from_target(target: &str) -> Self {
        SkillEngines { claude: applies_claude(target), codex: applies_codex(target) }
    }

    /// From a `project_skills` row selected with its `enabled_claude` / `enabled_codex`.
    pub fn from_row(row: &sqlx::sqlite::SqliteRow) -> Self {
        use sqlx::Row;
        SkillEngines {
            claude: row.get::<i64, _>("enabled_claude") != 0,
            codex: row.get::<i64, _>("enabled_codex") != 0,
        }
    }

    /// Whether the engine with this `SKILL_ENGINES` id is switched on.
    pub fn get(&self, engine: &str) -> bool {
        match engine {
            "claude" => self.claude,
            "codex" => self.codex,
            _ => false,
        }
    }

    /// Switch one engine on or off; an id this table has no column for is an error.
    pub fn set(&mut self, engine: &str, on: bool) -> Result<(), String> {
        match engine {
            "claude" => self.claude = on,
            "codex" => self.codex = on,
            _ => return Err(format!("Unknown engine: {}", engine)),
        }
        Ok(())
    }
}

/// An engine skills can be switched on for, and where it reads them.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct SkillEngineDecl {
    pub id: &'static str,
    /// Folder holding `<name>/` links, relative to the project root.
    pub project_dir: &'static str,
    /// The engine's global (personal) folder, relative to HOME: the Allocation matrix's Global
    /// column installs there. `None` while it is unverified.
    pub home_dir: Option<&'static str>,
    /// Whether a skill in `home_dir` wins over the project's own skill of that name.
    #[serde(skip)]
    pub home_wins: bool,
}

/// The engines, in chip order. The allocation matrix is built from this list, so another
/// engine is one more entry here (plus its `project_skills` switch and `SkillEngines` field).
pub const SKILL_ENGINES: &[SkillEngineDecl] = &[
    // Personal skills beat project ones in Claude Code ("personal over project").
    SkillEngineDecl { id: "claude", project_dir: ".claude/skills", home_dir: Some(".claude/skills"), home_wins: true },
    // Codex's user scope is `$HOME/.agents/skills`; it doesn't merge same-named skills, both
    // show up (developers.openai.com/codex/skills).
    SkillEngineDecl { id: "codex", project_dir: ".agents/skills", home_dir: Some(".agents/skills"), home_wins: false },
];

pub fn skill_engine(id: &str) -> Result<&'static SkillEngineDecl, String> {
    SKILL_ENGINES.iter().find(|e| e.id == id).ok_or_else(|| format!("Unknown engine: {}", id))
}

// ---- Per-engine destinations -------------------------------------------------

/// Claude reads skills from `<project>/.claude/skills/<name>/`.
pub fn claude_skill_dir(project_path: &str, name: &str) -> PathBuf {
    Path::new(project_path).join(".claude").join("skills").join(name)
}

/// Codex discovers skills natively in `<project>/.agents/skills/<name>/` (Claude never reads
/// `.agents/`, so the two engines don't see each other's skills).
pub fn codex_skill_dir(project_path: &str, name: &str) -> PathBuf {
    Path::new(project_path).join(".agents").join("skills").join(name)
}

/// Pre-`.agents/skills` location: a copy in `.codex/skills/<name>/` plus a pointer block in
/// AGENTS.md. Only cleaned up now.
pub fn legacy_codex_skill_dir(project_path: &str, name: &str) -> PathBuf {
    Path::new(project_path).join(".codex").join("skills").join(name)
}

pub fn agents_path(project_path: &str) -> PathBuf {
    Path::new(project_path).join("AGENTS.md")
}

/// Read a skill's source SKILL.md content (empty string if missing).
pub fn read_skill_md(source_path: &str) -> String {
    fs::read_to_string(Path::new(source_path).join("SKILL.md")).unwrap_or_default()
}

/// Link a skill into a project for `engines` and drop what no longer applies, returning
/// (claude_hash, codex_hash) — the source SKILL.md hash per engine it is installed for.
///
/// `prev_*` are the SKILL.md hashes recorded at the last sync (None = not installed for that
/// engine); only an engine Puppeteer installed before is cleaned up. A copy-era folder is deleted when
/// swapped for a link (or removed) only if it is unedited: SKILL.md matches the source or the last
/// sync, and every other file matches the source or was not written after that SKILL.md. Any
/// other copy is moved to the legacy backups, never deleted.
pub fn write_skill_artifacts(
    project_path: &str,
    name: &str,
    engines: SkillEngines,
    source_path: &str,
    prev_claude: Option<&str>,
    prev_codex: Option<&str>,
) -> Result<(Option<String>, Option<String>), String> {
    let hash = skill_hash(&read_skill_md(source_path));
    let root = Path::new(project_path);
    let source = Path::new(source_path);
    let unedited_for = |prev: Option<&str>| {
        let hash = hash.clone();
        let prev = prev.map(str::to_string);
        move |copy: &Path| {
            let skill_md = copy.join("SKILL.md");
            let Ok(md) = fs::read_to_string(&skill_md) else { return false };
            let md = skill_hash(&md);
            // Other files: identical to the source, or not written since the sync pass that wrote
            // this SKILL.md (a stale copy whose source moved on is still unedited).
            (md == hash || Some(&md) == prev.as_ref())
                && (project_links::same_tree_except(copy, source, Some(Path::new("SKILL.md")))
                    || project_links::untouched_since(copy, &skill_md))
        }
    };
    let had_claude = prev_claude.is_some();
    let had_codex = prev_codex.is_some();

    let claude_dest = claude_skill_dir(project_path, name);
    // A path git tracks is the repo's own skill: left alone and not recorded as installed.
    let hash_claude = if engines.claude {
        match project_links::ensure_symlink(root, &claude_dest, source, unedited_for(prev_claude))? {
            Linked::Yes => Some(hash.clone()),
            Linked::TrackedByGit => None,
        }
    } else {
        if had_claude {
            project_links::remove_installed(root, &claude_dest, source, unedited_for(prev_claude))?;
        }
        None
    };

    let codex_dest = codex_skill_dir(project_path, name);
    let legacy = legacy_codex_skill_dir(project_path, name);
    let unedited = unedited_for(prev_codex);
    let hash_codex = if engines.codex {
        let linked = project_links::ensure_symlink(root, &codex_dest, source, &unedited)?;
        project_links::remove_installed(root, &legacy, source, &unedited)?;
        match linked {
            Linked::Yes => Some(hash),
            Linked::TrackedByGit => None,
        }
    } else {
        if had_codex {
            // Puppeteer only ever linked into `.agents/skills`; a real folder there is someone else's.
            project_links::remove_own_link(root, &codex_dest, source)?;
            project_links::remove_installed(root, &legacy, source, &unedited)?;
        }
        None
    };
    // The copy era's AGENTS.md pointer; `.agents/skills` needs none.
    if engines.codex || had_codex {
        agents_block::remove(&agents_path(project_path), "skill", name);
    }
    Ok((hash_claude, hash_codex))
}

/// Switch a skill on or off in one engine's global folder. Only Puppeteer's own link is ever
/// created or removed there: a skill of that name the user keeps in HOME is reported, not touched.
pub fn switch_global(home: &Path, engine: &str, name: &str, source_path: &str, on: bool) -> Result<(), String> {
    let engine = skill_engine(engine)?;
    let dir = engine.home_dir.ok_or_else(|| format!("No global skills folder for {}", engine.id))?;
    let (dest, source) = (home.join(dir).join(name), Path::new(source_path));
    if on {
        project_links::link_if_free(home, &dest, source)
    } else {
        project_links::unlink_if_own(home, &dest, source).map(|_| ())
    }
}

/// Remove a skill's artifacts (legacy layout included) for the engines it was installed for.
/// Legacy copies Puppeteer can't vouch for are moved to the backups.
pub fn remove_skill_artifacts(
    project_path: &str,
    name: &str,
    source_path: &str,
    prev_claude: Option<&str>,
    prev_codex: Option<&str>,
) -> Result<(), String> {
    write_skill_artifacts(project_path, name, SkillEngines::NONE, source_path, prev_claude, prev_codex)
        .map(|_| ())
}

/// Every regular file under a skill folder as (relative path → bytes), skipping Finder litter.
pub(crate) fn read_skill_tree(dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let mut files = Vec::new();
    if !dir.is_dir() {
        return Ok(files);
    }
    for entry in WalkDir::new(dir).sort_by_file_name() {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().is_file() || entry.file_name() == ".DS_Store" {
            continue;
        }
        let rel = entry.path().strip_prefix(dir).map_err(|e| e.to_string())?.to_path_buf();
        let data = fs::read(entry.path()).map_err(|e| e.to_string())?;
        files.push((rel, data));
    }
    Ok(files)
}

/// Create or overwrite (by name) a library skill from a settings backup. A differing local folder
/// is moved to the legacy backups before the imported files are written; projects that use the
/// skill are re-synced. `files` paths must already be validated as relative. `skills_root` is the
/// library folder ([`skills_dir`]).
pub(crate) async fn import_backup_skill(
    skills_root: &Path,
    db: &Db,
    id_hint: &str,
    name: &str,
    description: &str,
    target: &str,
    files: &[(PathBuf, Vec<u8>)],
) -> Result<(crate::commands::settings_backup::Upsert, Vec<String>), String> {
    use crate::commands::settings_backup::Upsert;
    use sqlx::Row;
    validate_skill_name(name)?;
    validate_target(target)?;

    let local = sqlx::query("SELECT id, description, target, source_path FROM skills WHERE name = ? COLLATE NOCASE")
        .bind(name)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let dir = match &local {
        Some(row) => PathBuf::from(row.get::<String, _>("source_path")),
        None => skills_root.join(name),
    };

    let mut wanted: Vec<(PathBuf, Vec<u8>)> = files
        .iter()
        .filter(|(p, _)| p.file_name().is_some_and(|f| f != ".DS_Store"))
        .cloned()
        .collect();
    wanted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut current = read_skill_tree(&dir)?;
    current.sort_by(|a, b| a.0.cmp(&b.0));
    let same_files = current == wanted;
    if let Some(row) = &local {
        if same_files
            && row.get::<String, _>("description") == description
            && row.get::<String, _>("target") == target
        {
            return Ok((Upsert::Unchanged, Vec::new()));
        }
    }

    if !same_files {
        if dir.exists() {
            project_links::back_up_library_orphan(&dir, "skills")?;
        }
        for (rel, data) in &wanted {
            let out = dir.join(rel);
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(&out, data).map_err(|e| e.to_string())?;
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }

    let now = chrono::Utc::now().to_rfc3339();
    let source_path = dir.to_string_lossy().to_string();
    match local {
        Some(row) => {
            let id: String = row.get("id");
            sqlx::query("UPDATE skills SET description = ?, target = ?, updated_at = ? WHERE id = ?")
                .bind(description)
                .bind(target)
                .bind(&now)
                .bind(&id)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
            let failures = sync_skill_to_projects(db, &id).await.map_err(|e| e.to_string())?;
            Ok((Upsert::Updated, failures))
        }
        None => {
            let id_taken = sqlx::query("SELECT 1 FROM skills WHERE id = ?")
                .bind(id_hint)
                .fetch_optional(db)
                .await
                .map_err(|e| e.to_string())?
                .is_some();
            let id = if id_hint.is_empty() || id_taken { Uuid::new_v4().to_string() } else { id_hint.to_string() };
            sqlx::query("INSERT INTO skills (id, name, description, target, source_path, updated_at) VALUES (?, ?, ?, ?, ?, ?)")
                .bind(&id)
                .bind(name)
                .bind(description)
                .bind(target)
                .bind(&source_path)
                .bind(&now)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
            Ok((Upsert::Created, Vec::new()))
        }
    }
}

/// Sync a skill to every project that has it applied: (re)create links for the current name and
/// the engines each project has it switched on for. The skill's target is not applied here — it
/// is only the default for a project the skill is newly applied to. Content needs no copying —
/// projects link to the source. Returns one message per project that failed.
pub async fn sync_skill_to_projects(db: &Db, skill_id: &str) -> Result<Vec<String>> {
    use sqlx::Row;

    let skill = sqlx::query("SELECT name, source_path FROM skills WHERE id = ?")
        .bind(skill_id)
        .fetch_one(db)
        .await?;
    let name: String = skill.get("name");
    let source_path: String = skill.get("source_path");

    let rows = sqlx::query(
        "SELECT ps.project_id, ps.enabled_claude, ps.enabled_codex, ps.synced_hash_claude,
                ps.synced_hash_codex, p.path, p.name as project_name
         FROM project_skills ps
         JOIN projects p ON p.id = ps.project_id
         WHERE ps.skill_id = ?"
    )
    .bind(skill_id)
    .fetch_all(db)
    .await?;

    let mut failures = Vec::new();
    for row in rows {
        let project_id: String = row.get("project_id");
        let project_path: String = row.get("path");
        let project_name: String = row.get("project_name");

        let engines = SkillEngines::from_row(&row);
        let prev_claude: Option<String> = row.get("synced_hash_claude");
        let prev_codex: Option<String> = row.get("synced_hash_codex");
        let result = write_skill_artifacts(
            &project_path,
            &name,
            engines,
            &source_path,
            prev_claude.as_deref(),
            prev_codex.as_deref(),
        );
        let (next_claude, next_codex) = match result {
            Ok(hashes) => hashes,
            Err(e) => {
                failures.push(format!("{}: {}", project_name, e));
                continue;
            }
        };

        sqlx::query(
            "UPDATE project_skills SET synced_hash_claude = ?, synced_hash_codex = ? WHERE project_id = ? AND skill_id = ?"
        )
        .bind(&next_claude)
        .bind(&next_codex)
        .bind(&project_id)
        .bind(skill_id)
        .execute(db)
        .await?;
    }

    Ok(failures)
}
