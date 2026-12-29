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
/// command, fetch any URL or write any file without asking; so does `Bash` for an interpreter
/// with any arguments, or for a launcher chain that ends in one.
const BROAD_TOOLS: [&str; 6] = ["Bash", "WebFetch", "Edit", "Write", "MultiEdit", "NotebookEdit"];
/// The ones whose rule takes a path.
const FILE_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// Shells, runtimes and launchers (privilege, timeout and priority wrappers included): allowed
/// with any arguments, one runs any code (`node -e …`, `sh -c …`, `sudo …`), however narrow the
/// rule looks.
const INTERPRETERS: [&str; 38] = [
    "bash", "sh", "zsh", "dash", "fish", "python", "python3", "node", "npx", "bun", "bunx", "deno", "ruby", "perl", "env", "xargs",
    "eval", "exec", "sudo", "doas", "nohup", "timeout", "nice", "command", "time", "stdbuf", "pwsh", "powershell", "cmd", "tsx",
    "ts-node", "nodejs", "php", "lua", "awk", "gawk", "ksh", "osascript",
];
/// Run their next word as the command: `env node …` grants what `node …` does.
const LAUNCHERS: [&str; 13] =
    ["env", "xargs", "exec", "sudo", "doas", "nohup", "timeout", "nice", "command", "time", "stdbuf", "npx", "bunx"];
/// A rule is short, so the walk stops: at most this many launchers in a chain; a deeper one is rare
/// enough to leave to the reader.
const MAX_LAUNCHER_HOPS: usize = 3;
/// Same reason: at most this many arguments skipped after each launcher.
const MAX_LAUNCHER_ARGS: usize = 4;
/// What an interpreter takes its code inline with (or `deno eval`); one is allowed before the wildcard,
/// after the leading switches of `pwsh` / `powershell` / `cmd` ([`skip_switch`]).
const CODE_FLAGS: [&str; 14] =
    ["-c", "-e", "-lc", "--eval", "-p", "--print", "-r", "-Command", "-EncodedCommand", "-enc", "-ec", "/c", "/k", "eval"];
/// Shells whose flags are case-insensitive (`-command`, `/C`); other shells' are not (`sh -C` is noclobber).
const CASE_BLIND_SHELLS: [&str; 3] = ["pwsh", "powershell", "cmd"];
/// `pwsh` / `powershell` switches that take no value and run nothing (with their usual short forms; an explicit
/// list, not PowerShell's any-unique-prefix rule): `pwsh -NoProfile -Command …` is the usual form.
const POWERSHELL_SWITCHES: [&str; 7] = ["-NoProfile", "-nop", "-NonInteractive", "-noni", "-NoLogo", "-nol", "-NoExit"];
/// `pwsh` / `powershell` switches skipped together with their value: `-ep Bypass`, `-w Hidden`.
const POWERSHELL_VALUE_SWITCHES: [&str; 5] = ["-ExecutionPolicy", "-ep", "-ex", "-WindowStyle", "-w"];
/// `cmd`'s own switches before `/c` (Node runs `cmd.exe /d /s /c …` on Windows).
const CMD_SWITCHES: [&str; 3] = ["/d", "/s", "/q"];
/// At most this many switches skipped: `-NoProfile -NonInteractive -NoLogo -ep Bypass -w Hidden -NoExit` is
/// about the longest real chain.
const MAX_SHELL_SWITCHES: usize = 6;
/// Env names that make the shell, the loader, node, python or git run code the project
/// picks around every command. Upper case; matched case-insensitively.
const RISKY_ENV: [&str; 12] = [
    "BASH_ENV", "ENV", "ZDOTDIR", "PATH", "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH",
    "NODE_OPTIONS", "PYTHONSTARTUP", "GIT_SSH_COMMAND", "GIT_EXEC_PATH",
];

