//! Codex's own item formats. A custom agent is a TOML file that must declare the strings `name`,
//! `description` and `developer_instructions`; a custom prompt is capped at the size Puppeteer's
//! Codex sidecar still loads (sidecar-codex/codex-prompts.mjs `MAX_PROMPT_BYTES`).

use super::{Folder, ItemKind, MAX_BYTES};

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
