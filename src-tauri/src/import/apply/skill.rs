use crate::commands::library_disk::replace;
use crate::commands::skills;
use std::fs;
use std::path::{Path, PathBuf};
use super::with_frontmatter_name;

/// A whole skill folder read into memory.
pub(super) const MAX_SKILL_BYTES: usize = 20 * 1024 * 1024;

pub(super) struct SkillFile {
    relative: PathBuf,
    bytes: Vec<u8>,
    permissions: fs::Permissions,
}

/// Write a skill's files as the folder `at` (a staging path [`replace::install`] moves in place).
pub(super) fn write_skill(at: &Path, files: &[SkillFile]) -> std::io::Result<()> {
    for file in files {
        let path = at.join(&file.relative);
        fs::create_dir_all(path.parent().unwrap_or(at))?;
        fs::write(&path, &file.bytes)?;
        fs::set_permissions(&path, file.permissions.clone())?;
    }
    fs::create_dir_all(at)
}

pub(crate) fn validate_portable_tree(dir: &Path) -> Result<(), String> {
    replace::check_tree(dir)?;
    let home = crate::home::home_dir();
    let app_data = crate::data_root::root_dir().ok();
    let secret = crate::remote::guard::SecretPaths::new(home.as_deref(), app_data.as_deref());
    let mut bytes = 0u64;
    for item in walkdir::WalkDir::new(dir).min_depth(1) {
        let item = item.map_err(|e| e.to_string())?;
        let name = item.file_name().to_string_lossy().to_ascii_lowercase();
        if matches!(name.as_str(), ".git" | ".claude" | ".codex" | ".agents" | "projects" | "sessions")
            || crate::remote::guard::SECRET_HOME_FILES.iter().any(|rel| rel.rsplit('/').next() == Some(name.as_str()))
            || secret.denies(item.path())
        {
            return Err("The skill contains a credential, history or project path and needs manual review".into());
        }
        if item.file_type().is_file() {
            bytes = bytes.saturating_add(item.metadata().map_err(|e| e.to_string())?.len());
            if bytes > MAX_SKILL_BYTES as u64 {
                return Err(format!("skill folder larger than {MAX_SKILL_BYTES} bytes"));
            }
        }
    }
    Ok(())
}

/// The skill folder's files, with SKILL.md's `name:` set to `name`.
pub(super) fn skill_files(dir: &Path, name: &str, codex_global: bool) -> Result<Vec<SkillFile>, String> {
    if codex_global {
        validate_portable_tree(dir)?;
    }
    let mut files = skills::read_skill_tree(dir)?;
    if files.iter().map(|(_, data)| data.len()).sum::<usize>() > MAX_SKILL_BYTES {
        return Err(format!("skill folder larger than {MAX_SKILL_BYTES} bytes"));
    }
    let skill_md = files.iter_mut().find(|(p, _)| p == Path::new("SKILL.md")).ok_or("SKILL.md is missing")?;
    let text = String::from_utf8(std::mem::take(&mut skill_md.1)).map_err(|_| "SKILL.md is not UTF-8 text")?;
    let entries = if codex_global {
        let path = Path::new("agents/openai.yaml");
        let metadata = files.iter().position(|(p, _)| p == path);
        let openai = metadata.map(|i| std::str::from_utf8(&files[i].1).map_err(|_| "Invalid UTF-8 in agents/openai.yaml")).transpose()?;
        let (markdown, metadata_text) = super::super::claude_global::skill_metadata(&text, openai)?;
        let (_, bytes) = files.iter_mut().find(|(p, _)| p == Path::new("SKILL.md")).ok_or("SKILL.md is missing")?;
        *bytes = crate::commands::library_disk::codex::renamed_skill(&markdown, name)?.into_bytes();
        if let Some(i) = metadata {
            if let Some(metadata_text) = metadata_text { files[i].1 = metadata_text.into_bytes(); }
            None
        } else {
            metadata_text
        }
    } else {
        skill_md.1 = with_frontmatter_name(&text, name).into_bytes();
        None
    };
    let copied = files.into_iter().map(|(relative, bytes)| {
        let permissions = fs::symlink_metadata(dir.join(&relative)).map_err(|e| e.to_string())?.permissions();
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            fs::Permissions::from_mode(permissions.mode() & 0o777)
        };
        Ok(SkillFile { relative, bytes, permissions })
    }).collect::<Result<Vec<_>, String>>()?;
    let Some(metadata) = entries else { return Ok(copied) };
    let mut copied = copied;
    let permissions = copied.iter().find(|file| file.relative == Path::new("SKILL.md"))
        .ok_or("SKILL.md is missing")?.permissions.clone();
    copied.push(SkillFile { relative: "agents/openai.yaml".into(), bytes: metadata.into_bytes(), permissions });
    Ok(copied)
}
