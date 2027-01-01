//! The known ids of a managed account outlive its catalog entry: a sign-out or reconcile
//! drops the entry, `get_model_caches` still returns the last scan's ids apart, and no
//! backend reader offers them. Scans and sign-in checks are replaced as in `catalog_tests`.

use super::tests::{add_account, memory_db, set};
use super::*;

const A: &[&str] = &["claude-a-only", "claude-shared"];
const B: &[&str] = &["claude-shared", "claude-b1"];

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn found(values: &[&str]) -> Result<Discovery, String> {
    Ok(Discovery {
        models: values
            .iter()
            .map(|id| ModelOption { value: id.to_string(), label: id.to_string(), description: None, effort_levels: vec![], context_window: None })
            .collect(),
        reported_default: None,
        aliases: Default::default(),
    })
}

/// What a reconcile reserves when every ready source is signed in (`force`: a manual scan).
async fn reserve_jobs(db: &Db, engine: &'static str, force: Option<&str>) -> Vec<Job> {
    let _guard = LOCK.lock().await;
    let (_, sources) = profiles(db, engine).await.unwrap();
    reserve(db, engine, sources, &[], force).await.unwrap().0
}

/// Scan each source of `engine` with its own ids; every reserved source must be listed.
async fn scan_each(db: &Db, engine: &'static str, scans: &[(&str, &[&str])]) {
    for (source, lifetime, _flight) in reserve_jobs(db, engine, None).await {
        let (_, values) = scans.iter().find(|(id, _)| *id == source.id).expect("a scan for every source");
        complete(db, &source, &lifetime, found(values)).await.unwrap();
    }
}

/// What `signed_out::mark` and `validate_claude_account` (not logged in) do to an account.
async fn sign_out(db: &Db, engine: &str, id: &str) {
    let sql = if engine == "codex" {
        "UPDATE codex_accounts SET status = 'needs_login' WHERE id = ?"
    } else {
        "UPDATE claude_accounts SET status = 'needs_login' WHERE id = ?"
    };
    sqlx::query(sql).bind(id).execute(db).await.unwrap();
    invalidate(db, engine, id).await.unwrap();
}

/// What a reconcile pass writes to storage when every ready source is signed in: the
/// backfill, then the reservation (the jobs it would start are dropped).
async fn reconcile_storage(db: &Db, engine: &'static str) {
    let _guard = LOCK.lock().await;
    let (_, sources) = profiles(db, engine).await.unwrap();
    backfill_known(db, engine, &sources).await.unwrap();
    reserve(db, engine, sources, &[], None).await.unwrap();
}

async fn stored(db: &Db, engine: &str) -> Option<HashMap<String, Vec<String>>> {
    let raw = read_setting(db, &format!("{engine}_models_known_by_account")).await.unwrap()?;
    Some(serde_json::from_str(&raw).unwrap())
}

async fn delete_row(db: &Db, engine: &str, id: &str) {
    let sql = if engine == "codex" { "DELETE FROM codex_accounts WHERE id = ?" } else { "DELETE FROM claude_accounts WHERE id = ?" };
    sqlx::query(sql).bind(id).execute(db).await.unwrap();
}

/// Claude A (default) and B, both scanned.
async fn two_scanned() -> Db {
    let db = memory_db().await;
    add_account(&db, "claude", "A", true).await;
    add_account(&db, "claude", "B", false).await;
    scan_each(&db, "claude", &[("A", A), ("B", B)]).await;
    db
}

#[tokio::test]
async fn a_signed_out_account_keeps_its_last_scan_apart_from_the_catalog() {
    let db = two_scanned().await;
    // C is signed out before any scan completed: nothing is known of it.
    add_account(&db, "claude", "C", false).await;
    sign_out(&db, "claude", "A").await;
    sign_out(&db, "claude", "C").await;
    for round in ["after the sign-out", "after a reconcile pass"] {
        let caches = known::for_ui(&db).await.unwrap();
        assert_eq!(caches.claude_known.get("A"), Some(&ids(A)), "{round}");
        assert_eq!(caches.claude_known.len(), 1, "B is verified and C never scanned: {round}");
        assert!(!caches.claude.contains_key("A"), "{round}");
        assert!(caches.models("claude", "A").is_empty(), "{round}");
        reconcile_storage(&db, "claude").await;
    }
    assert!(eligible_model_ids(&db, "claude", None, Some("A")).await.unwrap().is_empty());
    // Every backend reader gets the catalog alone.
    let internal = snapshot(&db).await.unwrap();
    assert!(internal.claude_known.is_empty() && internal.codex_known.is_empty());
}

