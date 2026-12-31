//! Source guard: a Keychain read can wait behind a macOS prompt for as long as the user leaves it
//! open; inside an `async fn` it holds the Tokio worker (and every task queued there, deadlines
//! included). A call goes in a sync fn handed to `spawn_blocking` (or a `blocking(` helper) on the
//! same line, or, for a command the user clicks and waits on, into [`ALLOWED`] with a reason.
//!
//! Text-level, built on `remote::lock_scan::async_fn_lines`. Limits:
//! - an `async move {}` block or a closure returning a future is not an `async fn`;
//! - a call behind a sync wrapper not in [`KEYCHAIN`] is not seen (e.g. `row_to_*` → `has_*_secret`:
//!   only list / form commands call those), nor a fn passed by name without `(`;
//! - a multi-line `spawn_blocking(move || {` body is read as on the worker: keep the call on the
//!   `spawn_blocking(` line or in a named sync fn;
//! - a line with `spawn_blocking(` / `blocking(` is skipped whole, so a second, direct call on that
//!   same line is not seen;
//! - an [`ALLOWED`] name covers every fn of that name in its file;
//! - like the `BEGIN` guard, code after the first inline `mod tests {` is not read.

use crate::remote::lock_scan::async_fn_lines;
use crate::test_sources::sources;
use std::collections::HashSet;
use std::path::Path;

/// A Keychain call: the `secrets` module, and sync wrappers around it that async code calls by name.
const KEYCHAIN: &[&str] = &["secrets::", "client_for_account(", "with_vault(", "unlocked("];

/// `secrets` fns that do not touch the Keychain (by name and comment: the module is not readable here).
const NOT_KEYCHAIN: &[(&str, &str)] = &[
    ("secrets::store_name()", "names the platform's secret store"),
    ("secrets::vault_header_loaded()", "reads the vault state kept in memory"),
];

const SECRET_NOTES: &str = "Secret Notes screen: the user acts and waits on the vault";

/// (file, async fns, reason): allowed to call the Keychain on the worker.
const ALLOWED: &[(&str, &[&str], &str)] = &[
    ("src/commands/aws_accounts.rs", &["delete_aws_account"], "Settings: the user deletes the account and waits"),
    (
        "src/commands/github_accounts.rs",
        &["create_github_account", "update_github_account", "delete_github_account", "validate_github_account"],
        "Settings account form and its Test button",
    ),
    (
        "src/commands/gitlab_accounts.rs",
        &["create_gitlab_account", "update_gitlab_account", "delete_gitlab_account", "validate_gitlab_account"],
        "Settings account form and its Test button",
    ),
    (
        "src/commands/google.rs",
        &[
            "add_google_account",
            "validate_google_account",
            "reauth_google_account",
            "delete_google_account",
            "google_client_status",
            "google_forget_client",
        ],
        "Settings > Google screens and their buttons",
    ),
    ("src/commands/mcp.rs", &["create_mcp_server", "update_mcp_server", "import_backup_mcp"], "MCP server form save / import"),
    ("src/commands/mcp_export.rs", &["export_mcp_server", "import_mcp_server"], "MCP export / import buttons"),
    (
        "src/commands/settings_backup.rs",
        &["apply_bundle", "import_vps", "import_github", "import_gitlab", "import_google"],
        "Backup import the user starts and waits on",
    ),
    (
        "src/commands/vps_servers.rs",
        &["create_vps_server", "update_vps_server", "hard_delete_server"],
        "Servers form; delete for good from the Trash only",
    ),
    (
        "src/commands/github.rs",
        &["gitlab_client_for", "fetch_pr"],
        "Fetch issue / PR, Re-review and Check with AI clicks (no background caller)",
    ),
    ("src/github_mentions/launch.rs", &["create_run"], "Check with AI click on a mention"),
    ("src/import/commands.rs", &["import_candidates"], "Import screen: the user picks and waits"),
    ("src/trash_kinds/mcp_server.rs", &["purge", "stored_secrets_if_live"], "Trash > Delete forever; MCP Test connection"),
    (
        "src/commands/secret_vault.rs",
        &[
            "secret_vault_status",
            "secret_vault_setup",
            "unlock_with",
            "secret_vault_touch",
            "secret_vault_change_password",
            "secret_vault_merge_old",
            "secret_notes_list",
            "secret_note_reveal",
            "secret_note_copy",
            "secret_note_create",
            "secret_note_update",
            "secret_note_set_fields",
            "secret_note_set_project",
            "secret_note_delete",
            "secret_notes_reorder",
            "secret_note_from_note",
        ],
        SECRET_NOTES,
    ),
    (
        "src/commands/note_reminder_public.rs",
        &["secret_note_set_public_reminder", "secret_note_reminder_target"],
        SECRET_NOTES,
    ),
];

