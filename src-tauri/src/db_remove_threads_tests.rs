//! Migration 0085: the Threads module's tables, the projects' Slack DM column and the
//! Threads settings are dropped; projects and every other setting stay as they were.

use crate::db::test_support::db_before;
use crate::db::Db;

const TABLES: [&str; 12] = [
    "slack_thread_runs",
    "slack_messages",
    "slack_files",
    "slack_threads",
    "slack_users",
    "slack_channels",
    "slack_legacy_orphans",
    "slack_identities",
    "telegram_bot_messages",
    "telegram_bot_chats",
    "telegram_bots",
    "discord_bots",
];

/// Settings keys that must outlive the migration: near misses of the deleted keys (the
/// `IN` list is exact, the GLOB literal and case-sensitive) and the `integrations` module.
const SURVIVORS: [(&str, &str); 10] = [
    ("Threads.translate_default.slack", "vi"),
    ("feature.integrations", "false"),
    ("feature.integrations.google", "true"),
    ("feature.integrations.slack.x", "true"),
    ("slack_dm_read_x", "true"),
    ("theme", "dark"),
    ("threads.translate_defaults", "vi"),
    ("threadsXtranslate_default.slack", "vi"),
    ("threads_translate_default.slack", "vi"),
    ("translate_target_lang", "vi"),
];

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

/// The Threads tables still in the schema (their indexes go with them).
async fn threads_objects(db: &Db) -> Vec<String> {
    let names = TABLES.map(|t| format!("'{t}'")).join(", ");
    sqlx::query_scalar(&format!("SELECT name FROM sqlite_master WHERE tbl_name IN ({names}) ORDER BY name"))
        .fetch_all(db)
        .await
        .unwrap()
}

async fn has_dm_column(db: &Db) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM pragma_table_info('projects') WHERE name = 'slack_dm_read'")
        .fetch_one(db)
        .await
        .unwrap()
        == 1
}

#[tokio::test]
async fn threads_tables_column_and_settings_are_dropped_and_the_rest_stays() {
    let db = db_before("0085").await;
    // Children reference their parents with the checks on, so the drop order is exercised.
    let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys").fetch_one(&db).await.unwrap();
    assert_eq!(fk, 1);
    exec(
        &db,
        "INSERT INTO projects (id, name, path, created_at, color, slack_dm_read) VALUES \
         ('p1', 'shop', '/w/shop', 'c', 'red', 1), ('p2', 'docs', '/w/docs', 'c', NULL, 0)",
    )
    .await;
    for sql in [
        "INSERT INTO slack_threads (id, project_id, created_at, updated_at, channel_id, thread_ts) \
         VALUES ('t1', 'p1', 'c', 'c', 'C1', '1.0')",
        "INSERT INTO slack_messages (thread_id, ts, seq, src_hash) VALUES ('t1', '1.0', 0, 'h')",
        "INSERT INTO slack_files (id, thread_id, name, created_at) VALUES ('f1', 't1', 'a.png', 'c')",
        "INSERT INTO slack_thread_runs (thread_id, run_id, project_id, source, linked_at) \
         VALUES ('t1', 'r1', 'p1', 'manual', 'c')",
        "INSERT INTO slack_users (team_id, user_id, fetched_at) VALUES ('T1', 'U1', 'c')",
        "INSERT INTO slack_channels (team_id, channel_id, fetched_at) VALUES ('T1', 'C1', 'c')",
        "INSERT INTO slack_legacy_orphans (id) VALUES ('o1')",
        "INSERT INTO slack_identities (team_id, user_id, fetched_at) VALUES ('T1', 'U1', 'c')",
        "INSERT INTO telegram_bots (id, username, added_at) VALUES ('b1', 'bot', 'c')",
        "INSERT INTO telegram_bot_chats (bot_id, chat_id, peer) VALUES ('b1', -100, '100')",
        "INSERT INTO telegram_bot_messages (bot_id, chat_id, message_id, date, received_at) \
         VALUES ('b1', -100, 1, 0, 'c')",
        "INSERT INTO discord_bots (id, name, added_at) VALUES ('d1', 'disc', 'c')",
    ] {
        exec(&db, sql).await;
    }
    for table in TABLES {
        let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(&db).await.unwrap();
        assert_eq!(n, 1, "{table} has a row before");
    }
    for key in [
        "feature.integrations.slack",
        "feature.integrations.telegram",
        "feature.integrations.discord",
        "slack_dm_read",
        "threads.translate_default.slack",
        "threads.translate_default.telegram",
    ] {
        exec(&db, &format!("INSERT OR REPLACE INTO settings (key, value) VALUES ('{key}', 'true')")).await;
    }
    for (key, value) in SURVIVORS {
        exec(&db, &format!("INSERT OR REPLACE INTO settings (key, value) VALUES ('{key}', '{value}')")).await;
    }
    let settings_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings").fetch_one(&db).await.unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert_eq!(threads_objects(&db).await, Vec::<String>::new());
    assert!(!has_dm_column(&db).await);
    let projects: Vec<(String, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, name, path, color FROM projects ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(
        projects,
        [
            ("p1".into(), "shop".into(), "/w/shop".into(), Some("red".into())),
            ("p2".into(), "docs".into(), "/w/docs".into(), None),
        ]
    );
    let names = SURVIVORS.map(|(k, _)| format!("'{k}'")).join(", ");
    let kept: Vec<(String, String)> =
        sqlx::query_as(&format!("SELECT key, value FROM settings WHERE key IN ({names}) ORDER BY key"))
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(kept, SURVIVORS.map(|(k, v)| (k.to_string(), v.to_string())));
    let settings_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings").fetch_one(&db).await.unwrap();
    assert_eq!(settings_before - settings_after, 6, "only the six Threads rows go");
}

#[tokio::test]
async fn empty_threads_tables_are_dropped_too() {
    let db = db_before("0085").await;
    exec(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'shop', '/w/shop', 'c')").await;
    assert!(threads_objects(&db).await.len() > TABLES.len(), "tables and their indexes exist before");
    assert!(has_dm_column(&db).await);

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    assert_eq!(threads_objects(&db).await, Vec::<String>::new());
    assert!(!has_dm_column(&db).await);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects").fetch_one(&db).await.unwrap();
    assert_eq!(n, 1);
}
