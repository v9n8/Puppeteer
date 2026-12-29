//! The per-item side of a backup import: before the import, every selectable entry of the file is
//! compared with this machine (`new` / `overwrite` / `identical`, `keepLocal` for an older note or
//! a worktree script whose phase has commands here);
//! at import, the entries the user unticked are taken out of the bundle before anything is
//! written. Both sides build an entry's key with [`item_key`] from the same per-section rules,
//! which copy how each `import_*` finds its local counterpart. A module of its own because
//! `settings_backup.rs` is over the file-size cap.
//!
//! "Identical" compares a SHA-256 of canonical JSON (keys sorted at every level, no spaces) of
//! the entry as export writes it, without the fields that differ per machine (ids, timestamps,
//! the project path that is the key). The local side is a fresh `collect` without secrets.

use super::gate::{self, Preview};
use super::home_remap::{is_foreign, native_home};
use super::notes_backup::is_newer;
use super::{collect, read_bundle, remap_home, Bundle, ProjectRef, SecretPayload};
use crate::commands::mcp::McpServer;
use crate::commands::worktree_scripts_backup::ScriptEntry;
use crate::db::Db;
use crate::runs::bin_locations::{current_os, Os};
use crate::runs::broker::policy::terraform_providers::is_invisible;
use crate::runs::transcript::redact;
use crate::slack_threads::untrusted::one_line;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use tauri::AppHandle;

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ItemState {
    New,
    Overwrite,
    Identical,
    /// A note whose local copy is at least as new, or a worktree script whose project here already
    /// has commands for its phase: the import leaves it.
    KeepLocal,
}

/// One selectable entry of the backup as the import dialog lists it. No value, hash, file data or
/// secret: only what the user needs to pick, and for an entry that runs something (MCP server,
/// worktree script) only its launch command, redacted and capped.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ItemPreview {
    pub(super) section: &'static str,
    pub(super) key: String,
    pub(super) label: String,
    pub(super) state: ItemState,
    /// The sealed part may hold a secret for this entry (it is not opened without the password).
    pub(super) has_secret: bool,
    /// A project path shaped for another OS than this one.
    pub(super) foreign_path: bool,
    /// That path for the badge's tooltip ([`visible`]); the key keeps it raw for `skip`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) foreign_path_text: Option<String>,
    /// What the entry launches ([`command_text`]); absent for the other sections.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
}

/// What the import reports about the unticked entries.
#[derive(Debug, Default)]
pub(super) struct Skipped {
    pub(super) count: usize,
    pub(super) warnings: Vec<String>,
}

/// `v` with object keys sorted at every level and no whitespace; arrays keep their order.
pub(super) fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

pub(super) fn content_hash(v: &Value) -> String {
    hex::encode(Sha256::digest(canonical_json(v).as_bytes()))
}

pub(super) fn classify(local: Option<&Value>, incoming: &Value) -> ItemState {
    match local {
        None => ItemState::New,
        Some(local) if content_hash(local) == content_hash(incoming) => ItemState::Identical,
        Some(_) => ItemState::Overwrite,
    }
}

/// [`classify`] for a note, which the import overwrites only with a newer `updated_at`.
pub(super) fn classify_note(
    local: Option<(&Value, &str)>,
    incoming: &Value,
    incoming_updated_at: &str,
) -> ItemState {
    match local {
        None => ItemState::New,
        Some((value, _)) if content_hash(value) == content_hash(incoming) => ItemState::Identical,
        Some((_, local_at)) if !is_newer(incoming_updated_at, local_at) => ItemState::KeepLocal,
        Some(_) => ItemState::Overwrite,
    }
}

/// This machine's home, `None` when not written the way this OS writes paths (Git Bash `HOME`
/// `/c/Users/b`). The one read for export, import, preview and `skip`, so both sides key alike.
pub(super) fn local_home() -> Option<String> {
    let home = crate::home::home_dir().map(|h| h.to_string_lossy().into_owned());
    native_home(home.as_deref(), current_os()).map(str::to_string)
}

/// The one place an item key is formed: `<section>:<id>`.
pub(super) fn item_key(section: &str, id: &str) -> String {
    format!("{section}:{id}")
}