/// (file, async fn, callee, reason): the fn passes `callee` to code that runs it in `spawn_blocking`.
/// The pin is the hand-off shape (`callee)`, `callee,`, `|| callee(`), so a direct call to the same
/// callee, or any other Keychain call in the fn, is still reported.
const HANDED_OVER: &[(&str, &str, &str, &str)] = &[
    ("src/remote/keychain.rs", "auth_token", "crate::secrets::get_remote_auth_token)", WRAPPER),
    ("src/remote/keychain.rs", "has_auth_token", "crate::secrets::has_remote_auth_token)", WRAPPER),
    ("src/remote/keychain.rs", "set_auth_token", "|| crate::secrets::set_remote_auth_token(", WRAPPER),
    ("src/remote/keychain.rs", "clear_auth_token", "crate::secrets::delete_remote_auth_token)", WRAPPER),
    ("src/remote/keychain.rs", "master_password", "crate::secrets::get_remote_master_password)", WRAPPER),
    ("src/remote/keychain.rs", "has_master_password", "crate::secrets::has_remote_master_password)", WRAPPER),
    ("src/remote/keychain.rs", "set_master_password", "|| crate::secrets::set_remote_master_password(", WRAPPER),
    ("src/commands/settings_backup/auto.rs", "check", "crate::secrets::get_auto_backup_password,", AUTO),
    ("src/commands/settings_backup/auto.rs", "run_auto_backup_now", "crate::secrets::get_auto_backup_password,", AUTO),
    ("src/commands/settings_backup/auto.rs", "clear_auto_backup_password", "crate::secrets::clear_auto_backup_password)", AUTO),
];
const WRAPPER: &str = "`read` / `write` run it in spawn_blocking";
const AUTO: &str = "`attempt` / `clear_password` run it in spawn_blocking";

struct Rules<'a> {
    allowed: &'a [(&'a str, &'a [&'a str], &'a str)],
    handed_over: &'a [(&'a str, &'a str, &'a str, &'a str)],
    not_keychain: &'a [(&'a str, &'a str)],
}

const RULES: Rules<'static> = Rules { allowed: ALLOWED, handed_over: HANDED_OVER, not_keychain: NOT_KEYCHAIN };

/// The guard's own test files and the `#[cfg(test)]` files named `tests_*.rs` / `e2e.rs`.
fn is_test_file(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    name.ends_with("_tests.rs") || name.contains("/tests/") || file == "tests.rs" || file.starts_with("tests_") || file == "e2e.rs"
}

/// Inline test modules come last; cutting there keeps the line numbers right.
fn production(text: &str) -> &str {
    text.find("mod tests {").map_or(text, |k| &text[..k])
}

