//! GitHub refuses a whole GraphQL call when the token lacks a scope one
//! selected field needs: a classic PAT without `read:org` cannot read team
//! slugs. Both PR Inbox queries then ask again without the team fragments, and
//! the account is remembered so later rounds skip the failing call.

use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Mutex;

/// The team fragments of both queries' `requestedReviewer` selection. Dropped
/// whole: a team without a name is skipped by both parsers anyway.
pub(super) const TEAM_FIELDS: &str =
    " ... on Team{ slug combinedSlug avatarUrl } ... on EnterpriseTeam{ slug combinedSlug }";

pub(super) fn without_team_fields(query: &str) -> String {
    query.replacen(TEAM_FIELDS, "", 1)
}

/// The answer is a scope refusal: no search data, and an error typed
/// `INSUFFICIENT_SCOPES` or worded like GitHub's scope message. A partial
/// answer (search data plus errors) is not one.
pub(super) fn lacks_scopes(resp: &Value) -> bool {
    if resp.pointer("/data/search").is_some_and(Value::is_object) {
        return false;
    }
    let mut errors = resp.get("errors").and_then(Value::as_array).into_iter().flatten();
    errors.any(|e| {
        e.get("type").and_then(Value::as_str) == Some("INSUFFICIENT_SCOPES")
            || e.get("message").and_then(Value::as_str).is_some_and(|m| m.contains("required scopes"))
    })
}

/// Account ids whose token needs the query without team fields.
pub(crate) struct ReducedQuery(Mutex<BTreeSet<String>>);

impl ReducedQuery {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(BTreeSet::new()))
    }

    fn ids(&self) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn needs(&self, account_id: &str) -> bool {
        self.ids().contains(account_id)
    }

    pub(super) fn mark(&self, account_id: &str) {
        self.ids().insert(account_id.to_string());
    }

    pub(super) fn forget(&self, account_id: &str) {
        self.ids().remove(account_id);
    }
}

/// For the process lifetime; tests use their own [`ReducedQuery`].
pub(super) static REDUCED: ReducedQuery = ReducedQuery::new();

/// Scopes that let a classic PAT read team slugs: GitHub's refusal names
/// `read:org` and `read:discussion`, and the write / admin forms include them.
const TEAM_SLUG_SCOPES: [&str; 5] = ["read:org", "write:org", "admin:org", "read:discussion", "write:discussion"];

pub(crate) fn can_read_team_slugs<S: AsRef<str>>(scopes: &[S]) -> bool {
    scopes.iter().any(|s| TEAM_SLUG_SCOPES.contains(&s.as_ref().trim()))
}

/// Stored scope lists from both sides of the rule, all carrying repo: the seeding
/// and the Validate read:org note are tested on the same inputs.
#[cfg(test)]
pub(crate) const STORED_SCOPE_SAMPLES: [&str; 7] = [
    "repo",
    "repo, read:org",
    "repo, write:org",
    "public_repo, admin:org",
    "repo, read:discussion",
    "repo, write:discussion",
    "project, repo, workflow",
];

/// Marks the account when its stored scopes (the last save / Validate) show the
/// full query would be refused, so even the first round sends no refused call.
/// An empty list (fine-grained or unknown) says nothing: the refusal
/// try-then-fall-back stays. Never forgets: a stale "has read:org" must not undo
/// a mark learned from a real refusal.
pub(super) fn seed_from_stored_scopes(reduced: &ReducedQuery, account_id: &str, stored: &str) {
    let scopes: Vec<&str> = stored.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if !scopes.is_empty() && !can_read_team_slugs(&scopes) {
        reduced.mark(account_id);
    }
}

/// The account's PAT changed (saved, validated or deleted): try the full query
/// again, as the new token may carry `read:org`.
pub(crate) fn forget_account(account_id: &str) {
    REDUCED.forget(account_id);
}
