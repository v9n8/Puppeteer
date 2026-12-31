//! A store written by an older build keeps reading after a field is dropped from
//! `SecretStore`, and the next whole-store write leaves that field out. Also what the in-memory
//! cache answers for MCP secrets.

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

/// The MCP editor reads secrets from the cache only: before the first load, and for the empty
/// stand-in of an unreadable store, it must answer "unknown", not "every key is blank".
#[test]
fn the_cache_answers_mcp_secrets_only_for_a_loaded_readable_store() {
    let mut loaded = SecretStore::default();
    let env = HashMap::from([("API_KEY".to_string(), "test-value".to_string())]);
    loaded.mcp.insert("s1".into(), McpSecrets { env, headers: HashMap::new() });
    let stand_in = SecretStore { unreadable: Some("denied".into()), ..Default::default() };

    assert!(mcp_in_cache(None, "s1").is_none());
    assert!(mcp_in_cache(Some(&stand_in), "s1").is_none());
    assert_eq!(mcp_in_cache(Some(&loaded), "s1").expect("loaded").env["API_KEY"], "test-value");
    assert!(mcp_in_cache(Some(&loaded), "s2").expect("loaded").env.is_empty());
}