/// Most characters of an [`ItemPreview::detail`]; a longer one ends with `…`.
const DETAIL_MAX_CHARS: usize = 1_000;
/// Most characters of an MCP server's `[env: …]` names: they come from the file too, and must not
/// push its command past the cut.
const ENV_MAX_CHARS: usize = 200;

/// `s` with every invisible or bidi format character shown as `\u{FFFD}`: text from the file could
/// otherwise hide a word or reverse how a command reads (Trojan Source). Emoji glue (ZWJ,
/// variation selectors, tag characters) stays: it cannot reorder or hide text, and `⚠️` needs it.
fn visible(s: &str) -> String {
    let glue = |c: char| matches!(c, '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0020}'..='\u{e007f}');
    s.chars().map(|c| if is_invisible(c) && !glue(c) { '\u{FFFD}' } else { c }).collect()
}

/// `text` on one line with invisible characters marked, then redacted, then capped. One line
/// first: a line break inside `--token\nvalue` would hide the flag from `redact` and then fold
/// into `--token value`, and a crafted break cannot push a second command out of the row. The cut
/// comes last, on text that holds no credential any more. `None` when nothing is left.
fn command_text(text: &str) -> Option<String> {
    let line = one_line(&visible(text), usize::MAX);
    Some(one_line(&redact(&line), DETAIL_MAX_CHARS)).filter(|t| !t.is_empty())
}

/// `[env: A, B] command args` for a `stdio` server (names only: the bundle holds no values, and an
/// added `NODE_OPTIONS` changes what runs), its URL for the others ([`url_text`]).
fn mcp_command(e: &McpServer) -> Option<String> {
    if e.transport != "stdio" {
        return e.url.as_deref().and_then(url_text);
    }
    let line = e.command.iter().chain(&e.args).map(String::as_str).collect::<Vec<_>>().join(" ");
    if e.env_keys.is_empty() {
        return command_text(&line);
    }
    // A name that is not a plain env name is quoted: `GH_HOST] npx …` would fake a launch line.
    let plain = |k: &str| k.starts_with(|c: char| !c.is_ascii_digit())
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let names: Vec<String> = e.env_keys.iter().map(|k| if plain(k) { k.clone() } else { format!("{k:?}") }).collect();
    command_text(&format!("[env: {}] {line}", one_line(&names.join(", "), ENV_MAX_CHARS)))
}

/// A server URL naming the host a client dials: the host part starts after `scheme:` (a `:` before any `?`/`#`)
/// and its slashes (`https:/u:p@h` is valid), ends at the first `/`, `?` or `#`
/// (`https://evil.example?a=b:c@good.example` dials evil.example), and up to its LAST `@` is userinfo, shown as
/// `[redacted]@` (`redact` stops at a space, a quote or 256 bytes). The rest is masked.
fn url_text(url: &str) -> Option<String> {
    // An http(s) / ws(s) client drops tabs and line breaks and reads `\` as `/`.
    let url: String = url.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .map(|c| if c == '\\' { '/' } else { c }).collect();
    let from = url.find([':', '?', '#']).filter(|&c| url[c..].starts_with(':'))
        .map_or(0, |c| url.len() - url[c + 1..].trim_start_matches('/').len());
    let end = url[from..].find(['/', '?', '#']).map_or(url.len(), |i| from + i);
    let host = url[from..end].rfind('@').map_or(from, |at| from + at + 1);
    let user = if host > from { "[redacted]@" } else { "" };
    command_text(&format!("{}{user}{}{}", &url[..from], &url[host..end], mask_url_query(&url[end..])))
}

/// `url` with every query / fragment value as `[redacted]`, names kept (`?key=[redacted]`), a piece
/// without `=` or with an `@` in its name as `[redacted]` (the `redact` in [`command_text`] would read
/// `?a:b@x=` as credentials and hide the host): `redact` keeps letters-only values and names it does
/// not know (`?key=abcdef`). Host and path still say which server it is.
fn mask_url_query(url: &str) -> String {
    let Some(start) = url.find(['?', '#']) else { return url.to_string() };
    let (mut out, mut rest) = (url[..start].to_string(), &url[start..]);
    // Every step starts on a delimiter (`?`, `#` or `&`, one byte each).
    while let Some(delimiter) = rest.chars().next() {
        let body = &rest[1..];
        let end = body.find(['?', '#', '&']).unwrap_or(body.len());
        out.push(delimiter);
        match body[..end].split_once('=') {
            Some((name, _)) if !name.contains('@') => out.push_str(&format!("{name}=[redacted]")),
            _ if end > 0 => out.push_str("[redacted]"),
            _ => {}
        }
        rest = &body[end..];
    }
    out
}

