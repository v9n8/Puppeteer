//! What the Mentions screen gets from the backend (serde snake_case, mirrored by
//! `src/lib/githubMentions.ts`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MentionKind {
    Issue,
    Pr,
    Discussion,
}

impl MentionKind {
    /// The prefix of its thread key.
    pub fn key_prefix(self) -> &'static str {
        match self {
            MentionKind::Issue => "issue",
            MentionKind::Pr => "pr",
            MentionKind::Discussion => "discussion",
        }
    }
}

/// One issue / PR / discussion where someone `@`-mentioned one account: one row
/// per (account, thread), showing the newest mention.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MentionRow {
    /// `<account_id>|<thread_key>`.
    pub key: String,
    /// `issue:owner/repo#12`, `pr:owner/repo#12` or `discussion:owner/repo#<notification id>`.
    pub thread_key: String,
    pub account_id: String,
    pub account_label: String,
    pub owner: String,
    pub repo: String,
    pub kind: MentionKind,
    /// None for a discussion whose number GitHub did not give.
    pub number: Option<u64>,
    pub title: String,
    /// Login of the person who mentioned the account; None for a discussion.
    pub mentioner: Option<String>,
    /// Plain text of the mention, cut at 300 characters; None for a discussion.
    /// Third-party text: never render it as HTML.
    pub excerpt: Option<String>,
    /// The mentioning comment (description → the issue / PR page).
    pub html_url: String,
    /// RFC 3339 creation time of the mention (a discussion: its update time).
    pub mentioned_at: String,
    /// Names the current mention, so a newer one counts as new again.
    pub marker: String,
    /// The repo belongs to a live project (first one by creation).
    pub mapped: bool,
    pub project_id: Option<String>,
    pub repo_id: Option<String>,
    /// The live session "Check with AI" started for this row.
    pub run_id: Option<String>,
    pub run_project_id: Option<String>,
    /// Hidden by a thread or repo mute.
    pub muted: bool,
    /// The current mention was opened (on GitHub, or by Check with AI / View session).
    pub opened: bool,
}

/// An account the round could not read. `code` = `missing_notifications_scope`
/// when its token cannot read notifications; None for any other failure.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MentionAccountError {
    pub account_id: String,
    pub account_label: String,
    pub code: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuteScope {
    Thread,
    Repo,
}

/// One muted thread (`key` = thread key) or repo (`key` = `repo:owner/repo`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MuteEntry {
    pub scope: MuteScope,
    pub key: String,
    /// What the Display popover lists (`owner/repo#12 · title`, `owner/repo`).
    pub label: String,
    /// RFC 3339 time it was muted.
    pub at: String,
}

/// The last round, served to every window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CachedMentions {
    /// Newest mention first; muted rows included (flagged `muted`).
    pub rows: Vec<MentionRow>,
    pub errors: Vec<MentionAccountError>,
    pub muted: Vec<MuteEntry>,
    /// RFC 3339 end of the round; empty when no round ran yet.
    pub fetched_at: String,
}

/// What "Check with AI" gives the screen: the run to start (or open).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MentionCheck {
    pub run_id: String,
    pub project_id: String,
    /// The first message to start the run with; None = the row was already
    /// linked to a live run (open it, start nothing).
    pub goal: Option<String>,
}

/// One round's fetch, before the settings-backed flags are applied.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MentionsResult {
    pub rows: Vec<MentionRow>,
    pub errors: Vec<MentionAccountError>,
}
