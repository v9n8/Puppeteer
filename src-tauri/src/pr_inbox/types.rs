//! What one inbox round returns to the UI. JSON stays snake_case; the FE mirrors
//! these in `src/stores/prInbox.ts`.

use super::stats::PrStats;
use serde::Serialize;

/// A pull request awaiting the current user's review, aggregated across every
/// configured GitHub account, plus its mapping to a puppeteer project (if any).
#[derive(Debug, Serialize, Clone)]
pub struct PrInboxItem {
    /// Account whose review request surfaced this PR (label for display).
    pub account_id: String,
    pub account_label: String,
    pub owner: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub html_url: String,
    pub author_login: String,
    pub author_avatar_url: Option<String>,
    /// True for bot authors (dependabot, renovate, GitHub Apps) — the UI hides
    /// or groups them separately so they don't drown out human PRs.
    pub author_is_bot: bool,
    pub draft: bool,
    /// Label names, in GitHub's order.
    pub labels: Vec<String>,
    pub updated_at: String,
    /// True when a puppeteer repo row matches owner/repo — enables the Review action.
    pub mapped: bool,
    pub project_id: Option<String>,
    pub repo_id: Option<String>,
    pub project_name: Option<String>,
    /// Most recent existing `review_pr` run for this PR in the mapped repo
    /// (if any) — lets the UI link to it and avoid spawning a duplicate session.
    pub existing_run_id: Option<String>,
    pub existing_run_status: Option<String>,
    /// Newest reading-guide run of the PR (`guide`), which never fills the
    /// review fields above.
    pub guide_run_id: Option<String>,
    /// Every one of the user's accounts that was asked to review this PR, in
    /// account order. `account_id`/`account_label` above stay the first hit —
    /// that is the account the Review action runs as.
    pub reviewer_accounts: Vec<PrInboxReviewerAccount>,
    /// Other pending reviewers (users and teams), excluding the user's own
    /// accounts. Best-effort: empty when the GraphQL lookup failed.
    pub requested_reviewers: Vec<PrRequestedReviewer>,
    /// GitHub's `headRefOid` this round. Best-effort: None when the GraphQL
    /// lookup failed.
    pub head_sha: Option<String>,
    /// `head_sha` in the linked review run's task file: None without a run, or
    /// when the file is gone or older than the key.
    pub reviewed_head_sha: Option<String>,
    /// The PR moved since its review (`rereview::needs_rereview`).
    pub needs_rereview: bool,
    /// Size, CI, review decision and reviewed-elsewhere. Best-effort: every
    /// field None when the GraphQL lookup failed.
    #[serde(flatten)]
    pub stats: PrStats,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct PrInboxReviewerAccount {
    pub account_id: String,
    pub account_label: String,
}

/// A pending review request on a PR: a user (`kind = "user"`, login) or a team
/// (`kind = "team"`, `org/slug` — GitHub's `combinedSlug` — or the bare slug).
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct PrRequestedReviewer {
    pub login_or_slug: String,
    pub kind: String,
    pub avatar_url: Option<String>,
}

/// An account whose review-request fetch failed (after retries) while building
/// the PR inbox. Surfaced to the UI so a missing PR reads as "fetch failed, try
/// again" instead of "no PRs" — the old silent `continue` hid these entirely.
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct PrInboxAccountError {
    pub account_id: String,
    pub account_label: String,
    pub message: String,
}

/// Result of aggregating review requests across all accounts: the PRs found,
/// plus any accounts whose fetch failed so the UI can warn instead of silently
/// dropping their PRs.
#[derive(Debug, Serialize, Clone)]
pub struct PrInboxResult {
    pub items: Vec<PrInboxItem>,
    pub errors: Vec<PrInboxAccountError>,
    /// Accounts whose search answered this round (200, or 304 on a cached list).
    /// The seen set uses it to keep a just-added or failing account quiet.
    pub fetched_accounts: Vec<String>,
}

/// The last finished round, as the read-cache command and the
/// `pr-inbox://updated` event send it.
#[derive(Debug, Serialize, Clone)]
pub struct CachedPrInbox {
    #[serde(flatten)]
    pub result: PrInboxResult,
    /// RFC 3339, UTC.
    pub fetched_at: String,
}