#[tokio::test]
async fn known_ids_survive_a_reconcile_and_are_stored_in_settings() {
    let db = two_scanned().await;
    sign_out(&db, "claude", "A").await;
    reconcile_storage(&db, "claude").await;
    reconcile_storage(&db, "claude").await;
    // Nothing is held in memory: a restart reads this same setting.
    let record = stored(&db, "claude").await.expect("the record is in settings");
    assert_eq!(record.get("A"), Some(&ids(A)));
    assert_eq!(known::for_ui(&db).await.unwrap().claude_known.get("A"), Some(&ids(A)));
}

#[tokio::test]
async fn a_ready_scanned_account_is_only_in_the_catalog() {
    let db = two_scanned().await;
    let caches = known::for_ui(&db).await.unwrap();
    assert!(caches.claude_known.is_empty());
    assert!(caches.claude.contains_key("A") && caches.claude.contains_key("B"));

    // Signed in again: the entry is dropped and the new scan is pending.
    invalidate(&db, "claude", "A").await.unwrap();
    let jobs = reserve_jobs(&db, "claude", None).await;
    assert_eq!(known::for_ui(&db).await.unwrap().claude_known.get("A"), Some(&ids(A)));
    let (source, lifetime, _flight) = jobs.into_iter().find(|j| j.0.id == "A").expect("A scans again");
    complete(&db, &source, &lifetime, found(&["claude-a2"])).await.unwrap();
    assert!(known::for_ui(&db).await.unwrap().claude_known.is_empty());
    assert_eq!(stored(&db, "claude").await.unwrap().get("A"), Some(&ids(&["claude-a2"])));
}

#[tokio::test]
async fn a_rescan_replaces_the_record_only_when_it_succeeds() {
    let db = two_scanned().await;
    // A failed scan keeps the verified list (`refreshed_at` stays) and the record.
    let jobs = reserve_jobs(&db, "claude", Some("A")).await;
    complete(&db, &jobs[0].0, &jobs[0].1, Err("timed out".into())).await.unwrap();
    let caches = known::for_ui(&db).await.unwrap();
    assert!(caches.claude["A"].refreshed_at.is_some());
    assert!(caches.claude_known.is_empty());
    assert_eq!(stored(&db, "claude").await.unwrap().get("A"), Some(&ids(A)));
    drop(jobs);

    // A scan that lists nothing is the account's list now: no older ids stand in for it.
    let jobs = reserve_jobs(&db, "claude", Some("A")).await;
    complete(&db, &jobs[0].0, &jobs[0].1, found(&[])).await.unwrap();
    assert_eq!(stored(&db, "claude").await.unwrap().get("A"), Some(&vec![]));
    drop(jobs);
    sign_out(&db, "claude", "A").await;
    assert!(known::for_ui(&db).await.unwrap().claude_known.is_empty());
}

#[tokio::test]
async fn a_deleted_account_is_forgotten() {
    let db = two_scanned().await;
    add_account(&db, "codex", "X", true).await;
    scan_each(&db, "codex", &[("X", &["gpt-x"])]).await;
    sign_out(&db, "claude", "A").await;
    sign_out(&db, "claude", "B").await;
    sign_out(&db, "codex", "X").await;
    let caches = known::for_ui(&db).await.unwrap();
    assert!(caches.claude_known.contains_key("A") && caches.claude_known.contains_key("B"));
    assert_eq!(caches.codex_known.get("X"), Some(&ids(&["gpt-x"])));

    // The delete commands: row gone, entry invalidated, record forgotten.
    for (engine, id) in [("claude", "A"), ("codex", "X")] {
        delete_row(&db, engine, id).await;
        invalidate(&db, engine, id).await.unwrap();
        known::forget(&db, engine, id).await.unwrap();
        assert!(!stored(&db, engine).await.unwrap().contains_key(id), "{engine} {id}");
    }
    let caches = known::for_ui(&db).await.unwrap();
    assert!(!caches.claude_known.contains_key("A"));
    assert!(caches.codex_known.is_empty());

    // A row deleted without the cleanup is hidden all the same.
    delete_row(&db, "claude", "B").await;
    assert!(known::for_ui(&db).await.unwrap().claude_known.is_empty());
}

