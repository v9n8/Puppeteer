//! Pure pre-flight checks of a push or PR: the account the dialog showed must
//! fit the remote before any network call, or the action is refused. Never
//! another account, never the user's global credentials.

use super::remote::{Provider, Remote};
use crate::runs::broker::proxy::account_authority;
use crate::runs::broker::token::GitAccount;

/// An HTTPS remote the proxy can push to: no password in the URL, a GitHub
/// or GitLab host.
pub fn https_preflight(r: &Remote, provider: Provider) -> Result<(), String> {
    if r.has_password {
        return Err("The remote URL holds a password: remove the credential from the remote URL first.".into());
    }
    if provider == Provider::Other {
        return Err(format!("No GitHub or GitLab account can push to {}.", r.host));
    }
    Ok(())
}

/// The account the dialog showed, among the project's enabled ones: of the
/// remote's provider, with a stored token (`has_token`).
pub fn pick_chosen(
    accounts: Vec<GitAccount>,
    provider: Provider,
    account_id: &str,
    has_token: impl Fn(&GitAccount) -> bool,
) -> Result<GitAccount, String> {
    if account_id.is_empty() {
        return Err("Choose the account to use first.".into());
    }
    let acct = accounts
        .into_iter()
        .find(|a| a.id == account_id && a.provider == provider.as_str())
        .ok_or_else(|| "This account is not enabled for the project, or not for this remote's host.".to_string())?;
    if !has_token(&acct) {
        return Err("No token is stored for this account. Re-enter it in Settings.".into());
    }
    Ok(acct)
}

/// The chosen account fits the HTTPS remote: its token is for the remote's
/// `host[:port]`, and a user named in the URL is that account's. The URL user
/// is never echoed: it may be a token.
pub fn account_preflight(r: &Remote, acct: &GitAccount) -> Result<(), String> {
    if account_authority(&acct.host).as_deref() != Some(r.authority.as_str()) {
        return Err(format!("The account {} is not for {}.", acct.display(), r.authority));
    }
    if let Some(user) = &r.user {
        if !acct.username.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(user)) {
            return Err("The remote URL names a different user than this account: choose that account or remove the user from the URL.".into());
        }
    }
    Ok(())
}
