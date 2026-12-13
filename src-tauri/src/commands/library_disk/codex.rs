//! Codex's own item formats. A custom agent is a TOML file that must declare the strings `name`,
//! `description` and `developer_instructions`; a custom prompt is capped at the size Puppeteer's
//! Codex sidecar still loads (sidecar-codex/codex-prompts.mjs `MAX_PROMPT_BYTES`).

use super::{config, Folder, ItemKind, LibraryItem, Roots, MAX_BYTES};
use std::{fs, path::Path};

pub(crate) fn markdown(text: &str) -> Result<Option<(&str, &str)>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let Some((first, rest)) = text.split_once('\n') else {
        return if text.trim() == "---" { Err("Front matter is missing its closing ---".into()) } else { Ok(None) };
    };
    if first.trim() != "---" {
        return Ok(None);
    }
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim() == "---" {
            return Ok(Some((&rest[..end], &rest[end + line.len()..])));
        }
        end += line.len();
    }
    Err("Front matter is missing its closing ---".into())
}

pub(crate) fn skill_fields(text: &str) -> Result<(String, String), String> {
    let (fields, _) = skill_markdown(text)?;
    Ok((skill_field(&fields, "name")?, skill_field(&fields, "description")?))
}

fn skill_field(fields: &serde_yaml::Mapping, key: &str) -> Result<String, String> {
    fields.get(key).and_then(serde_yaml::Value::as_str).map(str::trim)
        .filter(|s| !s.is_empty()).map(str::to_string)
        .ok_or_else(|| format!("Codex skills require {key} in SKILL.md"))
}

fn skill_markdown(text: &str) -> Result<(serde_yaml::Mapping, &str), String> {
    let (header, body) = markdown(text)?.ok_or("Codex skills require front matter in SKILL.md")?;
    let fields = serde_yaml::from_str(header).map_err(|_| "Invalid skill front matter")?;
    Ok((fields, body))
}

pub(crate) fn renamed_skill(text: &str, name: &str) -> Result<String, String> {
    let (mut fields, body) = skill_markdown(text)?;
    skill_field(&fields, "description")?;
    if skill_field(&fields, "name")? == name {
        return Ok(text.to_string());
    }
    fields.insert("name".into(), name.into());
    let header = serde_yaml::to_string(&fields).map_err(|_| "Invalid skill front matter")?;
    Ok(format!("---\n{header}---\n{body}"))
}

pub(super) fn skill_entries(dir: &Path) -> Vec<String> {
    // Codex descends into ordinary directories within a user skill root. Leave
    // hidden entries (including .system) and symlinked subtrees out of the walk.
    walkdir::WalkDir::new(dir).min_depth(1).max_depth(32).sort_by_file_name().into_iter()
        .filter_entry(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("SKILL.md").is_file())
        .filter_map(|entry| entry.path().strip_prefix(dir).ok()?.to_str().map(str::to_string))
        .collect()
}

pub(super) fn mark_disabled_skills(items: &mut [LibraryItem], roots: &Roots) {
    let Ok(Some(text)) = config::codex::read_config(roots.config_home(), "config.toml", &roots.secret) else { return };
    let Ok(config) = text.parse::<toml::Table>() else { return };
    let Some(entries) = config.get("skills").and_then(|skills| skills.get("config")).and_then(toml::Value::as_array) else { return };
    for item in items.iter_mut().filter(|item| item.engine == "codex" && item.kind == ItemKind::Skill) {
        let real = fs::canonicalize(&item.path).ok();
        let enabled = entries.iter().filter_map(|entry| {
            let enabled = entry.get("enabled")?.as_bool()?;
            if let Some(name) = entry.get("name").and_then(toml::Value::as_str) {
                return (name == item.name).then_some(enabled);
            }
            let configured = Path::new(entry.get("path")?.as_str()?);
            let path = match configured.strip_prefix("~") {
                Ok(rest) => roots.home.join(rest),
                Err(_) => configured.to_path_buf(),
            };
            (real.is_some() && path.is_absolute() && fs::canonicalize(path).ok() == real).then_some(enabled)
        }).next_back();
        if enabled == Some(false) {
            item.warning = Some("Disabled in Codex config.toml".into());
        }
    }
}

pub(crate) const PROMPT_MAX_BYTES: usize = 64 * 1024;

/// The agent's declared name and description, or why Codex would reject the file. The parse
/// error says where, never what: the file may hold a token.
pub(super) fn agent_fields(content: &str) -> Result<(String, String), String> {
    let table: toml::Table = content.parse().map_err(|e: toml::de::Error| {
        let line = e.span().map_or(0, |s| content[..s.start.min(content.len())].matches('\n').count() + 1);
        format!("Not a valid Codex agent: invalid TOML (line {line})")
    })?;
    let field = |key: &str| {
        table
            .get(key)
            .and_then(toml::Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("Not a valid Codex agent: \"{key}\" must be a non-empty string"))
    };
    let name = field("name")?;
    let description = field("description")?;
    field("developer_instructions")?;
    Ok((name, description))
}

/// Whether a prompt named `name` can be called as `/name` (sidecar-codex/codex-prompts.mjs `NAME`;
/// the sidecar skips any other).
pub(super) fn prompt_name_ok(name: &str) -> bool {
    if matches!(name, "compact" | "review" | "init" | "clear") || name.starts_with("skill:") {
        return false;
    }
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

/// A new agent that Codex accepts as is.
pub(super) fn agent_template(name: &str) -> String {
    let name = toml::Value::String(name.to_string());
    format!(
        "name = {name}\ndescription = \"Describe when Codex should use this agent.\"\ndeveloper_instructions = \"\"\"\nDescribe this agent's role and how it works.\n\"\"\"\n"
    )
}

/// Refuse content this item's engine would not load: too large, an invalid Codex agent, or a
/// Codex prompt over the sidecar's limit.
pub(super) fn check_content(folder: &Folder, content: &str) -> Result<(), String> {
    if content.len() as u64 > MAX_BYTES {
        return Err(format!("Content is too large ({} bytes, limit {MAX_BYTES})", content.len()));
    }
    if folder.engine != "codex" {
        return Ok(());
    }
    match folder.kind {
        ItemKind::Agent => agent_fields(content).map(|_| ()),
        ItemKind::Command if content.len() > PROMPT_MAX_BYTES => {
            Err(format!("A Codex prompt is limited to {PROMPT_MAX_BYTES} bytes ({} given)", content.len()))
        }
        ItemKind::Command => markdown(content).map(|_| ()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_is_a_valid_agent_and_bad_files_are_refused() {
        assert_eq!(agent_fields(&agent_template("rev \"x\"")).unwrap().0, "rev \"x\"");
        for bad in ["name = ", "name = \"a\"\ndescription = \"b\"", "name = 1\ndescription = \"b\"\ndeveloper_instructions = \"c\""] {
            assert!(agent_fields(bad).is_err(), "{bad}");
        }
        for (name, ok) in [("plan", true), ("v2.fix:all-now_x", true), ("my plan", false), ("kế-hoạch", false), ("-x", false), ("_x", false), ("", false)] {
            assert_eq!(prompt_name_ok(name), ok, "{name}");
        }
        let err = agent_fields("token = \"SECRET\"\n[").unwrap_err();
        assert!(err.contains("line 2") && !err.contains("SECRET"), "{err}");
    }
}
