//! Tells every window that one kind of account list changed, so a list loaded
//! elsewhere (the main window while Settings has its own window) re-reads it.
//! Emitted from the write commands themselves, not the UI, so a change made by
//! a remote Controller refreshes the desktop windows too. `src/lib/accountsSync.ts`
//! listens.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub const CHANGED_EVENT: &str = "accounts:changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    Github,
    Gitlab,
    Aws,
    Azure,
    Google,
    Claude,
    Codex,
}

#[derive(Debug, Clone, Serialize)]
struct Changed {
    kind: AccountKind,
}

/// Best effort: the write already succeeded, a missed event only delays a list.
pub fn emit_changed(app: &AppHandle, kind: AccountKind) {
    let _ = app.emit(CHANGED_EVENT, Changed { kind });
    crate::config_health::request_scan(app, "accounts_changed");
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn payload_names_the_kind_as_the_ui_expects() {
        let json = serde_json::to_value(Changed { kind: AccountKind::Github }).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "github" }));
        let json = serde_json::to_value(Changed { kind: AccountKind::Codex }).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "codex" }));
    }

    /// The source of `fn name(` in `src`, up to its closing brace at column 0.
    pub(crate) fn fn_body<'a>(src: &'a str, name: &str) -> &'a str {
        let start = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("fn {name} not found"));
        let rest = &src[start..];
        &rest[..rest.find("\n}\n").unwrap_or_else(|| panic!("end of fn {name} not found"))]
    }

    #[test]
    fn every_account_write_command_emits_its_own_kind() {
        let files = [
            ("Github", include_str!("github_accounts.rs"), &["create_github_account", "update_github_account", "delete_github_account"][..]),
            ("Gitlab", include_str!("gitlab_accounts.rs"), &["create_gitlab_account", "update_gitlab_account", "delete_gitlab_account"]),
            ("Aws", include_str!("aws_accounts.rs"), &["create_aws_account", "update_aws_account", "delete_aws_account"]),
            ("Azure", include_str!("azure_accounts.rs"), &["create_azure_account", "update_azure_account", "delete_azure_account", "azure_login"]),
            (
                "Google",
                include_str!("google.rs"),
                &["add_google_account", "reauth_google_account", "delete_google_account", "rename_google_account", "set_default_google_account", "google_forget_client"],
            ),
            (
                "Claude",
                include_str!("claude_accounts.rs"),
                &["create_claude_account", "rename_claude_account", "delete_claude_account", "set_default_claude_account", "login_claude_account"],
            ),
            // The auto-balancer's swaps, one kind per engine (AU-25).
            ("Claude", include_str!("account_balance.rs"), &["evaluate_and_maybe_swap"]),
            ("Codex", include_str!("account_balance.rs"), &["evaluate_and_maybe_swap", "codex_start_account"]),
            (
                "Codex",
                include_str!("codex_accounts.rs"),
                &["create_codex_account", "rename_codex_account", "delete_codex_account", "set_default_codex_account", "login_codex_account"],
            ),
        ];
        for (kind, src, fns) in files {
            let src = src.replace("\r\n", "\n");
            for name in fns {
                let body = fn_body(&src, name);
                assert!(body.contains("emit_changed(") && body.contains(&format!(", AccountKind::{kind});")), "{name} must emit {kind}");
            }
        }
    }
}