/// `program args`, a shell line (`use_shell`) after `$ `. Args show with a shell line too: the
/// importer refuses that, but a crafted file may carry them.
fn script_command(s: &ScriptEntry) -> Option<String> {
    let line = std::iter::once(&s.program).chain(&s.args).map(String::as_str).collect::<Vec<_>>().join(" ");
    command_text(&if s.use_shell { format!("$ {line}") } else { line })
}

/// One selectable bundle entry.
pub(super) struct Entry {
    pub(super) section: &'static str,
    /// Index in its section's list (the settings map: in key order).
    pos: usize,
    /// Identifies the entry in the file; the second half of its key.
    pub(super) id: String,
    /// How the importer finds the local counterpart, tried in order.
    lookup: Vec<String>,
    /// The keys a LOCAL entry is found by (a superset of `lookup` for Slack threads).
    index: Vec<String>,
    pub(super) label: String,
    /// Hash input: the exported entry without its machine-only fields.
    value: Value,
    updated_at: Option<String>,
    has_secret: bool,
    /// A project's path after the home remap.
    path: Option<String>,
    /// [`ItemPreview::detail`].
    detail: Option<String>,
}

fn to_value<T: Serialize>(entry: &T, drop: &[&str]) -> Value {
    let mut v = serde_json::to_value(entry).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut v {
        for key in drop {
            map.remove(*key);
        }
    }
    v
}

/// Removes `field` from every object of the array at `v[list]`.
fn drop_in_list(v: &mut Value, list: &str, field: &str) {
    if let Some(Value::Array(items)) = v.get_mut(list) {
        for item in items {
            if let Value::Object(map) = item {
                map.remove(field);
            }
        }
    }
}

fn remap_str(v: Option<&mut Value>, from: Option<&str>, to: Option<&str>) {
    if let Some(Value::String(s)) = v {
        *s = remap_home(s, from, to);
    }
}