/// `needle` in `line` not right after an identifier character (`is_unlocked(` is not `unlocked(`).
fn has_word(line: &str, needle: &str) -> bool {
    line.match_indices(needle).any(|(at, _)| !line[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
}

fn handed_off(line: &str) -> bool {
    line.contains("spawn_blocking(") || has_word(line, "blocking(")
}

fn reads_keychain(line: &str) -> bool {
    KEYCHAIN.iter().any(|needle| has_word(line, needle))
}

/// `file:line` of each Keychain call on a worker, then each exception that no longer matches a call.
fn problems(files: &[(String, String)], rules: &Rules) -> Vec<String> {
    let mut out = Vec::new();
    let mut used: HashSet<(String, String)> = HashSet::new();
    let mut used_callees: HashSet<(String, String, String)> = HashSet::new();
    let mut used_not: HashSet<&str> = HashSet::new();
    for (name, text) in files {
        if is_test_file(name) {
            continue;
        }
        let text = text.replace("\r\n", "\n");
        for l in async_fn_lines(production(&text)) {
            if handed_off(&l.text) {
                continue;
            }
            let mut line = l.text.clone();
            for (t, _) in rules.not_keychain {
                if line.contains(t) {
                    used_not.insert(*t);
                    line = line.replace(t, "");
                }
            }
            for (f, n, callee, _) in rules.handed_over {
                if *f == name && *n == l.fn_name && line.contains(callee) {
                    used_callees.insert((name.clone(), l.fn_name.clone(), callee.to_string()));
                    line = line.replace(callee, "");
                }
            }
            if !reads_keychain(&line) {
                continue;
            }
            if rules.allowed.iter().any(|(f, fns, _)| *f == name && fns.contains(&l.fn_name.as_str())) {
                used.insert((name.clone(), l.fn_name.clone()));
                continue;
            }
            out.push(format!(
                "{name}:{}: async fn {} calls the Keychain on a worker: {}\n  fix: move the call into a sync fn and \
                 hand that to tokio::task::spawn_blocking; only a command the user clicks and waits on may instead go \
                 in ALLOWED (keychain_guard_tests.rs) with a one-line reason",
                l.line,
                l.fn_name,
                l.text.trim()
            ));
        }
    }
    for (file, fns, _) in rules.allowed {
        for f in fns.iter().filter(|f| !used.contains(&(file.to_string(), f.to_string()))) {
            out.push(format!("stale exception: {file} async fn {f} has no Keychain call any more; remove it from ALLOWED"));
        }
    }
    for (file, f, callee, _) in rules.handed_over {
        if !used_callees.contains(&(file.to_string(), f.to_string(), callee.to_string())) {
            out.push(format!("stale exception: {file} async fn {f} no longer passes `{callee}`; remove it from HANDED_OVER"));
        }
    }
    for (text, _) in rules.not_keychain.iter().filter(|(t, _)| !used_not.contains(t)) {
        out.push(format!("stale exception: `{text}` is called in no async fn; remove it from NOT_KEYCHAIN"));
    }
    out
}

/// Names a file imports from `crate::secrets` that hide a call from [`KEYCHAIN`]: a fn or module
/// (lower case) not itself a needle, or an alias. Types and `self` are fine.
fn hidden_imports(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, text) in files {
        // The `secrets` module family itself is the Keychain layer, out of this guard's scope.
        if is_test_file(name) || name.starts_with("src/secrets") {
            continue;
        }
        let code = production(text);
        // The text after `secrets` in `use crate::secrets…;` and in a group `use crate::{…, secrets…}`.
        let mut tails: Vec<&str> = Vec::new();
        for (at, _) in code.match_indices("use crate::secrets") {
            let tail = &code[at + "use crate::secrets".len()..];
            tails.push(&tail[..tail.find(';').unwrap_or(tail.len())]);
        }
        for (at, _) in code.match_indices("use crate::{") {
            let group = &code[at..];
            let group = &group[..group.find(';').unwrap_or(group.len())];
            for (k, _) in group.match_indices("secrets").filter(|(k, _)| group[..*k].ends_with(['{', ',', ' ', '\n'])) {
                let tail = &group[k + "secrets".len()..];
                let end = if tail.starts_with("::{") { tail.find('}').map(|e| e + 1) } else { tail.find([',', '}']) };
                tails.push(&tail[..end.unwrap_or(tail.len())]);
            }
        }
        for stmt in tails {
            let items = match stmt.strip_prefix("::") {
                Some(items) => items.trim_start_matches('{').trim_end_matches('}'),
                None if stmt.starts_with(" as ") => stmt,
                None => continue, // `use crate::secrets;` or another module (`secrets_x`)
            };
            for item in items.split(',').map(str::trim).filter(|i| !i.is_empty()) {
                let last = item.rsplit("::").next().unwrap_or(item);
                let named = last == "self" || last.starts_with(|c: char| c.is_ascii_uppercase());
                let ok = !item.split_whitespace().any(|w| w == "as") && (named || KEYCHAIN.contains(&format!("{last}(").as_str()));
                if !ok {
                    out.push(format!("{name}: `use crate::secrets{stmt}` imports `{item}`; call it as `secrets::…` so the guard sees it"));
                }
            }
        }
    }
    out
}

fn crate_sources() -> Vec<(String, String)> {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    files
}

fn check(name: &str, body: &str) -> Vec<String> {
    problems(&[(name.to_string(), body.to_string())], &Rules { allowed: &[], handed_over: &[], not_keychain: &[] })
}

#[test]
fn no_async_fn_calls_the_keychain_on_a_worker() {
    let found = problems(&crate_sources(), &RULES);
    assert!(found.is_empty(), "{}", found.join("\n"));
    let hidden = hidden_imports(&crate_sources());
    assert!(hidden.is_empty(), "{}", hidden.join("\n"));
}

/// The spec's mutation, in memory: one direct call planted in a real file is reported at its line,
/// also in a file that has exceptions (they are per fn), and the same with CRLF endings.
#[test]
fn a_planted_call_is_reported_at_its_line() {
    let anchor = "#[cfg(test)]\nmod tests {";
    for (name, planted) in [("src/runs/broker/mcp_creds.rs", "planted"), ("src/commands/google.rs", "planted2")] {
        let (_, text) = crate_sources().into_iter().find(|(n, _)| n == name).expect("file is gone");
        let text = text.replace("\r\n", "\n");
        let at = text.find(anchor).expect("inline test module is gone");
        let line = 1 + text[..at].matches('\n').count();
        let mutated = text.replacen(anchor, &format!("async fn {planted}() {{ crate::secrets::get_account_pat(\"x\"); }}\n{anchor}"), 1);
        for copy in [mutated.clone(), mutated.replace('\n', "\r\n")] {
            let found: Vec<String> = problems(&[(name.to_string(), copy)], &RULES)
                .into_iter()
                .filter(|p| !p.starts_with("stale exception"))
                .collect();
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].starts_with(&format!("{name}:{line}: async fn {planted} calls the Keychain")), "{}", found[0]);
        }
    }
}