/// One shown entry. `broad`: it lets the project run any command or code, fetch any URL or
/// write anywhere without asking (a wide rule or directory, or a risky env name); the dialog
/// labels it and lists it first.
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
        // Only the names: an env value is never read into a string. A name that makes every
        // command run the project's code ([`RISKY_ENV`]) is flagged.
        ("env", Value::Object(vars)) => vars.keys().map(|name| (name.clone(), RISKY_ENV.contains(&name.to_ascii_uppercase().as_str()))).collect(),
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
/// (`Edit(//**)`) or the home folder (`Write(~/**)`); or `Bash` for an interpreter allowed any
/// arguments (`Bash(node:*)`, `Bash(env node:*)`, [`interpreter_rule`]). The tool name is case-sensitive, like the
/// CLI's rules; the interpreter name is not (see [`interpreter_rule`]).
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
            || (FILE_TOOLS.contains(&tool) && whole_tree())
            || (tool == "Bash" && interpreter_rule(spec)))
}

/// `Bash(node:*)`, `Bash(sh -c *)`, `Bash(/usr/bin/env:*)`, `Bash(python3.12*)`, `Bash(env FOO=1 node *)`,
/// `Bash(C:\tools\node.exe:*)`, `Bash(pwsh -NoProfile -Command:*)`: an interpreter (named by its last
/// path segment), then (`pwsh` / `powershell` / `cmd` only) its leading switches, then at most one
/// inline-code flag, then only wildcards with at least one `*`; or a launcher, its arguments and
/// such a rule again ([`interpreter_at`]). `Bash(node script.js)` or `Bash(npx prettier:*)` stay
/// narrow, and so does `Bash(node)`: a rule without `*` matches only that exact command.
fn interpreter_rule(spec: &str) -> bool {
    interpreter_at(spec, MAX_LAUNCHER_HOPS)
}

/// One command word, then: wildcards, (Windows shells) switches and wildcards, one code flag and
/// wildcards, or (a launcher) its arguments and another rule, `hops` more times at most.
fn interpreter_at(spec: &str, hops: usize) -> bool {
    let spec = spec.trim_start();
    // The `:` of a drive (`C:/x`, `C:\x`) is part of the path, not the `:` of `cmd:*`.
    let b = spec.as_bytes();
    let drive = if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\') { 2 } else { 0 };
    // The command word ends at a space, the `:` of `cmd:*`, or a `*` glued to it (`node*`).
    let end = spec[drive..].find(|c: char| c.is_whitespace() || c == ':' || c == '*').map_or(spec.len(), |i| drive + i);
    let (word, rest) = spec.split_at(end);
    let name = command_name(word);
    (known(&name) && (only_wild(rest) || code_flag_then_wild(&name, rest)))
        // `nod*`, `py*`, `python3.*`: the `*` glued to the start of a known name, then the same as above.
        || (rest.starts_with('*')
            && glob_prefix(&name)
            && (only_wild(rest) || code_flag_then_wild(&name, rest.trim_start_matches('*'))))
        || (hops > 0 && LAUNCHERS.contains(&name.as_str()) && launched(rest, hops - 1))
}

/// Wildcards and spaces only, with at least one `*`.
fn only_wild(s: &str) -> bool {
    s.contains('*') && s.chars().all(|c| matches!(c, '*' | ':' | ' '))
}

/// The last path segment (either separator), without a Windows extension. Case-insensitive:
/// macOS' default file system runs `Node` as `node`.
fn command_name(word: &str) -> String {
    let name = word.rsplit(|c: char| matches!(c, '/' | '\\')).next().unwrap_or(word).to_ascii_lowercase();
    [".exe", ".cmd", ".bat"].iter().find_map(|ext| name.strip_suffix(ext)).unwrap_or(&name).to_string()
}

