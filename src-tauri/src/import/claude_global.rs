//! Portable pieces of Claude Global. Keep this scan independent of the MCP
//! adapter so the cross-engine file import never reads Claude's login config.
use super::*;
use crate::commands::library_disk::codex::{markdown, skill_fields, PROMPT_MAX_BYTES};

pub(crate) fn scan(home: &Path, ctx: &ScanContext, projects: &[PathBuf]) -> ScanReport {
    let mut report = ScanReport::default();
    for (folder, kind) in [("skills", ImportKind::Skill), ("commands", ImportKind::Command)] {
        let dir = home.join(".claude").join(folder);
        let Ok(real_dir) = fs::canonicalize(&dir) else { continue };
        let paths = if kind == ImportKind::Skill { skill_dirs(&dir, ctx) } else { md_files(&dir, ctx) };
        for path in paths {
            let name = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
            let file = if kind == ImportKind::Skill { path.join("SKILL.md") } else { path.clone() };
            let local = [&path, &file].into_iter().all(|path| {
                readable_path(path, home, Scope::Global, ctx).is_ok_and(|real| {
                    real.starts_with(&real_dir) && !projects.iter().any(|project| real.starts_with(project) && !real_dir.starts_with(project))
                })
            });
            if !local || !fs::canonicalize(home.join(".claude")).is_ok_and(|root| real_dir == root.join(folder))
                || projects.iter().any(|project| real_dir.starts_with(project) && !home.starts_with(project))
            {
                report.problem(&path, Some(name), "Links outside the Claude Global folder are not imported");
                continue;
            }
            let candidate = if kind == ImportKind::Skill {
                skill_candidate(&mut report, home, Scope::Global, ctx, &path, "claude")
            } else {
                text_candidate(&mut report, home, Scope::Global, ctx, kind, &path, None, None)
            };
            let Some(mut candidate) = candidate else { continue };
            let result = match &mut candidate.payload {
                Payload::Text(text) => convert_prompt(name, text).map(|converted| *text = converted),
                Payload::SkillDir(dir) => check_skill(dir).map(|name| candidate.name = library_name(&name)),
                Payload::Mcp(_) => unreachable!(),
            };
            match result {
                Ok(()) => report.candidates.push(candidate),
                Err(reason) => report.problem(&path, Some(name), reason),
            }
        }
    }
    report
}

fn check_skill(dir: &Path) -> Result<String, String> {
    crate::commands::library_disk::replace::check_tree(dir)?;
    let text = read_text(&dir.join("SKILL.md"), MAX_TEXT_BYTES)?;
    skill_fields(&text).map(|(name, _)| name)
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
    if body.contains("!`") || body.lines().any(|line| line.trim_start().starts_with("```!")) || body.contains("$CLAUDE_") || body.contains("${CLAUDE_")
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
