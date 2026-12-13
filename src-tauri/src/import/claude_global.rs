//! Portable pieces of Claude Global. Keep this scan independent of the MCP
//! adapter so the cross-engine file import never reads Claude's login config.
use super::*;
use crate::commands::library_disk::codex::{markdown, skill_fields, PROMPT_MAX_BYTES};

#[cfg(test)]
pub(crate) fn scan(home: &Path, ctx: &ScanContext, projects: &[PathBuf]) -> ScanReport {
    scan_dir(&home.join(".claude"), ctx, projects)
}

mod settings;

pub(super) fn detect(dir: &Path, ctx: &ScanContext) -> Vec<ImportKind> {
    let mut kinds = Vec::new();
    if !skill_dirs(&dir.join("skills"), ctx).is_empty() { kinds.push(ImportKind::Skill); }
    if !md_files(&dir.join("agents"), ctx).is_empty() { kinds.push(ImportKind::Agent); }
    if !md_files(&dir.join("commands"), ctx).is_empty() { kinds.push(ImportKind::Command); }
    if dir.join("CLAUDE.md").is_file() || !md_files(&dir.join("rules"), ctx).is_empty() { kinds.push(ImportKind::Rule); }
    if dir.join("settings.json").is_file() { kinds.push(ImportKind::Hook); }
    kinds
}

pub(super) fn scan_dir(claude: &Path, ctx: &ScanContext, projects: &[PathBuf]) -> ScanReport {
    let mut report = ScanReport::default();
    let Ok(real_claude) = fs::canonicalize(claude) else { return report };
    if projects.iter().any(|project| real_claude.starts_with(project)
        && !claude.parent().and_then(|p| fs::canonicalize(p).ok()).is_some_and(|p| p.starts_with(project)))
    {
        report.problem(claude, None, "Claude Global resolves into a registered project");
        return report;
    }
    for (folder, kind) in [("skills", ImportKind::Skill), ("commands", ImportKind::Command), ("agents", ImportKind::Agent)] {
        let dir = claude.join(folder);
        let Ok(real_dir) = fs::canonicalize(&dir) else { continue };
        let paths = if kind == ImportKind::Skill { skill_dirs(&dir, ctx) } else { md_files(&dir, ctx) };
        for path in paths {
            if path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.')) {
                continue;
            }
            let name = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
            let file = if kind == ImportKind::Skill { path.join("SKILL.md") } else { path.clone() };
            let local = [&path, &file].into_iter().all(|path| {
                readable_path(path, claude, Scope::Global, ctx).is_ok_and(|real| {
                    real.starts_with(&real_dir) && !projects.iter().any(|project| real.starts_with(project) && !real_dir.starts_with(project))
                })
            });
            if !local || real_dir != real_claude.join(folder)
                || projects.iter().any(|project| real_dir.starts_with(project) && !real_claude.starts_with(project))
            {
                report.problem(&path, Some(name), "Links outside the Claude Global folder are not imported");
                continue;
            }
            let candidate = if kind == ImportKind::Skill {
                skill_candidate(&mut report, claude, Scope::Global, ctx, &path, "claude")
            } else {
                text_candidate(&mut report, claude, Scope::Global, ctx, kind, &path, None, None)
            };
            let Some(mut candidate) = candidate else { continue };
            let result = match &mut candidate.payload {
                Payload::Text(text) if kind == ImportKind::Agent => convert_agent(text).map(|(name, description, converted)| {
                    candidate.name = name;
                    candidate.description = description;
                    *text = converted;
                }),
                Payload::Text(text) => convert_prompt(name, text).map(|converted| *text = converted),
                Payload::SkillDir(dir) => check_skill(dir, &real_claude).map(|name| candidate.name = library_name(&name)),
                Payload::Mcp(_) => unreachable!(),
            };
            match result {
                Ok(()) => {
                    candidate.target = Some("codex".into());
                    report.candidates.push(candidate);
                }
                Err(reason) => report.problem(&path, Some(name), reason),
            }
        }
    }
    scan_instructions(claude, &real_claude, ctx, &mut report);
    settings::scan(claude, &real_claude, &mut report);
    report
}

