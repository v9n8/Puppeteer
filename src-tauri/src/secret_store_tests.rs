//! A store written by an older build keeps reading after a field is dropped from
//! `SecretStore`, and the next whole-store write leaves that field out.

use super::*;

/// The store as `persist` writes it.
fn written(store: &SecretStore) -> serde_json::Value {
    serde_json::from_str(&serde_json::to_string(store).unwrap()).unwrap()
}

#[test]
fn an_old_store_with_chat_tokens_reads_and_drops_them_on_write() {
    let rest = r#""github":{"a1":"ghp_x"},"gitlab":{"g1":"glpat_y"},"google_accounts":{"go1":"refresh"},"auto_backup":"pw""#;
    let current: SecretStore = serde_json::from_str(&format!("{{{rest}}}")).unwrap();
    for channels in [r#"{"telegram_bots":{"1":"1:tok"},"discord_bot":"d-tok"}"#, "null", "{}"] {
        let old: SecretStore = serde_json::from_str(&format!(r#"{{{rest},"channels":{channels}}}"#)).unwrap();
        assert_eq!(old.github["a1"], "ghp_x");
        let json = serde_json::to_string(&old).unwrap();
        for gone in ["channels", "1:tok", "d-tok"] {
            assert!(!json.contains(gone), "{gone} in {json}");
        }
        // Everything else is written back as it was read.
        assert_eq!(written(&old), written(&current), "channels: {channels}");
    }
}
