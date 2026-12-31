//! A backup written before the Threads module was removed still imports: its threads, chat
//! caches, chat bots, sealed bot tokens, Threads settings and Slack DM opt-ins are ignored.

use super::tests::test_db;
use super::*;
use serde_json::json;

/// Sections and fields of the old format that nothing reads or writes any more.
const GONE: [&str; 6] = ["slack_threads", "slack_users", "slack_channels", "bots", "slack_dm_opt_in", "slack_dm_read"];

/// The old backup file, written to a temp folder; returns its path.
fn old_backup_file() -> PathBuf {
    let at = "2026-12-01T00:00:00Z";
    let old = json!({
        "format": FORMAT, "version": VERSION, "exported_at": at,
        "settings": {
            "feature.integrations.slack": "true",
            "feature.integrations.telegram": "true",
            "feature.integrations.discord": "true",
            "slack_dm_read": "true",
            "threads.translate_default.slack": "false",
            "theme": "dark",
        },
        "slack_threads": [{ "id": "t1", "title": "T", "position": 0, "created_at": at, "updated_at": at,
            "channel_id": "C1", "thread_ts": "1.0", "messages": [], "files": [] }],
        "slack_users": [{ "team_id": "T1", "user_id": "U1", "is_bot": false }],
        "slack_channels": [{ "team_id": "T1", "channel_id": "C1", "name": "general" }],
        "bots": {
            "telegramBots": [{ "id": "1", "username": "bot", "chats": [{ "chatId": -100, "peer": "100", "state": "watched" }] }],
            "discordBot": { "id": "d1", "name": "disc" },
        },
        "projects": [
            { "id": "a", "name": "shop", "path": "/w/shop", "default_engine": "claude", "created_at": at,
                "slack_dm_opt_in": true },
            // Older still: the field before the opt-in.
            { "id": "b", "name": "docs", "path": "/w/docs", "default_engine": "claude", "created_at": at,
                "slack_dm_read": true },
        ],
    });
    let dir = std::env::temp_dir().join(format!("puppeteer-old-threads-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.puppeteer-backup");
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    path
}

fn assert_no_gone_key(json: &str) {
    for gone in GONE {
        assert!(!json.contains(&format!("\"{gone}\"")), "{gone} in {json}");
    }
}

#[tokio::test]
async fn an_old_backup_with_threads_and_bots_imports_without_them() {
    let path = old_backup_file();
    let mut bundle = read_bundle(&path.to_string_lossy()).unwrap();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let counts = bundle.info().counts;
    assert!(!counts.contains_key("slackThreads") && !counts.contains_key("channelBots"), "{counts:?}");
    assert_eq!(counts["projects"], 2);

    let db = test_db().await;
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c'), ('p2', 'docs', '/w/docs', 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    let mut report = ImportReport::default();
    import_settings(&db, &bundle, &mut report).await;
    let written: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM settings WHERE key IN ('feature.integrations.slack', 'feature.integrations.telegram', \
         'feature.integrations.discord', 'slack_dm_read', 'threads.translate_default.slack', 'theme') ORDER BY key",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(written, ["theme"]);
    for (entry, id) in bundle.projects.iter().zip(["p1", "p2"]) {
        let (_, local, _) = import_project(&db, entry, false).await.unwrap();
        assert_eq!(local, id);
    }

    // Exported again, nothing of it comes back.
    bundle.settings.clear();
    assert_no_gone_key(&serde_json::to_string(&bundle).unwrap());
    assert_no_gone_key(&serde_json::to_string(&collect_settings(&db).await.unwrap()).unwrap());
    assert_no_gone_key(&serde_json::to_string(&collect_projects(&db).await.unwrap()).unwrap());
}

#[test]
fn a_sealed_payload_with_bot_tokens_still_opens() {
    // Sealed as `seal` does, from the old payload's JSON (the struct has no `bots` any more),
    // with cheap KDF parameters the file may carry.
    let plain = serde_json::to_vec(&json!({
        "github": { "a1": "ghp_x" },
        "bots": { "telegramBots": { "1": "1:tok" }, "discordBot": "d-tok" },
    }))
    .unwrap();
    let (opslimit, memlimit) = (1, 8 * 1024 * 1024);
    let salt = [7u8; SALT_LEN];
    let nonce: Nonce = [9u8; NONCE_LEN];
    let key = derive_key("old-password", &salt, opslimit, memlimit).unwrap();
    let mut cipher = vec![0u8; plain.len() + TAG_LEN];
    crypto_aead_xchacha20poly1305_ietf_encrypt(&mut cipher, &plain, Some(AAD), &nonce, &key).unwrap();
    let sealed = SealedSecrets {
        kdf: KDF_NAME.to_string(),
        opslimit,
        memlimit,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
        ciphertext: B64.encode(cipher),
    };
    let opened = open_sealed(&sealed, "old-password").unwrap();
    assert_eq!(opened.github["a1"], "ghp_x");
    let again = serde_json::to_string(&opened).unwrap();
    for gone in ["bots", "1:tok", "d-tok"] {
        assert!(!again.contains(gone), "{gone} in {again}");
    }
}
