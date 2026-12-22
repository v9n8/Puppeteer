//! Migration 0065 (DV-91): `slack_threads.source` / `translate` on a database
//! that already holds threads, and `slack_identities` keyed by (team, user).

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;

const MIGRATION: &str = "0065";

/// Run the migrations named before `upto` (all when `None`) from a copy of the folder.
async fn migrate(pool: &super::Db, upto: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if upto.is_none_or(|u| name.as_str() < u) {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(pool)
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A database right before the migration with 50 threads (3 messages each)
/// and two identities, then migrated to the end.
async fn upgraded() -> super::Db {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    migrate(&pool, Some(MIGRATION)).await;
    for i in 0..50 {
        let id = format!("t{i:02}");
        sqlx::query(
            "INSERT INTO slack_threads (id, title, created_at, updated_at, channel_id, thread_ts) \
             VALUES (?, ?, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', 'C1', ?)",
        )
        .bind(&id)
        .bind(format!("Thread {i}"))
        .bind(format!("1789877283.{i:06}"))
        .execute(&pool)
        .await
        .unwrap();
        for seq in 0..3 {
            sqlx::query(
                "INSERT INTO slack_messages (thread_id, ts, seq, text_raw, text_vi, src_hash, \
                 translate_status) VALUES (?, ?, ?, ?, ?, 'h', 'done')",
            )
            .bind(&id)
            .bind(format!("1789877283.{i:03}{seq:03}"))
            .bind(seq)
            .bind(format!("raw {i} {seq}"))
            .bind(format!("vi {i} {seq}"))
            .execute(&pool)
            .await
            .unwrap();
        }
    }
    for (team, user) in [("T1", "U1"), ("T2", "U2")] {
        sqlx::query(
            "INSERT INTO slack_identities (team_id, user_id, fetched_at) VALUES (?, ?, '2026-12-01')",
        )
        .bind(team)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    }
    migrate(&pool, None).await;
    pool
}

type Snapshot = (
    Vec<(String, String, i64)>,
    Vec<(String, String, String, String)>,
    Vec<(String, String)>,
);

async fn snapshot(db: &super::Db) -> Snapshot {
    let threads = sqlx::query_as("SELECT id, source, translate FROM slack_threads ORDER BY id")
        .fetch_all(db)
        .await
        .unwrap();
    let messages = sqlx::query_as(
        "SELECT thread_id, ts, text_raw, text_vi FROM slack_messages ORDER BY thread_id, ts",
    )
    .fetch_all(db)
    .await
    .unwrap();
    let identities =
        sqlx::query_as("SELECT team_id, user_id FROM slack_identities ORDER BY team_id, user_id")
            .fetch_all(db)
            .await
            .unwrap();
    (threads, messages, identities)
}

#[tokio::test]
async fn existing_threads_become_translated_slack_threads_with_their_messages() {
    let db = upgraded().await;
    let (threads, messages, identities) = snapshot(&db).await;
    assert_eq!(threads.len(), 50);
    assert!(threads
        .iter()
        .all(|(_, source, translate)| source == "slack" && *translate == 1));
    assert_eq!(messages.len(), 150);
    assert!(messages
        .iter()
        .any(|(t, _, raw, vi)| t == "t07" && raw == "raw 7 2" && vi == "vi 7 2"));
    assert_eq!(
        identities,
        vec![("T1".into(), "U1".into()), ("T2".into(), "U2".into())]
    );
}

#[tokio::test]
async fn one_team_can_hold_two_identities_and_the_upsert_keys_on_both() {
    let db = upgraded().await;
    let auth = |user: &str| crate::slack_threads::api::AuthInfo {
        team_id: "T1".into(),
        team: "Team".into(),
        user_id: user.into(),
        host: "malme.slack.com".into(),
        scopes: None,
    };
    crate::slack_threads::store::upsert_identity(&db, &auth("U9"))
        .await
        .unwrap();
    crate::slack_threads::store::upsert_identity(&db, &auth("U1"))
        .await
        .unwrap();
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM slack_identities WHERE team_id = 'T1' ORDER BY user_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(users, vec!["U1", "U9"]);
}

#[tokio::test]
async fn running_the_migrator_again_changes_nothing_and_keeps_the_thread_key() {
    let db = upgraded().await;
    let before = snapshot(&db).await;
    migrate(&db, None).await;
    assert_eq!(snapshot(&db).await, before);

    let indexes: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_index_list('slack_threads')")
            .fetch_all(&db)
            .await
            .unwrap();
    assert!(
        indexes.iter().any(|n| n == "idx_slack_threads_key"),
        "{indexes:?}"
    );
    assert!(
        indexes.iter().any(|n| n == "idx_slack_threads_source"),
        "{indexes:?}"
    );
    let dup = sqlx::query(
        "INSERT INTO slack_threads (id, created_at, updated_at, channel_id, thread_ts) \
         VALUES ('dup', 'x', 'x', 'C1', '1789877283.000007')",
    )
    .execute(&db)
    .await;
    assert!(
        dup.is_err(),
        "the (channel_id, thread_ts) key is still unique"
    );
}
