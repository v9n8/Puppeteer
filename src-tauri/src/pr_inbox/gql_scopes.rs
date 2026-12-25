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

/// The account's PAT changed (saved, validated or deleted): try the full query
/// again, as the new token may carry `read:org`.
pub(crate) fn forget_account(account_id: &str) {
    REDUCED.forget(account_id);
}
