//! What each sensitive key of one settings file grants, for the trust dialog. Env values
//! never leave (names only); every shown text goes through [`redact`] and then the cap, so
//! a token in a helper command or a rule is not displayed and a cut cannot leave half of one.

use super::grants;
use crate::runs::transcript::redact;
use serde::Serialize;
use serde_json::{Map, Value};

/// Items shown per key and file; the rest are counted in [`KeyDetail::more`].
pub const MAX_ITEMS: usize = 20;
/// Characters shown per item; a longer one ends with `…`.
pub const MAX_CHARS: usize = 200;
/// A rule for one of these with no specifier, or only a wildcard, lets the project run any
/// command, fetch any URL or write any file without asking.
const BROAD_TOOLS: [&str; 6] = ["Bash", "WebFetch", "Edit", "Write", "MultiEdit", "NotebookEdit"];
/// The ones whose rule takes a path.
const FILE_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrustItem {
    pub text: String,
    pub broad: bool,
}

/// What one key of one file grants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyDetail {
    pub file: String,
    pub key: String,
    pub items: Vec<TrustItem>,
    pub more: usize,
}

/// One entry per key of `keys` found in `map`. Broad items come first, so the cap never
/// hides one behind "and N more".
pub(super) fn for_keys(file: &str, map: &Map<String, Value>, keys: &[&str]) -> Vec<KeyDetail> {
    keys.iter()
        .map(|key| {
            let mut all = super::value_at(map, key).map(|value| raw_items(key, value)).unwrap_or_default();
            all.sort_by_key(|(_, broad)| !broad);
            let items = all.iter().take(MAX_ITEMS).map(|(text, broad)| TrustItem { text: shown(text), broad: *broad }).collect();
            KeyDetail { file: file.to_string(), key: key.to_string(), items, more: all.len().saturating_sub(MAX_ITEMS) }
        })
        .collect()
}

/// (raw text, broad) of each thing `value` grants under `key`.
fn raw_items(key: &str, value: &Value) -> Vec<(String, bool)> {
    let plain = |text: String| vec![(text, false)];
    match (key, value) {
        // Only the names: an env value is never read into a string.
        ("env", Value::Object(vars)) => vars.keys().map(|name| (name.clone(), false)).collect(),
        ("env", _) => Vec::new(),
        ("permissions.allow", Value::Array(rules)) => list(rules, broad_rule),
        ("permissions.additionalDirectories", Value::Array(dirs)) => list(dirs, broad_dir),
        // A lone string is read as one entry: flagged rather than missed if the CLI accepts it.
        ("permissions.allow", Value::String(_)) => list(std::slice::from_ref(value), broad_rule),
        ("permissions.additionalDirectories", Value::String(_)) => list(std::slice::from_ref(value), broad_dir),
        ("enabledPlugins", Value::Object(plugins)) => {
            plugins.iter().filter(|(_, on)| grants(on)).map(|(name, _)| (name.clone(), false)).collect()
        }
        ("enabledPlugins", Value::Array(plugins)) => list(plugins, |_| false),
        ("statusLine", Value::Object(line)) => plain(line.get("command").and_then(Value::as_str).map_or_else(|| compact(value), str::to_string)),
        ("hooks", Value::Object(events)) => events.iter().flat_map(|(event, groups)| hooks(event, groups)).map(|t| (t, false)).collect(),
        ("extraKnownMarketplaces", Value::Object(markets)) => {
            markets.iter().map(|(name, market)| (format!("{name}: {}", source(market)), false)).collect()
        }
        (_, Value::String(text)) => plain(text.clone()),
        _ => plain(compact(value)),
    }
}

/// The array's granting elements: strings as they are, anything else as JSON.
fn list(values: &[Value], broad: fn(&str) -> bool) -> Vec<(String, bool)> {
    values
        .iter()
        .filter(|v| grants(v))
        .map(|v| match v.as_str() {
            Some(text) => (text.to_string(), broad(text)),
            None => (compact(v), false),
        })
        .collect()
}