/// Listed, or `python3.<digits>`.
fn known(name: &str) -> bool {
    INTERPRETERS.contains(&name) || name.strip_prefix("python3.").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The start of a listed name (or of `python3.<digits>`), so `nod*` can match `node`. Never empty:
/// `Bash(//**)` has no name.
fn glob_prefix(name: &str) -> bool {
    !name.is_empty()
        && (INTERPRETERS.iter().any(|i| i.starts_with(name))
            || name.strip_prefix("python3.").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
}

/// A code flag, then only wildcards; `--eval=*` and `--print=*` too. For `pwsh` / `powershell` / `cmd`
/// their leading switches are skipped first ([`skip_switch`]); after at least one, only wildcards are
/// enough too: `pwsh -NoProfile:*` grants what `pwsh:*` does.
fn code_flag_then_wild(name: &str, rest: &str) -> bool {
    let blind = CASE_BLIND_SHELLS.contains(&name);
    let mut rest = rest.trim_start();
    let mut skipped = false;
    for _ in 0..MAX_SHELL_SWITCHES {
        match skip_switch(name, rest) {
            Some(after) => {
                rest = after.trim_start();
                skipped = true;
            }
            None => break,
        }
    }
    if skipped && only_wild(rest) {
        return true;
    }
    CODE_FLAGS.iter().any(|flag| {
        let after = if blind {
            rest.get(..flag.len()).filter(|head| head.eq_ignore_ascii_case(flag)).and_then(|_| rest.get(flag.len()..))
        } else {
            rest.strip_prefix(flag)
        };
        after.is_some_and(|after| only_wild(after) || (flag.starts_with("--") && after.strip_prefix('=').is_some_and(only_wild)))
    })
}

/// What follows one leading switch of `pwsh` / `powershell` ([`POWERSHELL_SWITCHES`], or one of
/// [`POWERSHELL_VALUE_SWITCHES`] and its value) or of `cmd` ([`CMD_SWITCHES`]); `None` for other names.
/// Any case; a switch or value is a whole word that ends at a space, `:` or `*`, and a value follows a space
/// or one glued `:` (`-ep:Bypass`; `-ep: -c:*` has none, so it stays narrow). A value switch with only
/// wildcards after it (`powershell -ep:*`) gives them back, so the rule is broad: the wildcard covers the
/// value and the code. `get` is `None` off a char boundary, so a multibyte word cannot panic here.
fn skip_switch<'a>(name: &str, rest: &'a str) -> Option<&'a str> {
    let powershell = matches!(name, "pwsh" | "powershell");
    let plain: &[&str] = if powershell {
        &POWERSHELL_SWITCHES
    } else if name == "cmd" {
        &CMD_SWITCHES
    } else {
        return None;
    };
    let valued: &[&str] = if powershell { &POWERSHELL_VALUE_SWITCHES } else { &[] };
    let word_end = |c: char| c.is_whitespace() || c == ':' || c == '*';
    let after = |sw: &&str| {
        let head = rest.get(..sw.len()).filter(|h| h.eq_ignore_ascii_case(sw))?;
        rest.get(head.len()..).filter(|tail| tail.starts_with(word_end))
    };
    plain.iter().find_map(after).or_else(|| {
        let tail = valued.iter().find_map(after)?;
        // `-ep:Bypass`: a value glued on with one `:`. A bare `:` (`-ep: -c:*`) is not one.
        let value = tail.strip_prefix(':').filter(|v| !v.starts_with(word_end)).unwrap_or(tail).trim_start();
        if only_wild(value) {
            return Some(value);
        }
        let end = value.find(word_end).unwrap_or(value.len());
        value.get(end..).filter(|_| end > 0)
    })
}

/// Skip the launcher's own arguments, then read what is left as a new rule.
fn launched(rest: &str, hops: usize) -> bool {
    let mut rest = rest.trim_start();
    for _ in 0..MAX_LAUNCHER_ARGS {
        let (arg, tail) = rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
        if !launcher_arg(arg) {
            break;
        }
        rest = tail.trim_start();
    }
    !rest.is_empty() && interpreter_at(rest, hops)
}

/// `-n`, `--yes`, `FOO=1`, `30`, `5s`, `1.5m`, `1d`: an option, an env assignment or a duration.
fn launcher_arg(arg: &str) -> bool {
    let num = arg.strip_suffix(|c: char| matches!(c, 's' | 'm' | 'h' | 'd')).unwrap_or(arg);
    let duration = num.bytes().any(|b| b.is_ascii_digit()) && num.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    !arg.is_empty() && (arg.starts_with('-') || arg.contains('=') || duration)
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
