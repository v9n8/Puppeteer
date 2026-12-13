//! Only standalone notifications on compatible events can be copied without
//! knowing the input and output protocol of an arbitrary Claude hook script.
use super::*;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    hooks: HashMap<String, Vec<Group>>,
    disable_all_hooks: bool,
    enabled_plugins: HashMap<String, bool>,
}

#[derive(Deserialize)]
struct Group {
    matcher: Option<String>,
    hooks: Vec<Value>,
}

pub(super) fn scan(claude: &Path, real_claude: &Path, report: &mut ScanReport) {
    let path = claude.join("settings.json");
    if !path.is_file() {
        return;
    }
    if !fs::canonicalize(&path).is_ok_and(|file| file == real_claude.join("settings.json")) {
        report.problem(&path, None, "Linked settings are not copied");
        return;
    }
    let settings = read_text(&path, MAX_TEXT_BYTES).ok()
        .and_then(|text| serde_json::from_str::<Settings>(&text).ok());
    let Some(settings) = settings else {
        report.problem(&path, None, "Could not parse Claude Global hooks or enabled plugins");
        return;
    };
    let mut events = serde_json::Map::new();
    let mut hooks = settings.hooks.into_iter().collect::<Vec<_>>();
    hooks.sort_by(|a, b| a.0.cmp(&b.0));
    for (event, groups) in hooks {
        for (index, group) in groups.into_iter().enumerate() {
            let item = format!("{event} #{}", index + 1);
            if settings.disable_all_hooks {
                report.problem(&path, Some(&item), "Claude disables all hooks in this file");
                continue;
            }
            let same_trigger = match (event.as_str(), group.matcher.as_deref()) {
                ("SessionStart" | "UserPromptSubmit" | "Stop" | "PreCompact" | "PostCompact", None | Some("")) => true,
                ("PreToolUse" | "PostToolUse" | "PermissionRequest", Some("Bash")) => true,
                _ => false,
            };
            if !same_trigger {
                report.problem(&path, Some(&item), "The Claude hook event or matcher needs manual conversion");
                continue;
            }
            let mut portable = Vec::new();
            for (index, hook) in group.hooks.into_iter().enumerate() {
                if portable_notification(&hook) {
                    portable.push(hook);
                } else {
                    report.problem(&path, Some(&format!("{item}.{}", index + 1)),
                        "The hook's command, options or input/output protocol needs manual conversion");
                }
            }
            if !portable.is_empty() {
                let mut entry = serde_json::json!({ "hooks": portable });
                if let Some(matcher) = group.matcher.filter(|value| !value.is_empty()) {
                    entry["matcher"] = Value::String(format!("^{matcher}$"));
                }
                let groups = events.entry(&event).or_insert_with(|| Value::Array(Vec::new()));
                groups.as_array_mut().expect("hook groups are arrays").push(entry);
            }
        }
    }
    for (plugin, enabled) in settings.enabled_plugins {
        if enabled {
            report.problem(&path, Some(&plugin), "Puppeteer Codex chat disables plugins that may start unmanaged MCP servers");
        }
    }
    if events.is_empty() {
        return;
    }
    let text = serde_json::json!({"hooks": events}).to_string();
    report.candidates.push(Candidate {
        id: "hook:codex-global-hooks".into(),
        kind: ImportKind::Hook,
        name: "hooks".into(),
        description: "Portable notifications for hooks.json. Codex reviews their trust before running them.".into(),
        origin: path.display().to_string(),
        target: Some("codex".into()),
        hash: crate::commands::memory::hash(text.as_bytes()),
        exists: false,
        mcp: None,
        payload: Payload::Text(text),
    });
}

fn portable_notification(hook: &Value) -> bool {
    let Some(entry) = hook.as_object() else { return false };
    if entry.get("type").and_then(Value::as_str) != Some("command")
        || entry.keys().any(|key| !matches!(key.as_str(), "type" | "command" | "timeout"))
        || entry.get("timeout").is_some_and(|value| !value.as_u64().is_some_and(|n| n > 0))
    {
        return false;
    }
    let Some(command) = entry.get("command").and_then(Value::as_str) else { return false };
    // These standalone shell builtins neither consume stdin nor reference any
    // files, environment variables, pipelines or Claude-only hook responses.
    if command.contains(['\n', '\r']) { return false; }
    let mut words = command.split_ascii_whitespace();
    match words.next() {
        Some("true") => words.next().is_none(),
        Some("echo") => words.all(|word|
            !word.starts_with('-') && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))),
        _ => false,
    }
}
