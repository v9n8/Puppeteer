//! GitHub PR creation for the dialog, with a client for the account the
//! dialog showed (not only the project default), and the repository's PR
//! template for the draft.

use std::path::Path;

use serde::Serialize;

use super::ai_trace::TraceHit;

/// A PR template longer than this is cut (the draft prompt caps it again).
const TEMPLATE_MAX_BYTES: u64 = 8 * 1024;
/// Where GitHub looks for a single PR template, in its order.
const TEMPLATE_DIRS: [&str; 3] = [".github", "", "docs"];
const TEMPLATE_NAME: &str = "pull_request_template.md";

#[derive(Serialize, Debug)]
pub struct PrDraft {
    pub title: String,
    pub body: String,
    pub base: String,
    pub template_used: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PrResult {
    Created { url: String, number: u64 },
    /// The title or body carries AI-trace lines: nothing was sent.
    AiTrace { hits: Vec<TraceHit> },
    /// GitHub refused (a PR for the branch exists, no access …).
    Failed { message: String },
}

/// The repository's PR template (`.github/`, the root, then `docs/`; the
/// file name in any case), at most [`TEMPLATE_MAX_BYTES`].
pub fn find_template(top: &Path) -> Option<String> {
    for dir in TEMPLATE_DIRS {
        let dir = if dir.is_empty() { top.to_path_buf() } else { top.join(dir) };
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let found = entries
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(TEMPLATE_NAME) && e.path().is_file());
        let Some(entry) = found else { continue };
        let Ok(file) = std::fs::File::open(entry.path()) else { continue };
        let mut buf = Vec::new();
        use std::io::Read;
        if file.take(TEMPLATE_MAX_BYTES).read_to_end(&mut buf).is_ok() {
            let text = String::from_utf8_lossy(&buf).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// `origin/main` → `main`: the branch name a PR's base takes.
pub fn base_name(default_base: &str, remote: &str) -> String {
    default_base.strip_prefix(&format!("{remote}/")).unwrap_or(default_base).to_string()
}

/// Create the PR on `owner/repo` from `head` into `base` (the repository's
/// default branch when empty) as `account_id`.
pub async fn create(account_id: &str, owner: &str, repo: &str, head: &str, base: &str, title: &str, body: &str) -> PrResult {
    let failed = |e: &dyn std::fmt::Display| PrResult::Failed { message: crate::runs::transcript::redact(&e.to_string()) };
    let client = match crate::github::client_for_account(account_id) {
        Ok(c) => c,
        Err(e) => return failed(&e),
    };
    let base = if base.trim().is_empty() {
        match client.repos(owner, repo).get().await {
            Ok(r) => r.default_branch.unwrap_or_else(|| "main".to_string()),
            Err(e) => return failed(&e),
        }
    } else {
        base.trim().to_string()
    };
    match client.pulls(owner, repo).create(title, head, base).body(body.to_string()).send().await {
        Ok(pr) => PrResult::Created { url: pr.html_url.map(|u| u.to_string()).unwrap_or_default(), number: pr.number },
        Err(e) => failed(&e),
    }
}
