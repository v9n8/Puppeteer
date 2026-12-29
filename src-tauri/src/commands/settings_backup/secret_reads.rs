//! The secrets a backup seals, read in one blocking task: each read can wait behind a macOS Keychain
//! prompt, and `collect` runs on an async worker (hourly automatic backup, pre-import backup, manual
//! export).

use super::{SecretPayload, ServerSecretEntry};
use crate::secrets;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use std::path::Path;

/// The exported items whose secrets go into the sealed part, gathered by `collect`'s DB loops.
#[derive(Default)]
pub(super) struct SecretIds {
    pub mcp: Vec<String>,
    /// A VPS id and its Puppeteer-managed key file, if it has one.
    pub servers: Vec<(String, Option<String>)>,
    pub github: Vec<String>,
    pub gitlab: Vec<String>,
    pub google_accounts: Vec<String>,
}

/// Every stored secret of `ids`, the Google OAuth client and the secret notes vault. A failed task
/// is an error (logged): a backup asked for its secrets is never written without them.
pub(super) async fn read(ids: SecretIds) -> Result<SecretPayload, String> {
    tokio::task::spawn_blocking(move || read_now(&ids)).await.map_err(|e| {
        tracing::warn!(event = "settings_backup_secret_task_failed", error = %e);
        "Reading the secrets for the backup did not finish".to_string()
    })
}

fn read_now(ids: &SecretIds) -> SecretPayload {
    let mut secret = SecretPayload::default();
    for id in &ids.mcp {
        let s = secrets::get_mcp_secrets(id);
        if !s.env.is_empty() || !s.headers.is_empty() {
            secret.mcp.insert(id.clone(), s);
        }
    }
    for (id, managed_key) in &ids.servers {
        let entry = server_entry(id, managed_key.as_deref());
        if entry.passphrase.is_some() || entry.key_data.is_some() {
            secret.servers.insert(id.clone(), entry);
        }
    }
    for id in &ids.github {
        if let Ok(pat) = secrets::get_account_pat(id) {
            secret.github.insert(id.clone(), pat);
        }
    }
    for id in &ids.gitlab {
        if let Ok(pat) = secrets::get_gitlab_account_pat(id) {
            secret.gitlab.insert(id.clone(), pat);
        }
    }
    for id in &ids.google_accounts {
        if let Some(token) = secrets::get_google_account_token(id) {
            secret.google_accounts.insert(id.clone(), token);
        }
    }
    secret.google_client = secrets::get_google_client();
    secret.secret_vault = secrets::with_vault(false, |v| Ok(v.clone()))
        .ok()
        .filter(|v| v.header.is_some() || !v.old_headers.is_empty());
    secret
}

/// The SSH passphrase of VPS `id` and, for a Puppeteer-managed key, the key file itself.
fn server_entry(id: &str, managed_key: Option<&str>) -> ServerSecretEntry {
    let mut entry = ServerSecretEntry {
        passphrase: secrets::get_server_secret(id).passphrase,
        ..Default::default()
    };
    if let Some(path) = managed_key {
        if let Ok(data) = std::fs::read(path) {
            // Strip the "<uuid>-" prefix Puppeteer adds when it copies a key in.
            let file = Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned());
            entry.key_file_name =
                file.map(|f| f.get(37..).filter(|s| !s.is_empty()).unwrap_or(f.as_str()).to_string());
            entry.key_data = Some(B64.encode(data));
        }
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Sync tests with their own runtime, so no Keychain call sits in an async body of this file.
    fn read_blocking(ids: SecretIds) -> SecretPayload {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(read(ids)).unwrap()
    }

    #[test]
    fn read_returns_the_stored_secrets_of_the_given_ids() {
        // Fresh ids: the secret store is shared by the test binary.
        let fresh = || uuid::Uuid::new_v4().to_string();
        let (gh, gh_none, mcp, vps) = (fresh(), fresh(), fresh(), fresh());
        secrets::set_account_pat(&gh, "ghp_backup_test").unwrap();
        let env = HashMap::from([("API_KEY".to_string(), "test-value".to_string())]);
        secrets::set_mcp_secrets(&mcp, &env, &HashMap::new()).unwrap();
        secrets::set_server_secret(&vps, "vps-pass").unwrap();
        let ids = SecretIds {
            mcp: vec![mcp.clone()],
            servers: vec![(vps.clone(), None)],
            github: vec![gh.clone(), gh_none.clone()],
            ..SecretIds::default()
        };
        let secret = read_blocking(ids);
        secrets::delete_account_pat(&gh).unwrap();
        secrets::delete_mcp_secrets(&mcp).unwrap();
        secrets::delete_server_secret(&vps).unwrap();
        assert_eq!(secret.github.get(&gh).map(String::as_str), Some("ghp_backup_test"));
        assert!(!secret.github.contains_key(&gh_none), "nothing stored, nothing exported");
        assert_eq!(secret.mcp[&mcp].env["API_KEY"], "test-value");
        assert_eq!(secret.servers[&vps].passphrase.as_deref(), Some("vps-pass"));
        assert!(secret.servers[&vps].key_data.is_none(), "no managed key");
    }

    #[test]
    fn a_managed_key_file_comes_back_without_its_uuid_prefix() {
        let dir = std::env::temp_dir().join(format!("pp-backup-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}-vps_login_key", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"key bytes").unwrap();
        let vps = uuid::Uuid::new_v4().to_string();
        let ids = SecretIds { servers: vec![(vps.clone(), Some(path.to_string_lossy().into_owned()))], ..SecretIds::default() };
        let secret = read_blocking(ids);
        std::fs::remove_dir_all(&dir).unwrap();
        let entry = &secret.servers[&vps];
        assert_eq!(entry.key_file_name.as_deref(), Some("vps_login_key"));
        assert_eq!(entry.key_data.as_deref(), Some(B64.encode(b"key bytes").as_str()));
        assert!(entry.passphrase.is_none());
    }
}