fn scan_instructions(claude: &Path, real_claude: &Path, ctx: &ScanContext, report: &mut ScanReport) {
    let memory = claude.join("CLAUDE.md");
    let rules = claude.join("rules");
    let paths = std::iter::once(memory).filter(|path| path.is_file()).chain(md_files(&rules, ctx));
    let mut sections = Vec::new();
    let mut origin = None;
    for path in paths {
        let filename = path.file_name().unwrap_or_default();
        let Some(relative) = path.strip_prefix(claude).ok() else { continue };
        let local = fs::canonicalize(&path).is_ok_and(|real| real == real_claude.join(relative))
            && fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
        if !local {
            report.problem(&path, filename.to_str(), "Instruction links are not copied into Codex Global");
            continue;
        }
        let Ok(text) = read_text(&path, MAX_TEXT_BYTES) else {
            report.problem(&path, filename.to_str(), "Could not read global instructions");
            continue;
        };
        let body = match markdown(&text) {
            Ok(None) => &text,
            Ok(Some((header, body))) if header.trim().is_empty() => body,
            _ => {
                report.problem(&path, filename.to_str(), "Claude rule front matter and path scopes need manual conversion");
                continue;
            }
        };
        if claude_runtime_reference(body) || body.lines().any(|line| line.trim_start().starts_with('@')) {
            report.problem(&path, filename.to_str(), "Claude imports and Claude runtime paths need manual conversion");
            continue;
        }
        if !body.trim().is_empty() {
            sections.push(body.trim().to_string());
            origin.get_or_insert(path);
        }
    }
    let Some(origin) = origin else { return };
    let mut text = sections.join("\n\n");
    text.push('\n');
    if text.len() > 32 * 1024 {
        report.problem(&origin, Some("AGENTS.md"), "Combined instructions exceed Codex's default 32 KiB document limit");
        return;
    }
    report.candidates.push(Candidate {
        id: "rule:codex-global-instructions".into(),
        kind: ImportKind::Rule,
        name: "AGENTS".into(),
        description: "Global memory and unconditional rules for AGENTS.md".into(),
        origin: origin.display().to_string(),
        target: Some("codex".into()),
        hash: crate::commands::memory::hash(text.as_bytes()),
        exists: false,
        mcp: None,
        payload: Payload::Text(text),
    });
}

fn convert_agent(text: &str) -> Result<(String, String, String), String> {
    let (header, body) = markdown(text)?.ok_or("A Claude agent needs YAML front matter")?;
    let fields: serde_yaml::Mapping = serde_yaml::from_str(header).map_err(|_| "Invalid agent front matter")?;
    let string = |field: &str| fields.get(field).and_then(serde_yaml::Value::as_str).map(str::trim)
        .filter(|value| !value.is_empty()).ok_or_else(|| format!("An agent requires a non-empty {field}"));
    let name = string("name")?;
    if name != library_name(name) || !prompt_name_ok(name) {
        return Err("The agent name cannot be used as a Codex role name".into());
    }
    let description = string("description")?;
    if body.trim().is_empty() || claude_runtime_reference(body) {
        return Err("The agent has no portable instructions or references Claude runtime paths".into());
    }
    let mut config = toml::Table::new();
    for (key, value) in [("name", name), ("description", description), ("developer_instructions", body.trim())] {
        config.insert(key.into(), toml::Value::String(value.into()));
    }
    for (key, value) in &fields {
        match key.as_str() {
            Some("name" | "description") => {}
            Some("model") if value.as_str() == Some("inherit") => {}
            Some("effort") => {
                let effort = match value.as_str() {
                    Some(value @ ("low" | "medium" | "high")) => value,
                    Some("max") => "xhigh",
                    _ => return Err("The Claude agent effort needs manual conversion".into()),
                };
                config.insert("model_reasoning_effort".into(), toml::Value::String(effort.into()));
            }
            Some(key) => return Err(format!("Claude agent field {key} needs manual conversion")),
            None => return Err("Agent front matter keys must be strings".into()),
        }
    }
    Ok((name.into(), description.into(), config.to_string()))
}

fn claude_runtime_reference(text: &str) -> bool {
    ["~/.claude/", "/.claude/", "$CLAUDE_", "${CLAUDE_", "${CLAUDE_PLUGIN_ROOT}"]
        .iter().any(|pattern| text.contains(pattern))
}

