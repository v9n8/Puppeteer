//! What a My PRs round returns to the UI. JSON stays snake_case; the FE mirrors
//! these in `src/stores/myPrs.ts`.

use crate::pr_inbox::types::PrInboxAccountError;
use serde::Serialize;

/// The one group a PR sits in: the first that matches, in this order
/// (`classify::group`).
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MyPrGroup {
    Action,
    Ready,
    Waiting,
    Draft,
}

/// Where one reviewer stands on the PR.
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Approved,
    /// The approval is for a commit that is no longer the head.
    ApprovedStale,
    ChangesRequested,
    Commented,
    /// Still requested, no review since.
    Pending,
}

/// A reviewer of one of the user's PRs: a user / bot login, or a team
/// (`kind = "team"`, `org/slug` or the bare slug).
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct MyPrReviewer {
    pub login: String,
    pub kind: String,
    pub avatar_url: Option<String>,
    pub is_bot: bool,
    pub state: ReviewState,
    /// Their latest opinionated review asks for changes. Stays true when they
    /// are requested again (the chip then reads Pending): the PR still needs
    /// action, with or without branch protection.
    #[serde(skip)]
    pub changes_requested: bool,
}

/// What a review or comment says, for the notification line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Approved,
    ChangesRequested,
    Commented,
}

/// A review or issue comment on the PR, identified by its GitHub node id.
#[derive(Debug, Clone, PartialEq)]
pub struct MyPrEvent {
    pub id: String,
    pub kind: EventKind,
    /// Author login; empty for a deleted user.
    pub who: String,
    /// Written by a person: not a bot, not one of the user's own accounts.
    pub person: bool,
}

/// One open PR authored by one of the user's accounts.
#[derive(Debug, Serialize, Clone)]
pub struct MyPrItem {
    /// `owner/repo#number`, lowercased (`fetch::pr_map_key`).
    pub key: String,
    /// The first account (account order) that listed it.
    pub account_id: String,
    pub account_label: String,
    pub owner: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub html_url: String,
    pub draft: bool,
    pub updated_at: String,
    pub group: MyPrGroup,
    /// `APPROVED` / `CHANGES_REQUESTED` / `REVIEW_REQUIRED`; None when unknown.
    pub review_decision: Option<String>,
    /// Head commit's check rollup; None for no checks or unknown.
    pub ci_state: Option<String>,
    /// `mergeable = CONFLICTING`.
    pub conflict: bool,
    pub reviewers: Vec<MyPrReviewer>,
    /// Unresolved threads started by a person.
    pub open_threads: u32,
    /// Every account that listed it, in account order: the seen state keys on them.
    #[serde(skip)]
    pub account_ids: Vec<String>,
    #[serde(skip)]
    pub events: Vec<MyPrEvent>,
}

#[derive(Debug, Serialize, Clone, Default)]
pub struct MyPrsResult {
    /// Newest update first.
    pub items: Vec<MyPrItem>,
    pub errors: Vec<PrInboxAccountError>,
    /// Accounts whose fetch answered this round.
    pub fetched_accounts: Vec<String>,
}

/// The last My PRs part of a round, as `get_cached_my_prs` and
/// `my-prs://updated` send it.
#[derive(Debug, Serialize, Clone)]
pub struct CachedMyPrs {
    #[serde(flatten)]
    pub result: MyPrsResult,
    /// RFC 3339, UTC.
    pub fetched_at: String,
    /// This part failed (timeout, accounts unreadable): `result` is the last
    /// list that loaded (empty before any).
    pub error: Option<String>,
}
