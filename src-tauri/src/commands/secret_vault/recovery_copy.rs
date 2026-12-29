//! Copy the recovery key shown after setup or a password change, cleared from the
//! clipboard like a note copy. Apart from `secret_vault.rs` to keep that file small.

use super::{blocking, local_only, unlocked, FEATURE};
use crate::db::Db;
use crate::secret_vault as vault;
use tauri::{State, Webview};

/// Longest text taken as a recovery key: one is 71 characters (`secret_vault::format_recovery`).
const RECOVERY_COPY_MAX: usize = 128;

/// The recovery key to copy, trimmed. Refused when empty, too long or not hex digits and
/// dashes, so the command copies a recovery key and nothing else.
fn recovery_to_copy(text: &str) -> Result<&str, String> {
    let text = text.trim();
    let shaped = text.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    if text.is_empty() || text.len() > RECOVERY_COPY_MAX || !shaped {
        return Err(vault::E_WRONG_RECOVERY.into());
    }
    Ok(text)
}

/// Put `text` on the clipboard and clear it after `CLIPBOARD_CLEAR` unless something
/// else was copied meanwhile (a lock clears it at once). Returns the delay in seconds.
pub(super) fn copy_then_clear(text: &str) -> Result<u64, String> {
    let count = vault::clipboard_put(text)?;
    vault::clipboard_remember(count);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(vault::CLIPBOARD_CLEAR).await;
        vault::clipboard_clear_if(count);
    });
    Ok(vault::CLIPBOARD_CLEAR.as_secs())
}

/// The key is already in the webview (`secret_vault_setup` returned it); only an open
/// vault copies it, and it is never logged nor put in an error.
#[tauri::command]
pub async fn secret_vault_copy_recovery(webview: Webview, db: State<'_, Db>, recovery_key: String) -> Result<u64, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    // The vault check reads the Keychain: off the async workers.
    blocking(|| unlocked(false, |_, _| Ok(()))).await?;
    let recovery_key = zeroize::Zeroizing::new(recovery_key);
    copy_then_clear(recovery_to_copy(&recovery_key)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovery_key_to_copy_is_checked() {
        let key = ["0123ABCD"; 8].join("-");
        assert_eq!(recovery_to_copy(&format!("  {key}\n")), Ok(key.as_str()));
        let longest = "a".repeat(RECOVERY_COPY_MAX);
        assert_eq!(recovery_to_copy(&longest), Ok(longest.as_str()));
        let too_long = "a".repeat(RECOVERY_COPY_MAX + 1);
        for bad in ["", "   ", too_long.as_str(), "ABCD EF01", "<b>x</b>", "0123-xyz"] {
            assert_eq!(recovery_to_copy(bad), Err(vault::E_WRONG_RECOVERY.to_string()), "{bad:?}");
        }
    }

    #[test]
    fn copying_the_recovery_key_needs_an_open_vault() {
        let src = include_str!("recovery_copy.rs").replace("\r\n", "\n");
        let start = src.find("pub async fn secret_vault_copy_recovery(").expect("command");
        let body = &src[start..start + src[start..].find("\n}\n").expect("end of command")];
        let steps = [
            "local_only(&webview)?;",
            "features::require(db.inner(), FEATURE)",
            "blocking(|| unlocked(false,",
            // The key is checked before anything reaches the clipboard.
            "copy_then_clear(recovery_to_copy(&recovery_key)?)",
        ];
        let at: Vec<usize> = steps.iter().map(|s| body.find(s).unwrap_or_else(|| panic!("{s} missing: {body}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "order: {body}");
        for leak in ["tracing::", "println!", "eprintln!", "format!"] {
            assert!(!body.contains(leak), "{leak} in {body}");
        }
    }
}