#[test]
fn an_exception_without_a_call_is_stale() {
    let files = |body: &str| vec![("src/a.rs".to_string(), body.to_string())];
    let allowed: &[(&str, &[&str], &str)] = &[("src/a.rs", &["f", "g"], "x")];
    let rules = Rules { allowed, handed_over: &[], not_keychain: &[] };
    // `g` lost its call; `f` keeps it.
    let found = problems(&files("async fn f() { crate::secrets::x(); }\nasync fn g() { h().await; }"), &rules);
    assert_eq!(found, ["stale exception: src/a.rs async fn g has no Keychain call any more; remove it from ALLOWED"]);
    // Renamed fn, renamed file, a call moved onto a `spawn_blocking(` line.
    assert_eq!(problems(&files("async fn h() { crate::secrets::x(); }"), &rules).len(), 3);
    assert_eq!(problems(&[("src/b.rs".to_string(), "async fn f() { secrets::x(); }".to_string())], &rules).len(), 3);
    let moved = "async fn f() { crate::secrets::x(); }\nasync fn g() { spawn_blocking(crate::secrets::x).await; }";
    assert_eq!(problems(&files(moved), &rules).len(), 1);
    // An unused NOT_KEYCHAIN text and a HANDED_OVER callee no longer passed.
    let rules = Rules { allowed: &[], handed_over: &[("src/a.rs", "f", "crate::secrets::y", "x")], not_keychain: &[("secrets::n()", "x")] };
    let found = problems(&files("async fn f() { g().await; }"), &rules);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|p| p.starts_with("stale exception")), "{found:?}");
}

#[test]
fn a_sync_wrapper_in_an_async_fn_is_reported() {
    let n = |body: &str| check("src/a.rs", body).len();
    assert_eq!(n("async fn f() { let c = crate::github::client_for_account(\"a\"); }"), 1);
    assert_eq!(n("async fn f() { tokio::task::spawn_blocking(move || crate::github::client_for_account(&a)).await; }"), 0);
    assert_eq!(n("async fn f() { blocking(crate::secrets::x).await }"), 0);
    assert_eq!(n("async fn f() { non_blocking(crate::secrets::x) }"), 1);
    assert_eq!(n("async fn f() { with_vault(false, |d| Ok(())) }"), 1);
    assert_eq!(n("async fn f() { unlocked(false, |d, k| Ok(())) }"), 1);
    assert_eq!(n("async fn f() { vault::is_unlocked(id); vault::set_unlocked(&id, k, false); }"), 0);
    assert_eq!(n("fn f() { crate::secrets::x(); }"), 0);
    assert_eq!(n("fn f() {}\nmod tests {\nasync fn t() { crate::secrets::x(); }\n}"), 0);
    assert_eq!(check("src/x/tests_y.rs", "async fn f() { crate::secrets::x(); }").len(), 0);
    assert_eq!(check("src/x/e2e.rs", "async fn f() { crate::secrets::x(); }").len(), 0);
    // A trait method without a body does not take the next item as its body.
    assert_eq!(n("trait T { async fn a(&self); }\nfn read_now() { crate::secrets::x(); }"), 0);
    let impl_after = "trait T { async fn a(&self) -> [u8; 2]; }\nimpl T for X {\n    async fn a(&self) { crate::secrets::x(); }\n}";
    let found = check("src/a.rs", impl_after);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("src/a.rs:3: async fn a calls"), "{}", found[0]);
    // CRLF: same line numbers.
    let two = "fn g() {}\nasync fn f() {\n    crate::secrets::x();\n}";
    assert_eq!(check("src/a.rs", two), check("src/a.rs", &two.replace('\n', "\r\n")));
    assert!(check("src/a.rs", two)[0].starts_with("src/a.rs:3:"));
}

