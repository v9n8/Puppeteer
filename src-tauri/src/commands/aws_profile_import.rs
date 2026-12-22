//! AWS CLI profile definitions a settings backup carries, and the plan to append the missing ones
//! to `~/.aws/config`.
//!
//! Only SSO profiles travel: their sections name a start URL, an account and a role, never a key.
//! The import only appends sections the file lacks and refuses anything that would read back
//! differently in the AWS CLI (a `default` profile, auth keys in a section every profile inherits,
//! a name or value that could open a section of its own).
//!
//! Pure: text in, text out, no I/O and no `#[cfg]`, so every rule runs in a unit test on any OS.
//! The file work is `settings_backup/aws_profiles_fs.rs`.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
#[path = "aws_profile_import_tests.rs"]
mod tests;

/// The `[profile X]` keys a backup carries, in the order they are written.
pub const PROFILE_KEYS: [&str; 7] =
    ["sso_session", "sso_account_id", "sso_role_name", "sso_start_url", "sso_region", "region", "output"];
/// The `[sso-session S]` keys a backup carries, in the order they are written.
pub const SESSION_KEYS: [&str; 3] = ["sso_start_url", "sso_region", "sso_registration_scopes"];
/// Keys that give a profile credentials. Never carried; in `[DEFAULT]` / `[default]` they block
/// the import, as the AWS CLI would read them into every profile added.
pub const AUTH_KEYS: [&str; 9] = [
    "aws_access_key_id",
    "aws_secret_access_key",
    "aws_session_token",
    "aws_security_token",
    "credential_process",
    "credential_source",
    "role_arn",
    "source_profile",
    "web_identity_token_file",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SsoSessionDef {
    pub name: String,
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AwsProfileDef {
    pub name: String,
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    #[serde(default)]
    pub sso_session: Option<SsoSessionDef>,
}

/// What a section header means to the AWS CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `[DEFAULT]`: configparser's default section, whose keys every section inherits.
    Default,
    /// `[default]` or `[profile default]`.
    DefaultProfile,
    Profile,
    SsoSession,
    Other,
}

#[derive(Debug, Clone)]
pub struct Section {
    pub kind: Kind,
    pub name: String,
    pub keys: BTreeMap<String, String>,
}

/// Read `text` the way the AWS CLI does (Python configparser + botocore): a UTF-8 BOM is dropped
/// and a `\r` never stays in a line; `#` / `;` start a full-line comment; a header is the text between
/// `[` and the last `]` of its line (anything after is ignored); a key line splits at the first
/// `=` or `:`, the key lower-cased; a line indented deeper than its key line continues that value.
pub fn parse(text: &str) -> Vec<Section> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out: Vec<Section> = Vec::new();
    // The key a deeper-indented line continues, and the indent of its line.
    let mut open: Option<(String, usize)> = None;
    // Python reads `\r\n`, `\n` and a lone `\r` as line ends; the empty piece `\r\n` leaves is blank.
    for line in text.split(['\r', '\n']) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        // configparser counts the indent in characters, not bytes.
        let indent = line.chars().take_while(|c| c.is_whitespace()).count();
        if let (Some((key, key_indent)), Some(section)) = (&open, out.last_mut()) {
            if indent > *key_indent {
                if let Some(value) = section.keys.get_mut(key) {
                    value.push('\n');
                    value.push_str(trimmed);
                }
                continue;
            }
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|rest| rest.rfind(']').map(|end| &rest[..end])) {
            if !header.is_empty() {
                let (kind, name) = kind_of(header);
                out.push(Section { kind, name, keys: BTreeMap::new() });
                open = None;
                continue;
            }
        }
        let Some(at) = trimmed.find(['=', ':']) else { continue };
        let Some(section) = out.last_mut() else { continue };
        let key = trimmed[..at].trim().to_lowercase();
        section.keys.insert(key.clone(), trimmed[at + 1..].trim().to_string());
        open = Some((key, indent));
    }
    out
}