fn check_skill(dir: &Path, claude: &Path) -> Result<String, String> {
    super::apply::skill::validate_portable_tree(dir)?;
    let text = read_text(&dir.join("SKILL.md"), MAX_TEXT_BYTES)?;
    let (header, body) = markdown(&text)?.ok_or("A skill needs YAML front matter")?;
    let fields: serde_yaml::Mapping = serde_yaml::from_str(header).map_err(|_| "Invalid skill front matter")?;
    for key in fields.keys() {
        if !matches!(key.as_str(), Some("name" | "description" | "license" | "compatibility" | "metadata" | "disable-model-invocation")) {
            return Err("Skill front matter changes Claude invocation or permissions and needs manual conversion".into());
        }
    }
    let global_path = claude.to_string_lossy();
    let mentions_claude = |text: &str| claude_runtime_reference(text) || text.contains(global_path.as_ref());
    if mentions_claude(body) {
        return Err("Skill instructions reference the Claude Global home and need manual conversion".into());
    }
    for (path, bytes) in crate::commands::skills::read_skill_tree(dir)? {
        if path != Path::new("SKILL.md") && std::str::from_utf8(&bytes).is_ok_and(mentions_claude) {
            return Err(format!("{} references the Claude runtime and needs manual conversion", path.display()));
        }
    }
    let existing = dir.join("agents/openai.yaml");
    let openai = if existing.is_file() { Some(read_text(&existing, MAX_TEXT_BYTES)?) } else { None };
    skill_metadata(&text, openai.as_deref())?;
    skill_fields(&text).map(|(name, _)| name)
}

pub(super) fn skill_metadata(text: &str, openai: Option<&str>) -> Result<(String, Option<String>), String> {
    let (header, body) = markdown(text)?.ok_or("A skill needs YAML front matter")?;
    let mut fields: serde_yaml::Mapping = serde_yaml::from_str(header).map_err(|_| "Invalid skill front matter")?;
    match fields.remove("disable-model-invocation") {
        None => Ok((text.into(), None)),
        Some(value) if value.as_bool() == Some(false) => {
            let header = serde_yaml::to_string(&fields).map_err(|_| "Invalid skill front matter")?;
            Ok((format!("---\n{header}---\n{body}"), None))
        }
        Some(value) if value.as_bool() == Some(true) => {
            let header = serde_yaml::to_string(&fields).map_err(|_| "Invalid skill front matter")?;
            let mut document: serde_yaml::Mapping = match openai {
                Some(existing) => serde_yaml::from_str(existing).map_err(|_| "Invalid agents/openai.yaml")?,
                None => Default::default(),
            };
            let policy = document.entry("policy".into()).or_insert_with(|| serde_yaml::Value::Mapping(Default::default()));
            let policy = policy.as_mapping_mut().ok_or("Invalid agents/openai.yaml policy")?;
            if policy.get("allow_implicit_invocation").is_some_and(|value| value.as_bool() != Some(false)) {
                return Err("Existing Codex policy conflicts with Claude's manual-only skill".into());
            }
            policy.insert("allow_implicit_invocation".into(), false.into());
            let metadata = serde_yaml::to_string(&document).map_err(|_| "Invalid agents/openai.yaml")?;
            Ok((format!("---\n{header}---\n{body}"), Some(metadata)))
        }
        Some(_) => Err("disable-model-invocation must be a boolean".into()),
    }
}

pub(super) fn prompt_name_ok(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !matches!(name.to_ascii_lowercase().as_str(), "compact" | "review" | "init" | "clear")
}

fn convert_prompt(name: &str, text: &str) -> Result<String, String> {
    let text = text.trim_start_matches('\u{feff}');
    if !prompt_name_ok(name) || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        return Err("The command name is reserved or cannot be called by this importer".into());
    }
    let (header, body) = markdown(text)?.unwrap_or(("", text));
    if body.trim().is_empty() {
        return Err("The command body is empty".into());
    }
    if body.contains("!`") || body.lines().any(|line| line.trim_start().starts_with("```!")) || claude_runtime_reference(body)
        || body.split_whitespace().any(|word| word.starts_with('@') && word.len() > 1)
    {
        return Err("Claude shell expansion, file references and Claude session variables need manual conversion".into());
    }
    let mut converted = String::from("---\nargument-style: claude\n");
    if !header.trim().is_empty() {
        let fields: serde_yaml::Mapping = serde_yaml::from_str(header).map_err(|_| "Invalid command front matter")?;
        for (key, value) in fields {
            match key.as_str() {
                Some("description" | "argument-hint") => {
                    let key = key.as_str().unwrap();
                    let value = value.as_str().filter(|text| !text.contains(['\r', '\n']))
                        .ok_or_else(|| format!("Claude field {key} must be a single line of text"))?;
                    converted.push_str(&format!("{key}: {value}\n"));
                }
                Some("disable-model-invocation") if value.as_bool() == Some(true) => {}
                Some(key) => return Err(format!("Claude field {key} needs manual conversion")),
                None => return Err("Command front matter keys must be strings".into()),
            }
        }
    }
    converted.push_str("---\n");
    converted.push_str(body);
    if converted.len() > PROMPT_MAX_BYTES {
        return Err("Converted command exceeds the Puppeteer prompt size limit".into());
    }
    Ok(converted)
}