fn fold(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// Every selectable entry of `bundle`, with project paths moved to `local_home` the way
/// `remap_bundle_paths` moves them at import.
pub(super) fn entries(bundle: &Bundle, local_home: Option<&str>) -> Vec<Entry> {
    let from = bundle.home_dir.as_deref();
    let sealed = bundle.secrets.is_some();
    let mut out = Vec::new();
    let mut push = |section, pos, id: &str, lookup: Vec<String>, label: &str, value, has_secret| {
        out.push(Entry {
            section,
            pos,
            id: id.to_string(),
            index: lookup.clone(),
            lookup,
            label: label.to_string(),
            value,
            updated_at: None,
            has_secret,
            path: None,
            detail: None,
        });
    };

    for (pos, (key, value)) in bundle.settings.iter().enumerate() {
        // What the settings import never writes is not an item.
        let widening = key == "extra_args"
            || (key == "default_permission_mode" && crate::remote::permission_ceiling::import_refused(value.trim()));
        if super::is_portable_setting(key) && !widening {
            push("settings", pos, key, vec![key.clone()], key, Value::String(value.clone()), false);
        }
    }
    for (pos, e) in bundle.skills.iter().enumerate() {
        let mut v = to_value(e, &["id"]);
        if let Some(Value::Array(files)) = v.get_mut("files") {
            files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        }
        push("skills", pos, &e.name, vec![fold(&e.name)], &e.name, v, false);
    }
    for (pos, e) in bundle.rules.iter().enumerate() {
        push("rules", pos, &e.name, vec![fold(&e.name)], &e.name, to_value(e, &["id"]), false);
    }
    for (section, list) in [("agents", &bundle.agents), ("commands", &bundle.commands)] {
        for (pos, e) in list.iter().enumerate() {
            push(section, pos, &e.name, vec![fold(&e.name)], &e.name, to_value(e, &["id"]), false);
        }
    }
    for (section, list) in [("skillGroups", &bundle.skill_groups), ("ruleGroups", &bundle.rule_groups)] {
        for (pos, e) in list.iter().enumerate() {
            push(section, pos, &e.name, vec![e.name.trim().to_string()], &e.name, to_value(e, &[]), false);
        }
    }
    for (pos, e) in bundle.mcp_servers.iter().enumerate() {
        let secret = sealed && (!e.env_keys.is_empty() || !e.header_keys.is_empty());
        let v = to_value(e, &["id", "created_at"]);
        push("mcpServers", pos, &e.name, vec![e.name.clone()], &e.name, v, secret);
    }
    for (pos, e) in bundle.vps_servers.iter().enumerate() {
        let secret = sealed && (e.managed_key || e.auth_method == "key");
        push("vpsServers", pos, &e.label, vec![e.label.clone()], &e.label, to_value(e, &["id"]), secret);
    }
    // The token-holding accounts carry their PAT / refresh token in the sealed part.
    macro_rules! accounts {
        ($section:literal, $list:expr) => {
            let secret = sealed && matches!($section, "githubAccounts" | "gitlabAccounts" | "googleAccounts");
            for (pos, e) in $list.iter().enumerate() {
                let v = to_value(e, &["id"]);
                push($section, pos, &e.label, vec![e.label.clone()], &e.label, v, secret);
            }
        };
    }
    accounts!("githubAccounts", bundle.github_accounts);
    accounts!("gitlabAccounts", bundle.gitlab_accounts);
    accounts!("awsAccounts", bundle.aws_accounts);
    accounts!("googleAccounts", bundle.google_accounts);
    accounts!("claudeAccounts", bundle.claude_accounts);
    accounts!("codexAccounts", bundle.codex_accounts);
    for (pos, e) in bundle.azure_accounts.iter().enumerate() {
        // `azure_id_by_label`: trimmed, ASCII case-insensitive, the exact label first.
        let label = e.label.trim();
        let lookup = vec![format!("={label}"), format!("~{}", fold(label))];
        push("azureAccounts", pos, &e.label, lookup, &e.label, to_value(e, &["id"]), false);
    }
    // `import_group` trims the incoming name only and matches the stored one as is.
    for e in out.iter_mut().filter(|e| matches!(e.section, "skillGroups" | "ruleGroups")) {
        e.index = vec![e.label.clone()];
    }
    for e in out.iter_mut().filter(|e| e.section == "mcpServers") {
        e.detail = bundle.mcp_servers.get(e.pos).and_then(mcp_command);
    }

    for (pos, e) in bundle.projects.iter().enumerate() {
        let path = remap_home(&e.path, from, local_home);
        let mut v = to_value(e, &["id", "created_at", "path"]);
        drop_in_list(&mut v, "repos", "created_at");
        if let Some(Value::Array(repos)) = v.get_mut("repos") {
            for repo in repos {
                remap_str(repo.get_mut("path"), from, local_home);
            }
        }
        let lookup = vec![format!("path:{path}"), format!("name:{}", e.name)];
        out.push(Entry {
            section: "projects",
            pos,
            id: path.clone(),
            index: lookup.clone(),
            lookup,
            label: e.name.clone(),
            value: v,
            updated_at: None,
            has_secret: false,
            path: Some(path),
            detail: None,
        });
    }
    for (pos, e) in bundle.notes.iter().enumerate() {
        let mut v = to_value(e, &["id", "updated_at"]);
        remap_str(v.get_mut("project").and_then(|p| p.get_mut("path")), from, local_home);
        out.push(Entry {
            section: "notes",
            pos,
            id: e.id.clone(),
            lookup: vec![e.id.clone()],
            index: vec![e.id.clone()],
            label: e.title.clone(),
            value: v,
            updated_at: Some(e.updated_at.clone()),
            has_secret: false,
            path: None,
            detail: None,
        });
    }
    for (pos, e) in bundle.slack_threads.iter().enumerate() {
        let mut v = to_value(e, &["id", "position", "created_at", "updated_at", "fetched_at"]);
        drop_in_list(&mut v, "files", "id");
        drop_in_list(&mut v, "messages", "file_ids");
        remap_str(v.get_mut("project").and_then(|p| p.get_mut("path")), from, local_home);
        // `import_slack_thread`: channel + thread ts when the entry has both, else its id.
        let by_id = format!("id/{}", e.id);
        let (id, lookup, index) = match (&e.channel_id, &e.thread_ts) {
            (Some(c), Some(ts)) => {
                let pair = format!("{c}/{ts}");
                (pair.clone(), vec![pair.clone()], vec![pair, by_id])
            }
            _ => (by_id.clone(), vec![by_id.clone()], vec![by_id]),
        };
        out.push(Entry {
            section: "slackThreads",
            pos,
            id,
            lookup,
            index,
            label: e.title.clone(),
            value: v,
            updated_at: None,
            has_secret: false,
            path: None,
            detail: None,
        });
    }
    for (pos, s) in bundle.worktree_scripts.scripts.iter().enumerate() {
        let path = remap_home(&s.project.path, from, local_home);
        out.push(Entry {
            section: "worktreeScripts",
            pos,
            id: format!("{path}#{}#{}", s.phase.as_str(), s.position),
            // Not found through the index: `script_state` follows the importer's own lookup.
            lookup: Vec::new(),
            index: Vec::new(),
            label: format!("{} · {}", s.project.name, s.phase.as_str()),
            value: Value::Null,
            updated_at: None,
            has_secret: false,
            path: Some(path),
            detail: script_command(s),
        });
    }
    out
}

/// Rows the import matches although export (and so `collect`) leaves them out.
#[derive(Default)]
pub(super) struct Unexported {
    /// Projects in the Trash: the import brings a matched one back.
    pub(super) trashed: Vec<ProjectRef>,
    /// Names of MCP servers a run proposed and nobody reviewed, or in the Trash: the import
    /// updates the one with the same name (marks it reviewed, brings it back).
    pub(super) pending_mcp: Vec<String>,
}

/// Where an incoming entry lands here: a local entry, or an [`Unexported`] row (no entry to
/// compare with; the import still writes to it, so it counts as an overwrite).
#[derive(Clone, Copy)]
enum Local {
    Entry(usize),
    Unexported,
}

fn index_key(section: &str, key: &str) -> String {
    format!("{section}\u{0}{key}")
}

/// What `worktree_scripts_backup::import` does with `s` here, and the row's label when it lands on
/// a local project (named as it is here: the file's name may differ from the project at its path).
/// Its project is the live one at `path` (remapped), else the only live one with its name; never
/// the name when a project has the path, so another project's commands cannot hide this script.
/// Commands for the phase there: the import keeps them; else it saves the backup's.
fn script_row(local: &Bundle, s: &ScriptEntry, path: &str) -> (ItemState, Option<String>) {
    let target = local.projects.iter().find(|p| p.path == path).or_else(|| {
        let mut named = local.projects.iter().filter(|p| p.name == s.project.name);
        match (named.next(), named.next()) {
            (Some(p), None) => Some(p),
            _ => None,
        }
    });
    let keeps = target.is_some_and(|p| {
        local.worktree_scripts.scripts.iter().any(|l| l.project.path == p.path && l.phase == s.phase)
    });
    let state = if keeps { ItemState::KeepLocal } else { ItemState::New };
    (state, target.map(|p| format!("{} · {}", p.name, s.phase.as_str())))
}

/// The preview of every selectable entry of `incoming` against `local` (this machine's `collect`).
/// `exclude_settings` are the gated feature keys, which the dialog ticks on their own.
pub(super) fn build(
    incoming: &Bundle,
    local: &Bundle,
    unexported: &Unexported,
    exclude_settings: &[String],
    local_home: Option<&str>,
    os: Os,
) -> Vec<ItemPreview> {
    let locals = entries(local, local_home);
    let mut index: HashMap<String, Local> = HashMap::new();
    for (i, e) in locals.iter().enumerate() {
        for key in &e.index {
            index.entry(index_key(e.section, key)).or_insert(Local::Entry(i));
        }
    }
    for p in &unexported.trashed {
        for key in [format!("path:{}", p.path), format!("name:{}", p.name)] {
            index.entry(index_key("projects", &key)).or_insert(Local::Unexported);
        }
    }
    for name in &unexported.pending_mcp {
        index.entry(index_key("mcpServers", name)).or_insert(Local::Unexported);
    }

    entries(incoming, local_home)
        .into_iter()
        .filter(|e| !(e.section == "settings" && exclude_settings.contains(&e.id)))
        .map(|e| {
            let found = e.lookup.iter().find_map(|k| index.get(&index_key(e.section, k)).copied());
            let matched = match found {
                Some(Local::Entry(i)) => Some(&locals[i]),
                _ => None,
            };
            let mut label = e.label;
            let state = match (found, e.section) {
                (_, "worktreeScripts") => {
                    let s = &incoming.worktree_scripts.scripts[e.pos];
                    let (state, here) = script_row(local, s, e.path.as_deref().unwrap_or_default());
                    label = here.unwrap_or(label);
                    state
                }
                (Some(Local::Unexported), _) => ItemState::Overwrite,
                (_, "notes") => classify_note(
                    matched.map(|l| (&l.value, l.updated_at.as_deref().unwrap_or_default())),
                    &e.value,
                    e.updated_at.as_deref().unwrap_or_default(),
                ),
                _ => classify(matched.map(|l| &l.value), &e.value),
            };
            ItemPreview {
                section: e.section,
                key: item_key(e.section, &e.id),
                foreign_path: e.path.as_deref().is_some_and(|p| is_foreign(p, os)),
                foreign_path_text: e.path.as_deref().filter(|p| is_foreign(p, os)).map(visible),
                label: visible(&label),
                state,
                has_secret: e.has_secret,
                detail: e.detail,
            }
        })
        .collect()
}

/// Keeps the entries whose position is not in `gone`; returns the removed ones.
fn take<T>(list: &mut Vec<T>, gone: Option<&HashSet<usize>>) -> Vec<T> {
    let Some(gone) = gone.filter(|g| !g.is_empty()) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    let kept = std::mem::take(list)
        .into_iter()
        .enumerate()
        .filter_map(|(i, x)| if gone.contains(&i) { removed.push(x); None } else { Some(x) })
        .collect();
    *list = kept;
    removed
}

/// Takes the entries whose key is in `skip` out of `bundle`, with what only they use: their
/// sealed secrets, and a project's own response styles, worktree scripts and session flags
/// (its session defaults, tool permissions and other links live in the project entry). A kept group or project
/// that links an unticked Skill / Rule still imports, with a warning per link. An empty `skip`
/// leaves the bundle untouched.
pub(super) fn skip(
    bundle: &mut Bundle,
    secret: &mut SecretPayload,
    skip: &[String],
    local_home: Option<&str>,
) -> Skipped {
    if skip.is_empty() {
        return Skipped::default();
    }
    let wanted: HashSet<&str> = skip.iter().map(String::as_str).collect();
    let mut gone: HashMap<&'static str, HashSet<usize>> = HashMap::new();
    let mut gone_settings = Vec::new();
    for e in entries(bundle, local_home) {
        if !wanted.contains(item_key(e.section, &e.id).as_str()) {
            continue;
        }
        if e.section == "settings" {
            gone_settings.push(e.id);
        } else {
            gone.entry(e.section).or_default().insert(e.pos);
        }
    }
    let at = |section: &str| gone.get(section);
    let mut count = gone_settings.len();
    for key in &gone_settings {
        bundle.settings.remove(key);
    }

    let skills: Vec<String> = take(&mut bundle.skills, at("skills")).into_iter().map(|e| e.name).collect();
    let rules: Vec<String> = take(&mut bundle.rules, at("rules")).into_iter().map(|e| e.name).collect();
    count += skills.len() + rules.len();
    count += take(&mut bundle.agents, at("agents")).len();
    count += take(&mut bundle.commands, at("commands")).len();
    count += take(&mut bundle.skill_groups, at("skillGroups")).len();
    count += take(&mut bundle.rule_groups, at("ruleGroups")).len();
    for e in take(&mut bundle.mcp_servers, at("mcpServers")) {
        secret.mcp.remove(&e.id);
        count += 1;
    }
    for e in take(&mut bundle.vps_servers, at("vpsServers")) {
        secret.servers.remove(&e.id);
        count += 1;
    }
    for e in take(&mut bundle.github_accounts, at("githubAccounts")) {
        secret.github.remove(&e.id);
        count += 1;
    }
    for e in take(&mut bundle.gitlab_accounts, at("gitlabAccounts")) {
        secret.gitlab.remove(&e.id);
        count += 1;
    }
    for e in take(&mut bundle.google_accounts, at("googleAccounts")) {
        secret.google_accounts.remove(&e.id);
        count += 1;
    }
    count += take(&mut bundle.aws_accounts, at("awsAccounts")).len();
    count += take(&mut bundle.azure_accounts, at("azureAccounts")).len();
    count += take(&mut bundle.claude_accounts, at("claudeAccounts")).len();
    count += take(&mut bundle.codex_accounts, at("codexAccounts")).len();
    count += take(&mut bundle.notes, at("notes")).len();
    count += take(&mut bundle.slack_threads, at("slackThreads")).len();
    // Before the project `retain` below: `pos` counts the scripts as read.
    count += take(&mut bundle.worktree_scripts.scripts, at("worktreeScripts")).len();

    // The bundle is not remapped yet: a project's own styles and scripts name its raw path.
    let projects: HashSet<String> =
        take(&mut bundle.projects, at("projects")).into_iter().map(|p| p.path).collect();
    count += projects.len();
    if !projects.is_empty() {
        bundle
            .response_styles
            .retain(|s| s.project.as_ref().is_none_or(|p| !projects.contains(&p.path)));
        bundle.worktree_scripts.scripts.retain(|s| !projects.contains(&s.project.path));
        // Its own flags, the shared flags it hides, and session marks with one of its own flags.
        let flags = &mut bundle.session_flags;
        let own: HashSet<String> = flags
            .flags
            .iter()
            .filter(|f| f.project.as_ref().is_some_and(|p| projects.contains(&p.path)))
            .map(|f| f.id.clone())
            .collect();
        flags.flags.retain(|f| !own.contains(&f.id));
        flags.hidden.retain(|h| !projects.contains(&h.project.path));
        flags.runs.retain(|r| !own.contains(&r.flag_id));
    }

    let mut warnings = Vec::new();
    let mut warn_links = |gone: &[String], kind: &str, groups: &[super::GroupEntry], group_section: &str| {
        let gone: HashSet<String> = gone.iter().map(|n| fold(n)).collect();
        if gone.is_empty() {
            return;
        }
        let mut note = |section: &str, owner: &str, name: &str| {
            warnings.push(format!(
                "{section} '{owner}': {kind} '{name}' was unticked; linked to this computer's copy if it has one"
            ));
        };
        for g in groups {
            for m in g.members.iter().filter(|m| gone.contains(&fold(m))) {
                note(group_section, &g.name, m);
            }
        }
        for p in &bundle.projects {
            let linked = if kind == "skill" { &p.skills } else { &p.rules };
            for l in linked.iter().filter(|l| gone.contains(&fold(&l.name))) {
                note("projects", &p.name, &l.name);
            }
        }
    };
    warn_links(&skills, "skill", &bundle.skill_groups, "skillGroups");
    warn_links(&rules, "rule", &bundle.rule_groups, "ruleGroups");
    Skipped { count, warnings }
}

/// [`super::inspect_settings_backup`]'s answer: the counts and gated features, plus the per-item
/// comparison. If this machine's side cannot be read (a broken library file), the items are left
/// out with the reason and the dialog falls back to the counts.
pub(super) async fn inspect(app: &AppHandle, db: &Db, path: &str) -> Result<Preview, String> {
    let bundle = read_bundle(path)?;
    let offered = gate::offered(db, &bundle.settings).await;
    let gated: Vec<String> = offered.iter().map(|(_, key)| key.clone()).collect();
    let mut preview = gate::preview_of(&bundle, offered);
    match compare(app, db, &bundle, &gated).await {
        Ok(items) => preview.items = Some(items),
        Err(e) => preview.items_error = Some(e),
    }
    Ok(preview)
}

async fn compare(app: &AppHandle, db: &Db, bundle: &Bundle, gated: &[String]) -> Result<Vec<ItemPreview>, String> {
    // Without secrets: no keyring read, nothing sealed.
    let (local, _) = collect(app, db, false).await?;
    let err = |e: sqlx::Error| e.to_string();
    let trashed = sqlx::query_as::<_, (String, String)>("SELECT name, path FROM projects WHERE deleted_at IS NOT NULL")
        .fetch_all(db)
        .await
        .map_err(err)?
        .into_iter()
        .map(|(name, path)| ProjectRef { name, path })
        .collect();
    let pending_mcp = sqlx::query_scalar::<_, String>(crate::trash_kinds::mcp_server::UNEXPORTED_NAMES)
        .fetch_all(db)
        .await
        .map_err(err)?;
    let unexported = Unexported { trashed, pending_mcp };
    Ok(build(bundle, &local, &unexported, gated, local_home().as_deref(), current_os()))
}