/// What botocore makes of a section name (configparser keeps it as written, spaces included):
/// one that starts with `profile` / `sso-session` and splits into two shell words is that profile /
/// session (`[profilex dev]` is profile `dev`; `[ profile x ]` is nothing).
fn kind_of(header: &str) -> (Kind, String) {
    match header {
        "DEFAULT" => return (Kind::Default, String::new()),
        "default" => return (Kind::DefaultProfile, "default".to_string()),
        _ => {}
    }
    let second_word = || match shell_words(header).as_deref() {
        Some([_, name]) => Some(name.clone()),
        _ => None,
    };
    let named = if header.starts_with("profile") {
        second_word().map(|name| if name == "default" { (Kind::DefaultProfile, name) } else { (Kind::Profile, name) })
    } else if header.starts_with("sso-session") {
        second_word().map(|name| (Kind::SsoSession, name))
    } else {
        None
    };
    named.unwrap_or_else(|| (Kind::Other, header.to_string()))
}

/// Python's `shlex.split(text)` (POSIX mode, no comments); `None` where it raises (open quote,
/// trailing backslash).
fn shell_words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        ch => word.push(ch),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            let next = chars.next()?;
                            if !matches!(next, '"' | '\\') {
                                word.push('\\');
                            }
                            word.push(next);
                        }
                        ch => word.push(ch),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.push(chars.next()?);
            }
            ch => {
                in_word = true;
                word.push(ch);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// The last section of `kind` named `name` (a later duplicate wins).
fn find<'a>(sections: &'a [Section], kind: Kind, name: &str) -> Option<&'a Section> {
    sections.iter().rev().find(|s| s.kind == kind && s.name == name)
}

fn find_profile<'a>(sections: &'a [Section], name: &str) -> Option<&'a Section> {
    let kind = if name == "default" { Kind::DefaultProfile } else { Kind::Profile };
    find(sections, kind, name)
}

