use super::*;
use crate::github_mentions::logic::tests::row;
use crate::github_mentions::types::MuteScope;

pub(crate) async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

pub(crate) async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn stored(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

fn entry(i: usize, label: &str) -> MuteEntry {
    MuteEntry { scope: MuteScope::Repo, key: format!("repo:o/r{i}"), label: label.into(), at: format!("{i:06}") }
}

#[tokio::test]
async fn muted_keeps_500_entries_and_64_kb_dropping_the_oldest() {
    let (kept, json) = capped((0..600).map(|i| entry(i, "x")).collect(), MAX_MUTED);
    assert_eq!(kept.len(), 500);
    assert_eq!(kept[0].key, "repo:o/r100");
    assert!(json.len() <= MAX_BYTES);

    // 500 entries with 200-character labels pass 64 KB: the oldest go first.
    let (kept, json) = capped((0..500).map(|i| entry(i, &"é".repeat(200))).collect(), MAX_MUTED);
    assert!(json.len() <= MAX_BYTES, "{}", json.len());
    assert!(kept.len() < 500);
    assert_eq!(kept.last().unwrap().key, "repo:o/r499");

    // Through the store: the 501st mute drops the first.
    let db = db().await;
    for i in 0..501 {
        mute(&db, entry(i, "x")).await.unwrap();
    }
    let list = muted(&db).await;
    assert_eq!(list.len(), 500);
    assert_eq!((list[0].key.as_str(), list[499].key.as_str()), ("repo:o/r1", "repo:o/r500"));
}

#[tokio::test]
async fn an_unreadable_value_reads_as_empty() {
    let db = db().await;
    for key in [MUTED_KEY, RUNS_KEY, OPENED_KEY] {
        crate::commands::settings::set_setting(&db, key, "{not json").await.unwrap();
    }
    assert!(muted(&db).await.is_empty());
    let mut rows = vec![row("A", "acme", "web", 1)];
    assert!(decorate(&db, &mut rows).await.unwrap().is_empty());
    assert!(!rows[0].muted && !rows[0].opened && rows[0].run_id.is_none());
    // A write starts a fresh list.
    mute(&db, entry(1, "acme/web")).await.unwrap();
    assert_eq!(muted(&db).await.len(), 1);
}

#[tokio::test]
async fn a_deleted_or_trashed_run_unlinks_the_row() {
    let db = db().await;
    exec(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', '/p', 'c')").await;
    exec(
        &db,
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES \
         ('live', 'p', 'analyze_issue', 'fetched', 'claude', 'c'), \
         ('trashed', 'p', 'analyze_issue', 'fetched', 'claude', 'c')",
    )
    .await;
    exec(&db, "UPDATE runs SET deleted_at = 'd' WHERE id = 'trashed'").await;
    let mut rows = vec![row("A", "acme", "web", 1), row("A", "acme", "web", 2), row("A", "acme", "web", 3)];
    link_run(&db, &rows[0].key, "live").await.unwrap();
    link_run(&db, &rows[1].key, "trashed").await.unwrap();
    link_run(&db, &rows[2].key, "gone").await.unwrap();

    decorate(&db, &mut rows).await.unwrap();
    assert_eq!((rows[0].run_id.as_deref(), rows[0].run_project_id.as_deref()), (Some("live"), Some("p")));
    assert_eq!((rows[1].run_id.as_deref(), rows[2].run_id.as_deref()), (None, None));
    let links = stored(&db, RUNS_KEY).await.unwrap();
    assert!(links.contains("live") && !links.contains("trashed") && !links.contains("gone"), "{links}");
}

#[tokio::test]
async fn a_newer_mention_on_an_opened_row_counts_again() {
    let db = db().await;
    let mut rows = vec![row("A", "acme", "web", 1), row("B", "acme", "web", 1)];
    mark_opened(&db, &rows[0].key, "c1").await.unwrap();
    decorate(&db, &mut rows).await.unwrap();
    // Opened per account: B's row is still new.
    assert!(rows[0].opened && !rows[1].opened);
    rows[0].marker = "c2".into();
    decorate(&db, &mut rows).await.unwrap();
    assert!(!rows[0].opened);
}

#[tokio::test]
async fn mute_flags_rows_and_unmute_clears_them() {
    let db = db().await;
    let mut rows = vec![row("A", "acme", "web", 1), row("A", "acme", "api", 2)];
    mute(&db, MuteEntry { scope: MuteScope::Thread, key: "issue:acme/web#1".into(), label: "l".into(), at: "t".into() })
        .await
        .unwrap();
    let list = decorate(&db, &mut rows).await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(rows[0].muted && !rows[1].muted);
    unmute(&db, "ISSUE:acme/web#1").await.unwrap();
    assert!(decorate(&db, &mut rows).await.unwrap().is_empty());
    assert!(!rows[0].muted);
}

#[test]
fn row_key_hashes_are_stable_and_short() {
    assert_eq!(hash(""), "cbf29ce484222325");
    assert_eq!(hash("a"), "af63dc4c8601ec8c");
    assert_ne!(hash("A|issue:acme/web#1"), hash("B|issue:acme/web#1"));
}

#[tokio::test]
async fn concurrent_writes_keep_every_entry() {
    let db = db().await;
    let keys: Vec<String> = (0..8).map(|i| format!("A|issue:acme/web#{i}")).collect();
    let marks = futures_util::future::join_all(keys.iter().map(|k| mark_opened(&db, k, "c1"))).await;
    assert!(marks.iter().all(Result::is_ok));
    let opened: Vec<(String, String)> = load(&db, OPENED_KEY).await;
    assert_eq!(opened.len(), 8, "a write read the list before another saved it");
    let mutes = futures_util::future::join_all((0..4).map(|i| {
        let entry = MuteEntry { scope: MuteScope::Repo, key: format!("repo:acme/r{i}"), label: String::new(), at: String::new() };
        mute(&db, entry)
    }))
    .await;
    assert!(mutes.iter().all(Result::is_ok));
    assert_eq!(muted(&db).await.len(), 4);
}