#[test]
fn exceptions_cover_only_what_they_name() {
    let rules = Rules {
        allowed: &[],
        handed_over: &[("src/a.rs", "f", "crate::secrets::get_pw,", "x")],
        not_keychain: &[("secrets::store_name()", "x")],
    };
    let run = |body: &str| problems(&[("src/a.rs".to_string(), body.to_string())], &rules);
    assert!(run("async fn f() { core(crate::secrets::get_pw, p).await; log(crate::secrets::store_name()); }").is_empty());
    // Another Keychain call in the handed-over fn, or beside the NOT_KEYCHAIN text, is still a call.
    let extra = run("async fn f() { core(crate::secrets::get_pw, p).await; crate::secrets::get_other(); log(crate::secrets::store_name()); }");
    assert_eq!(extra.len(), 1, "{extra:?}");
    let beside = run("async fn f() { core(crate::secrets::get_pw, p).await; g(crate::secrets::store_name(), crate::secrets::get_pat()); }");
    assert_eq!(beside.len(), 1, "{beside:?}");
    // A direct call to the pinned callee itself (the hand-off shape is pinned, not the name).
    let pinned = Rules {
        allowed: &[],
        handed_over: &[("src/a.rs", "f", "crate::secrets::get_pw)", "x"), ("src/a.rs", "f", "|| crate::secrets::set_pw(", "x")],
        not_keychain: &[],
    };
    let run_pinned = |body: &str| problems(&[("src/a.rs".to_string(), body.to_string())], &pinned);
    assert!(run_pinned("async fn f() { read(e, None, crate::secrets::get_pw).await; write(e, move || crate::secrets::set_pw(&t)).await; }").is_empty());
    let direct = run_pinned("async fn f() { read(e, None, crate::secrets::get_pw).await; let t = crate::secrets::get_pw(); write(e, move || crate::secrets::set_pw(&t)).await; }");
    assert_eq!(direct.len(), 1, "{direct:?}");
    let direct = run_pinned("async fn f() { read(e, None, crate::secrets::get_pw).await;\n write(e, move || crate::secrets::set_pw(&t)).await;\n crate::secrets::set_pw(&t); }");
    assert_eq!(direct.len(), 1, "{direct:?}");
    // The callee is allowed in that fn only.
    let other = run("async fn f() { core(crate::secrets::get_pw, p).await; }\nasync fn g() { core(crate::secrets::get_pw, p).await; log(crate::secrets::store_name()); }");
    assert_eq!(other.len(), 1, "{other:?}");
}

#[test]
fn a_fn_imported_from_secrets_by_name_is_reported() {
    let n = |body: &str| hidden_imports(&[("src/a.rs".to_string(), body.to_string())]).len();
    assert_eq!(n("use crate::secrets;\nuse crate::secrets::{self, McpSecrets};\nuse crate::secrets::with_vault;"), 0);
    assert_eq!(n("use crate::secrets::get_account_pat;"), 1);
    assert_eq!(n("use crate::secrets::{self, get_account_pat, reload};"), 2);
    assert_eq!(n("use crate::secrets::reload::load;"), 1);
    assert_eq!(n("use crate::secrets as s;"), 1);
    assert_eq!(n("use crate::secrets::{self as s};"), 1);
    assert_eq!(hidden_imports(&[("src/secrets_x.rs".to_string(), "use crate::secrets::get;".to_string())]).len(), 0);
    // A group under `crate`.
    assert_eq!(n("use crate::{db::Db, secrets, secrets::{self, McpSecrets}, gitx::run};"), 0);
    assert_eq!(n("use crate::{db::Db, secrets::get_account_pat, gitx::run};"), 1);
    assert_eq!(n("use crate::{\n    secrets::{self, get_account_pat},\n    db::Db,\n};"), 1);
    assert_eq!(n("use crate::{secrets as s, db::Db};"), 1);
}

#[test]
fn every_exception_says_why_in_one_line() {
    let reasons = ALLOWED.iter().map(|r| r.2).chain(HANDED_OVER.iter().map(|r| r.3)).chain(NOT_KEYCHAIN.iter().map(|r| r.1));
    for reason in reasons {
        assert!(!reason.trim().is_empty() && !reason.contains('\n') && reason.len() <= 100, "{reason:?}");
    }
    let mut seen = HashSet::new();
    for (file, fns, _) in ALLOWED {
        for f in *fns {
            assert!(seen.insert((*file, *f)), "{file} {f} is listed twice");
        }
    }
    for (file, f, _, _) in HANDED_OVER {
        assert!(!seen.contains(&(*file, *f)), "{file} {f} is both ALLOWED and HANDED_OVER");
    }
}