fn pick(keys: &BTreeMap<String, String>, allowed: &[&str]) -> BTreeMap<String, String> {
    keys.iter().filter(|(k, _)| allowed.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// [`pick`] for the bundle: a multi-line value (a nested block under the key, which may hold
/// anything, a secret included) is dropped, never carried.
fn pick_for_export(keys: &BTreeMap<String, String>, allowed: &[&str]) -> BTreeMap<String, String> {
    let mut picked = pick(keys, allowed);
    picked.retain(|_, v| is_safe_value(v));
    picked
}

fn has_auth_key(keys: &BTreeMap<String, String>) -> bool {
    AUTH_KEYS.iter().any(|k| keys.contains_key(*k))
}

/// The definitions of the profiles `names` in `text`: SSO profiles only (they name a session or
/// a start URL), each with the session it names, and only the whitelisted keys of both.
pub fn export_defs(text: &str, names: &[String]) -> Vec<AwsProfileDef> {
    let sections = parse(text);
    names
        .iter()
        .filter_map(|name| {
            let profile = find_profile(&sections, name)?;
            if !(profile.keys.contains_key("sso_session") || profile.keys.contains_key("sso_start_url")) {
                return None;
            }
            let settings = pick_for_export(&profile.keys, &PROFILE_KEYS);
            let sso_session = settings.get("sso_session").and_then(|s| find(&sections, Kind::SsoSession, s)).map(|s| {
                SsoSessionDef { name: s.name.clone(), settings: pick_for_export(&s.keys, &SESSION_KEYS) }
            });
            Some(AwsProfileDef { name: name.clone(), settings, sso_session })
        })
        .collect()
}

/// The line ending text appended to `text` uses: CRLF when the file has any, else LF.
pub fn line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RowState {
    WillAdd,
    Exists,
    Conflict,
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Default,
    BadName,
    BadValue,
    AuthInDefault,
    SessionInUse,
    MissingSession,
    Duplicate,
    SessionDiffers,
}

/// One backup profile in the preview. Names and the start URL only: no other config value.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub name: String,
    pub state: RowState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sso_session: Option<String>,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub rows: Vec<Row>,
    /// In the order the profiles to add first use them.
    pub sessions_to_add: Vec<SsoSessionDef>,
    pub profiles_to_add: Vec<AwsProfileDef>,
}

/// The profile's start URL: its own, else its session's.
pub fn start_url(def: &AwsProfileDef) -> Option<String> {
    def.settings
        .get("sso_start_url")
        .or_else(|| def.sso_session.as_ref().and_then(|s| s.settings.get("sso_start_url")))
        .cloned()
}

/// A name goes into a header (`[profile x]`), where `]`, `=`, spaces or a line break would change
/// what the AWS CLI reads. Spaces are refused, not trimmed: botocore drops them, so ` dev` would
/// be read as `dev` and slip past the exists / duplicate checks done on the bundle's name.
fn is_safe_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// One line when written as `key = value`. The value is everything after the first `=`, so `=`,
/// `[` and `]` in it open nothing (a start URL may carry `?a=b`); only a line break could, and
/// every control character (`\r`, `\n`, NUL…) is refused with it.
fn is_safe_value(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

fn is_safe_map(map: &BTreeMap<String, String>, allowed: &[&str]) -> bool {
    !map.is_empty() && map.iter().all(|(k, v)| allowed.contains(&k.as_str()) && is_safe_value(v))
}

/// What appending `incoming` to `existing` would do, one row per definition in bundle order.
/// `only`: the names the user ticked; other `WillAdd` rows stay in `rows` but are not added.
pub fn plan_append(existing: &str, incoming: &[AwsProfileDef], only: Option<&[String]>) -> Plan {
    let local = parse(existing);
    let auth_in_default =
        local.iter().any(|s| matches!(s.kind, Kind::Default | Kind::DefaultProfile) && has_auth_key(&s.keys));
    let mut plan = Plan::default();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    // The first body the bundle gave each session this file lacks.
    let mut bundle_sessions: BTreeMap<&str, &SsoSessionDef> = BTreeMap::new();
    for def in incoming {
        let session_name = def.settings.get("sso_session").map(String::as_str);
        let (state, reason, to_add) = if auth_in_default {
            (RowState::Refused, Some(Reason::AuthInDefault), None)
        } else {
            judge(&local, def, session_name, &mut seen, &mut bundle_sessions)
        };
        if state == RowState::WillAdd && only.is_none_or(|names| names.contains(&def.name)) {
            if let Some(session) = to_add.flatten() {
                if !plan.sessions_to_add.iter().any(|s| s.name == session.name) {
                    plan.sessions_to_add.push(session.clone());
                }
            }
            plan.profiles_to_add.push(def.clone());
        }
        plan.rows.push(Row {
            name: def.name.clone(),
            state,
            reason,
            start_url: start_url(def),
            sso_session: session_name.map(String::from),
        });
    }
    plan
}

/// The state of one definition; for `WillAdd`, the session it needs added (`Some(None)`: none).
fn judge<'a>(
    local: &[Section],
    def: &'a AwsProfileDef,
    session_name: Option<&'a str>,
    seen: &mut BTreeSet<&'a str>,
    bundle_sessions: &mut BTreeMap<&'a str, &'a SsoSessionDef>,
) -> (RowState, Option<Reason>, Option<Option<&'a SsoSessionDef>>) {
    let refused = |reason| (RowState::Refused, Some(reason), None);
    if def.name == "default" {
        return refused(Reason::Default);
    }
    // Before the checks below, so the later of two defs of one name is the duplicate even when
    // the first is refused.
    if !seen.insert(def.name.as_str()) {
        return refused(Reason::Duplicate);
    }
    let carried = def.sso_session.as_ref();
    if !is_safe_name(&def.name) || !session_name.is_none_or(is_safe_name) {
        return refused(Reason::BadName);
    }
    let session_ok = match carried {
        None => true,
        Some(s) => Some(s.name.as_str()) == session_name && is_safe_map(&s.settings, &SESSION_KEYS),
    };
    if !is_safe_map(&def.settings, &PROFILE_KEYS) || !session_ok {
        return refused(Reason::BadValue);
    }
    let differs = (RowState::Conflict, Some(Reason::SessionDiffers), None);
    // The session a carried body names, when this file holds it with other settings.
    let session_differs_here = |name: &str| match (find(local, Kind::SsoSession, name), carried) {
        (Some(here), Some(s)) => pick(&here.keys, &SESSION_KEYS) != s.settings,
        _ => false,
    };
    if let Some(here) = find(local, Kind::Profile, &def.name) {
        if has_auth_key(&here.keys) || pick(&here.keys, &PROFILE_KEYS) != def.settings {
            return (RowState::Conflict, None, None);
        }
        return match session_name {
            Some(name) if session_differs_here(name) => differs,
            _ => (RowState::Exists, None, None),
        };
    }
    let Some(name) = session_name else { return (RowState::WillAdd, None, Some(None)) };
    if find(local, Kind::SsoSession, name).is_some() {
        return if session_differs_here(name) { differs } else { (RowState::WillAdd, None, Some(None)) };
    }
    let named_here = local.iter().any(|s| {
        matches!(s.kind, Kind::Profile | Kind::DefaultProfile) && s.keys.get("sso_session").map(String::as_str) == Some(name)
    });
    if named_here {
        return refused(Reason::SessionInUse);
    }
    match (bundle_sessions.get(name).copied(), carried) {
        (Some(first), Some(s)) if first.settings != s.settings => differs,
        (Some(first), _) => (RowState::WillAdd, None, Some(Some(first))),
        (None, Some(s)) => {
            bundle_sessions.insert(name, s);
            (RowState::WillAdd, None, Some(Some(s)))
        }
        (None, None) => refused(Reason::MissingSession),
    }
}

/// The text to put after the old bytes of `existing` for `plan`: its sessions, then its profiles,
/// in the file's line ending, on a fresh line after one blank line. Empty when there is nothing
/// to add, or when the result would hold an added section twice (then nothing is written).
pub fn render_append(existing: &str, plan: &Plan) -> String {
    if plan.profiles_to_add.is_empty() {
        return String::new();
    }
    let eol = line_ending(existing);
    let mut out = String::new();
    if !existing.is_empty() {
        if !existing.ends_with('\n') {
            out.push_str(eol);
        }
        out.push_str(eol);
    }
    let mut blocks: Vec<String> = Vec::new();
    for s in &plan.sessions_to_add {
        blocks.push(block(&format!("sso-session {}", s.name), &s.settings, &SESSION_KEYS, eol));
    }
    for p in &plan.profiles_to_add {
        blocks.push(block(&format!("profile {}", p.name), &p.settings, &PROFILE_KEYS, eol));
    }
    out.push_str(&blocks.join(eol));
    if adds_unique_sections(existing, &out, plan) {
        out
    } else {
        String::new()
    }
}

fn block(header: &str, settings: &BTreeMap<String, String>, order: &[&str], eol: &str) -> String {
    let mut out = format!("[{header}]{eol}");
    for key in order {
        if let Some(value) = settings.get(*key) {
            out.push_str(&format!("{key} = {value}{eol}"));
        }
    }
    out
}

/// Every added section appears exactly once when the AWS CLI reads the whole new file.
fn adds_unique_sections(existing: &str, added: &str, plan: &Plan) -> bool {
    let all = parse(&format!("{existing}{added}"));
    let once = |kind: Kind, name: &str| all.iter().filter(|s| s.kind == kind && s.name == name).count() == 1;
    plan.sessions_to_add.iter().all(|s| once(Kind::SsoSession, &s.name))
        && plan.profiles_to_add.iter().all(|p| once(Kind::Profile, &p.name))
}