#[tokio::test]
async fn codex_accounts_are_known_but_no_native_profile_is() {
    let db = memory_db().await;
    add_account(&db, "codex", "X", true).await;
    scan_each(&db, "codex", &[("X", &["gpt-x1", "gpt-x2"])]).await;
    sign_out(&db, "codex", "X").await;
    // A `default` record (never written by a scan) is not a managed account.
    let mut record = stored(&db, "codex").await.expect("X is recorded");
    record.insert("default".into(), ids(&["gpt-native"]));
    set(&db, "codex_models_known_by_account", &serde_json::to_string(&record).unwrap()).await;
    let caches = known::for_ui(&db).await.unwrap();
    assert_eq!(caches.codex_known.get("X"), Some(&ids(&["gpt-x1", "gpt-x2"])));
    assert_eq!(caches.codex_known.len(), 1);

    // No managed Claude account: the native profile is the source; its scan records nothing,
    // nor does a later pass.
    scan_each(&db, "claude", &[("default", &["claude-native"])]).await;
    reconcile_storage(&db, "claude").await;
    assert!(stored(&db, "claude").await.is_none());
    invalidate(&db, "claude", "default").await.unwrap();
    assert!(known::for_ui(&db).await.unwrap().claude_known.is_empty());
}

#[tokio::test]
async fn a_scan_saved_before_the_record_existed_is_recorded_by_the_next_pass() {
    let db = two_scanned().await;
    // The state an upgrade starts from: verified entries, no record.
    sqlx::query("DELETE FROM settings WHERE key = 'claude_models_known_by_account'").execute(&db).await.unwrap();
    reconcile_storage(&db, "claude").await;
    let record = stored(&db, "claude").await.expect("backfilled");
    assert_eq!((record.get("A"), record.get("B")), (Some(&ids(A)), Some(&ids(B))));
    sign_out(&db, "claude", "A").await;
    assert_eq!(known::for_ui(&db).await.unwrap().claude_known.get("A"), Some(&ids(A)));

    // A record that exists is never replaced by a pass, only by a completed scan.
    let mut record = stored(&db, "claude").await.unwrap();
    record.insert("B".into(), ids(&["claude-older"]));
    set(&db, "claude_models_known_by_account", &serde_json::to_string(&record).unwrap()).await;
    reconcile_storage(&db, "claude").await;
    assert_eq!(stored(&db, "claude").await.unwrap().get("B"), Some(&ids(&["claude-older"])));
}

#[tokio::test]
async fn a_scan_saved_before_the_record_existed_is_recorded_when_the_first_check_says_signed_out() {
    let db = memory_db().await;
    add_account(&db, "codex", "X", true).await;
    scan_each(&db, "codex", &[("X", &["gpt-x"])]).await;
    sqlx::query("DELETE FROM settings WHERE key = 'codex_models_known_by_account'").execute(&db).await.unwrap();
    // The first pass after the upgrade: X's CLI check answers "signed out", so X is
    // neither available nor unchecked and `reserve` drops its entry.
    {
        let _guard = LOCK.lock().await;
        let (_, current) = profiles(&db, "codex").await.unwrap();
        backfill_known(&db, "codex", &current).await.unwrap();
        reserve(&db, "codex", Vec::new(), &[], None).await.unwrap();
    }
    let caches = known::for_ui(&db).await.unwrap();
    assert!(!caches.codex.contains_key("X"), "the entry is dropped");
    assert_eq!(caches.codex_known.get("X"), Some(&ids(&["gpt-x"])));
}

#[tokio::test]
async fn a_late_scan_of_a_removed_account_records_nothing() {
    let db = memory_db().await;
    add_account(&db, "claude", "A", true).await;
    let jobs = reserve_jobs(&db, "claude", None).await;
    delete_row(&db, "claude", "A").await;
    invalidate(&db, "claude", "A").await.unwrap();
    complete(&db, &jobs[0].0, &jobs[0].1, found(&["late"])).await.unwrap();
    assert!(stored(&db, "claude").await.is_none());
}

#[tokio::test]
async fn a_malformed_record_reads_as_empty() {
    let db = two_scanned().await;
    set(&db, "claude_models_known_by_account", "not json").await;
    sign_out(&db, "claude", "A").await;
    assert!(known::for_ui(&db).await.unwrap().claude_known.is_empty());
}
