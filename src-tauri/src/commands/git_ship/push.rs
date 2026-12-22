//! The dialog's push. HTTPS goes through the app's loopback proxy with a
//! one-push credential (`proxy::app_push`): git gets the Puppeteer credential
//! helper and an `insteadOf` rewrite for the chosen account's host only, and
//! the proxy injects the account's token app-side — the PAT is never on a
//! command line, in git's env or in its output. SSH uses the user's agent.
//! Every inherited credential helper and token is dropped, so git cannot fall
//! back to the user's global credentials for HTTPS.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use super::commit::ASKPASS_VARS;
use crate::commands::runs::start_wiring::{git_config_entries, INHERITED_GIT_TOKENS};
use crate::gitx::write::run_write;
use crate::runs::broker::proxy::wiring;
use crate::runs::broker::token::GitAccount;

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PushResult {
    Pushed { remote: String, branch: String },
    /// Rejected, auth, network: git's output (token-free); the commit stays local.
    Failed { output: String },
}

/// Run variables an app push must not carry: a run's identity and proxy
/// credential, an account picked by env, prompt programs.
const RUN_VARS: [&str; 6] =
    ["PUPPETEER_RUN_ID", "PUPPETEER_BROKER_SOCK", "PUPPETEER_GIT_ACCOUNT", "PUPPETEER_PROXY_URL", "PUPPETEER_PROXY_TOKEN", "PUPPETEER_PROJECT_ID"];

/// Every inherited variable removed from a push's env.
pub fn removed_vars() -> Vec<&'static str> {
    INHERITED_GIT_TOKENS.iter().chain(ASKPASS_VARS.iter()).chain(RUN_VARS.iter()).copied().collect()
}

/// Whether `name` is a branch name git accepts (`git check-ref-format
/// --branch`), checked before git sees it. Pure.
pub fn valid_branch_name(name: &str) -> bool {
    let bad_char = |c: char| c.is_ascii_control() || c == ' ' || "~^:?*[\\".contains(c);
    !name.is_empty()
        && !name.starts_with('-')
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with('.')
        && name != "@"
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && !name.chars().any(bad_char)
        && name.split('/').all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
}

/// `git push --no-follow-tags [--set-upstream] <remote> HEAD:refs/heads/<branch>`:
/// one explicit ref, no tags, no configured refspecs. `Err` for a remote or
/// branch that could be read as an option.
pub fn push_args(remote: &str, branch: &str, set_upstream: bool) -> Result<Vec<String>, String> {
    if remote.is_empty() || remote.starts_with('-') {
        return Err(format!("Not a remote: {remote}"));
    }
    if !valid_branch_name(branch) {
        return Err(format!("Not a valid branch name: {branch}"));
    }
    let mut v = vec!["push".to_string(), "--no-follow-tags".into()];
    if set_upstream {
        v.push("--set-upstream".into());
    }
    v.push(remote.to_string());
    v.push(format!("HEAD:refs/heads/{branch}"));
    Ok(v)
}

/// What a proxied push's env is built from.
pub struct ProxyPush<'a> {
    /// `git-credential-puppeteer` in the shim dir.
    pub helper: &'a Path,
    pub proxy_url: &'a str,
    /// The one-push proxy credential (never the PAT).
    pub credential: &'a str,
    pub account: &'a GitAccount,
    /// `GIT_CONFIG_*` entries the app inherited (kept, ours follow).
    pub base: usize,
    pub no_proxy: (Option<&'a str>, Option<&'a str>),
    pub path: Option<OsString>,
    pub windows: bool,
}

/// The env of an HTTPS push through the proxy. Pure. Entry 0 resets the
/// inherited credential helpers, entry 1 is Puppeteer's helper, then the
/// proxy rewrite for the chosen account's host only.
pub fn push_env(p: &ProxyPush<'_>) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    let entries = git_config_entries(p.helper, None, p.windows);
    for (i, (key, value)) in entries.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{}", p.base + i).into(), (*key).into()));
        env.push((format!("GIT_CONFIG_VALUE_{}", p.base + i).into(), value.clone()));
    }
    let rewrites = wiring::rewrites_for(std::slice::from_ref(p.account));
    // Sets GIT_CONFIG_COUNT to the total.
    for (k, v) in wiring::config_env(p.base + entries.len(), p.proxy_url, &rewrites) {
        env.push((k.into(), v.into()));
    }
    env.push((wiring::PROXY_URL_ENV.into(), p.proxy_url.into()));
    env.push((wiring::PROXY_TOKEN_ENV.into(), p.credential.into()));
    for (k, v) in wiring::no_proxy_env(p.no_proxy.0, p.no_proxy.1) {
        env.push((k.into(), v.into()));
    }
    if let Some(path) = &p.path {
        env.push(("PATH".into(), path.clone()));
    }
    env
}

/// Run the push; git's refusal is a [`PushResult::Failed`].
pub fn push(top: &Path, args: Vec<String>, env: &[(OsString, OsString)], timeout: Duration, remote: &str, branch: &str) -> Result<PushResult, String> {
    let out = run_write(top, args, env, &removed_vars(), timeout).map_err(|e| {
        if e == crate::gitx::TIMED_OUT {
            format!("git push did not finish in {} s (waiting for a passphrase or the network?)", timeout.as_secs())
        } else {
            e
        }
    })?;
    if out.success {
        Ok(PushResult::Pushed { remote: remote.to_string(), branch: branch.to_string() })
    } else {
        Ok(PushResult::Failed { output: crate::runs::transcript::redact(&out.combined()) })
    }
}

/// `git checkout -b <name>` after git itself accepted the name.
pub fn create_branch(top: &Path, name: &str, timeout: Duration) -> Result<(), String> {
    if !valid_branch_name(name) {
        return Err(format!("Not a valid branch name: {name}"));
    }
    crate::gitx::run(top, None, ["check-ref-format", "--branch", name]).map_err(|_| format!("Not a valid branch name: {name}"))?;
    let out = run_write(top, ["checkout", "-b", name], &[], &ASKPASS_VARS, timeout)?;
    if out.success {
        Ok(())
    } else {
        Err(crate::runs::transcript::redact(&out.combined()))
    }
}
