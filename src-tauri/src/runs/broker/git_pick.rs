//! Which git or cloud account one brokered call uses when the call names none.
//! A project with several enabled accounts and no default gets a coded error
//! naming them, never "the first one": silently acting as another identity
//! (another GitHub user, another AWS account) is worse than stopping.
//! Reasons carry labels, usernames and account ids only, never a secret.

use super::token::{
    find_account, AccountSelect, GitAccount, GIT_ACCOUNT_ENV, UNKNOWN_CLOUD_ACCOUNT, UNKNOWN_GIT_ACCOUNT,
};

/// Deny-reason marker: several git accounts are enabled for the project and
/// none is its default, so the call does not guess.
pub const GIT_ACCOUNT_AMBIGUOUS: &str = "git_account_ambiguous";

/// Deny-reason marker: several AWS / Azure accounts are enabled for the
/// project and none is its default.
pub const CLOUD_ACCOUNT_AMBIGUOUS: &str = "cloud_account_ambiguous";

/// The marker of an account-selection error: the broker passes these reasons
/// to the agent as they are (they tell it what to set) and audits the marker.
pub fn selection_code(e: &str) -> Option<&'static str> {
    [UNKNOWN_GIT_ACCOUNT, GIT_ACCOUNT_AMBIGUOUS, UNKNOWN_CLOUD_ACCOUNT, CLOUD_ACCOUNT_AMBIGUOUS]
        .into_iter()
        .find(|code| e.starts_with(code))
}

/// Pick the account for one call: the named one (must be enabled), else the
/// URL username's account when it is one, else the default, else the only
/// enabled account. Several and no default → `Err` [`GIT_ACCOUNT_AMBIGUOUS`].
/// `Ok(None)` only when no account applies (fail-closed).
pub(super) fn pick_account<'a>(
    accounts: &'a [GitAccount],
    default: Option<&str>,
    sel: &AccountSelect<'_>,
    provider: &str,
) -> Result<Option<&'a GitAccount>, String> {
    if let Some(want) = sel.account.map(str::trim).filter(|s| !s.is_empty()) {
        return match find_account(accounts, want) {
            Some(a) => Ok(Some(a)),
            None => Err(unknown_account_reason(provider, want, accounts)),
        };
    }
    if let Some(a) = sel.url_username.and_then(|u| find_account(accounts, u)) {
        return Ok(Some(a));
    }
    if let Some(a) = default.and_then(|d| accounts.iter().find(|a| a.id == d)) {
        return Ok(Some(a));
    }
    match accounts {
        [] => Ok(None),
        [only] => {
            tracing::info!(event = "git_account_single_fallback", provider, account = %only.label);
            Ok(Some(only))
        }
        several => {
            tracing::warn!(event = "git_account_ambiguous", provider, count = several.len());
            let list = several.iter().map(GitAccount::display).collect::<Vec<_>>().join(", ");
            Err(format!(
                "{GIT_ACCOUNT_AMBIGUOUS}: {} {provider} accounts are enabled for this project and none \
                 is its default: {list}. Set a default in the project's Git accounts settings, or pick \
                 one with {GIT_ACCOUNT_ENV}=<label or username>.",
                several.len()
            ))
        }
    }
}

fn unknown_account_reason(provider: &str, want: &str, accounts: &[GitAccount]) -> String {
    let enabled = if accounts.is_empty() {
        "none".to_string()
    } else {
        accounts
            .iter()
            .map(GitAccount::display)
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{UNKNOWN_GIT_ACCOUNT}: no {provider} account \"{want}\" is enabled for this project. \
         Enabled: {enabled}. Set {GIT_ACCOUNT_ENV} to one of these labels/usernames, or leave it \
         unset to use the default account."
    )
}

/// Why [`pick_cloud_index`] picked nothing.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CloudPickError<'a> {
    /// The selector names no enabled account.
    Unknown(&'a str),
    /// No selector, no usable default, several enabled accounts.
    Ambiguous,
}

/// Index of the account one call uses: the one `selector` names (`id` exact,
/// else the label `names()[0]`, else any other of `names`; case-insensitive),
/// else `default`, else the only account. `Ok(None)` only when there is no
/// account at all.
pub(super) fn pick_cloud_index<'a, T>(
    provider: &str,
    accounts: &'a [T],
    id: impl Fn(&'a T) -> &'a str,
    names: impl Fn(&'a T) -> Vec<&'a str>,
    default: Option<&str>,
    selector: Option<&'a str>,
) -> Result<Option<usize>, CloudPickError<'a>> {
    if let Some(want) = selector.map(str::trim).filter(|s| !s.is_empty()) {
        return accounts
            .iter()
            .position(|a| id(a) == want)
            .or_else(|| {
                accounts
                    .iter()
                    .position(|a| names(a).first().is_some_and(|n| n.trim().eq_ignore_ascii_case(want)))
            })
            .or_else(|| {
                accounts
                    .iter()
                    .position(|a| names(a).iter().any(|n| n.trim().eq_ignore_ascii_case(want)))
            })
            .map(Some)
            .ok_or(CloudPickError::Unknown(want));
    }
    if let Some(i) = default.and_then(|d| accounts.iter().position(|a| id(a) == d)) {
        return Ok(Some(i));
    }
    match accounts {
        [] => Ok(None),
        [only] => {
            let account = names(only).first().copied().unwrap_or_default();
            tracing::info!(event = "cloud_account_single_fallback", provider, account);
            Ok(Some(0))
        }
        several => {
            tracing::warn!(event = "cloud_account_ambiguous", provider, count = several.len());
            Err(CloudPickError::Ambiguous)
        }
    }
}

/// [`pick_cloud_index`] with its error turned into the deny reason the agent
/// reads: `env` is the selector variable, `display` names an account.
#[allow(clippy::too_many_arguments)]
pub(super) fn pick_cloud<'a, T>(
    provider: &str,
    env: &str,
    accounts: &'a [T],
    id: impl Fn(&'a T) -> &'a str,
    names: impl Fn(&'a T) -> Vec<&'a str>,
    display: impl Fn(&T) -> String,
    default: Option<&str>,
    selector: Option<&'a str>,
) -> Result<Option<usize>, String> {
    let listed = || {
        let all = accounts.iter().map(&display).collect::<Vec<_>>();
        if all.is_empty() { "none".to_string() } else { all.join(", ") }
    };
    pick_cloud_index(provider, accounts, id, names, default, selector).map_err(|e| match e {
        CloudPickError::Unknown(want) => format!(
            "{UNKNOWN_CLOUD_ACCOUNT}: no {provider} account \"{want}\" is enabled for this project. \
             Enabled: {}. Set {env} to one of these labels, or leave it unset to use the \
             default account.",
            listed()
        ),
        CloudPickError::Ambiguous => format!(
            "{CLOUD_ACCOUNT_AMBIGUOUS}: {} {provider} accounts are enabled for this project and none \
             is its default: {}. Set a default in the project's {provider} accounts settings, or pick \
             one with {env}=<label>.",
            accounts.len(),
            listed()
        ),
    })
}

#[cfg(test)]
#[path = "tests_git_pick.rs"]
mod tests;