/// `<Event> [<matcher>]: <command>` per hook of one event; `<type> <target>` for a hook that
/// runs no command (its URL, MCP tool or prompt), its type alone when it names none.
fn hooks(event: &str, groups: &Value) -> Vec<String> {
    let Some(groups) = groups.as_array() else { return vec![format!("{event}: {}", compact(groups))] };
    groups
        .iter()
        .flat_map(|group| {
            let matcher = group.get("matcher").and_then(Value::as_str).filter(|m| !m.is_empty());
            let head = matcher.map_or_else(|| event.to_string(), |m| format!("{event} [{m}]"));
            match group.get("hooks").and_then(Value::as_array) {
                Some(list) => list
                    .iter()
                    .map(|hook| format!("{head}: {}", hook_runs(hook)))
                    .collect(),
                None => vec![format!("{head}: {}", compact(group))],
            }
        })
        .collect()
}

fn hook_runs(hook: &Value) -> String {
    let text = |k: &str| hook.get(k).and_then(Value::as_str);
    if let Some(command) = text("command") {
        return command.to_string();
    }
    let target = match (text("server"), text("tool")) {
        (Some(server), Some(tool)) => Some(format!("{server}/{tool}")),
        _ => text("url").or_else(|| text("prompt")).map(str::to_string),
    };
    match (text("type"), target) {
        (Some(kind), Some(target)) => format!("{kind} {target}"),
        (None, Some(target)) => target,
        (Some(kind), None) => kind.to_string(),
        (None, None) => compact(hook),
    }
}

/// Where a marketplace is fetched from: its repo, URL or path, else its source as JSON; plus
/// the command a URL source runs to get its request headers.
fn source(market: &Value) -> String {
    let Some(source) = market.get("source") else { return compact(market) };
    let from = ["repo", "url", "path"]
        .iter()
        .find_map(|k| source.get(k).and_then(Value::as_str))
        .map_or_else(|| compact(source), str::to_string);
    match source.get("headersHelper").and_then(Value::as_str) {
        Some(helper) => format!("{from} (headersHelper: {helper})"),
        None => from,
    }
}

fn compact(value: &Value) -> String {
    value.to_string()
}

/// Redacted first, then capped: the cut works on text that holds no credential any more.
fn shown(text: &str) -> String {
    let text = redact(text);
    if text.chars().count() <= MAX_CHARS {
        return text;
    }
    let mut cut: String = text.chars().take(MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// `Bash`, `Bash(*)`, `Bash(:*)`, `WebFetch(domain:*)` and the like: a broad tool with no
/// specifier, or one made only of wildcards; or a file-writing tool over the whole disk
/// (`Edit(//**)`) or the home folder (`Write(~/**)`). Case-sensitive, like the CLI's rules.
fn broad_rule(rule: &str) -> bool {
    let rule = rule.trim();
    let (tool, spec) = match rule.split_once('(') {
        Some((tool, rest)) => match rest.strip_suffix(')') {
            Some(spec) => (tool, spec),
            None => return false,
        },
        None => (rule, ""),
    };
    // `/x` is relative to the settings file's folder; `//x` is absolute.
    let whole_tree = || matches!(spec.trim().trim_end_matches('*'), "//" | "~" | "~/");
    BROAD_TOOLS.contains(&tool)
        && (spec.chars().all(|c| matches!(c, '*' | ':' | ' '))
            || (tool == "WebFetch" && spec.trim() == "domain:*")
            || (FILE_TOOLS.contains(&tool) && whole_tree()))
}

/// The whole disk (`/`, a Windows drive root such as `C:\`) or the home folder.
fn broad_dir(dir: &str) -> bool {
    let dir = dir.trim();
    let drive = |d: &[u8]| d.len() >= 2 && d[0].is_ascii_alphabetic() && d[1] == b':' && d[2..].iter().all(|b| matches!(b, b'/' | b'\\'));
    !dir.is_empty() && (matches!(dir.trim_end_matches('/'), "" | "~") || drive(dir.as_bytes()))
}

#[cfg(test)]
#[path = "project_trust_details_tests.rs"]
mod tests;
