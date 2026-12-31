//! Discovery lifecycle against a migrated in-memory database. The CLI status
//! checks and scans are replaced by calling `reserve` with the usable sources
//! and `complete` with the scan outcome, in the order a real run would.

use super::*;
use sqlx::sqlite::SqlitePoolOptions;

pub(crate) async fn memory_db() -> Db {
    let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

pub(crate) async fn add_account(db: &Db, engine: &str, id: &str, is_default: bool) {
    let sql = if engine == "claude" {
        "INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, 'c')"
    } else {
        "INSERT INTO codex_accounts (id, label, home_dir, status, is_default, created_at) VALUES (?, ?, ?, 'ready', ?, 'c')"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(format!("{engine} {id}"))
        .bind(format!("/fixture/{engine}/{id}"))
        .bind(is_default)
        .execute(db)
        .await
        .unwrap();
}

pub(crate) async fn set(db: &Db, key: &str, value: &str) {
    write_setting(db, key, value).await.unwrap();
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    read_setting(db, key).await.unwrap()
}

/// What a reconcile reserves when every listed source is signed in.
async fn reserve_with(db: &Db, engine: &'static str, force: Option<&str>) -> Vec<Job> {
    let _guard = LOCK.lock().await;
    let (_, sources) = profiles(db, engine).await.unwrap();
    reserve(db, engine, sources, &[], force).await.unwrap().0
}

fn found(ids: &[&str], reported: Option<&str>) -> Result<Discovery, String> {
    Ok(Discovery {
        models: ids
            .iter()
            .map(|id| ModelOption { value: id.to_string(), label: id.to_string(), description: None, effort_levels: vec![], context_window: None })
            .collect(),
        reported_default: reported.map(str::to_string),
        aliases: Default::default(),
    })
}

/// Scan every source of `engine` now, each returning `ids`.
pub(crate) async fn scanned(db: &Db, engine: &'static str, ids: &[&str], reported: Option<&str>) {
    for (source, lifetime, _flight) in reserve_with(db, engine, None).await {
        complete(db, &source, &lifetime, found(ids, reported)).await.unwrap();
    }
}

/// The real scan of `claude_model_list`'s tests: ids in CLI order.
pub(crate) const REAL_SCAN: &[&str] = &[
    "claude-opus-5-5",
    "claude-fable-5-2",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
    "claude-fable-5-1",
    "claude-haiku-4-5-20251001",
    "claude-sonnet-5",
    "claude-opus-5",
    "claude-fable-5",
    "claude-opus-4-8",
    "claude-opus-4-7",
    "claude-opus-4-6",
    "claude-sonnet-4-6",
];

/// Scan every Claude source with [`REAL_SCAN`], its reported default and its aliases.
/// The scan repairs `claude_model`, so set the defaults a test needs after it.
pub(crate) async fn scanned_aliases(db: &Db) {
    let aliases: model_policy::AliasMap = [
        ("default", "claude-opus-5-5"),
        ("opus", "claude-opus-5-5"),
        ("sonnet", "claude-sonnet-5-5"),
        ("haiku", "claude-haiku-5-5"),
        ("fable", "claude-fable-5-1"),
    ]
    .into_iter()
    .map(|(a, id)| (a.to_string(), id.to_string()))
    .collect();
    for (source, lifetime, _flight) in reserve_with(db, "claude", None).await {
        let mut scan = found(REAL_SCAN, Some("claude-opus-5-5")).unwrap();
        scan.aliases = aliases.clone();
        complete(db, &source, &lifetime, Ok(scan)).await.unwrap();
    }
}

async fn rescan(db: &Db, engine: &'static str, key: &str, outcome: Result<Discovery, String>) {
    let jobs = reserve_with(db, engine, Some(key)).await;
    assert_eq!(jobs.len(), 1, "a manual refresh scans exactly the requested source");
    complete(db, &jobs[0].0, &jobs[0].1, outcome).await.unwrap();
}

async fn eligible(db: &Db, engine: &str, account: Option<&str>) -> Vec<String> {
    eligible_model_ids(db, engine, None, account).await.unwrap()
}

async fn entry(db: &Db, engine: &str, key: &str) -> ModelCacheEntry {
    let caches = snapshot(db).await.unwrap();
    let map = if engine == "codex" { caches.codex } else { caches.claude };
    map.get(key).cloned().expect("entry")
}

#[tokio::test]
async fn codex_refresh_adds_the_window_to_the_same_verified_account_cache() {
    let db = memory_db().await;
    add_account(&db, "codex", "x1", true).await;
    add_account(&db, "codex", "x2", false).await;
    let key = "gpt-6.2-sol";
    let scan = |window| {
        parse_codex_models(&format!(r#"{{"models":[
            {{"slug":"gpt-6.2-sol","context_window":{window},
              "max_context_window":872000,"effective_context_window_percent":95}},
            {{"slug":"gpt-6.2-astra","context_window":272000}}
        ]}}"#))
    };
    scanned(&db, "codex", &[key], None).await;
    rescan(&db, "codex", "x1", scan(475_000)).await;
    rescan(&db, "codex", "x2", scan(300_000)).await;

    let mut persisted: Value = serde_json::from_str(&setting(&db, CODEX_CACHE_KEY).await.unwrap()).unwrap();
    let old_row = persisted["x1"]["models"][0].as_object_mut().unwrap();
    assert_eq!(old_row.remove("context_window"), Some(serde_json::json!(475000)));
    set(&db, CODEX_CACHE_KEY, &persisted.to_string()).await;

    let old = entry(&db, "codex", "x1").await;
    assert_eq!(old.models[0].context_window, None);
    assert_eq!(default_model_id(&db, "codex", None, Some("x1")).await.unwrap().as_deref(), Some(key));

    rescan(&db, "codex", "x1", scan(500_000)).await;

    let caches = snapshot(&db).await.unwrap();
    assert_eq!(caches.codex["x1"].lifetime, old.lifetime);
    assert_eq!(caches.models("codex", "x1")[0].context_window, Some(500_000));
    assert_eq!(caches.models("codex", "x1")[1].context_window, Some(272_000));
    assert_eq!(caches.models("codex", "x2")[0].context_window, Some(300_000));
}

#[tokio::test]
async fn codex_cache_ignores_invalid_windows_without_dropping_models() {
    let db = memory_db().await;
    add_account(&db, "codex", "x1", true).await;
    let ids = ["zero", "negative", "fraction", "string", "overflow", "object", "null", "safe-max"];
    scanned(&db, "codex", &ids, None).await;
    let mut persisted: Value = serde_json::from_str(&setting(&db, CODEX_CACHE_KEY).await.unwrap()).unwrap();
    let values = serde_json::json!([0, -1, 1.5, "500000", 9007199254740992_u64, {}, null, 9007199254740991_u64]);
    for (model, value) in persisted["x1"]["models"].as_array_mut().unwrap().iter_mut().zip(values.as_array().unwrap()) {
        model["context_window"] = value.clone();
    }
    set(&db, CODEX_CACHE_KEY, &persisted.to_string()).await;

    assert_eq!(eligible(&db, "codex", Some("x1")).await, ids);
    let windows: Vec<_> = entry(&db, "codex", "x1").await.models.into_iter().map(|m| m.context_window).collect();
    assert_eq!(windows, [None, None, None, None, None, None, None, Some(9_007_199_254_740_991)]);
}

#[tokio::test]
async fn legacy_rows_are_never_offered_and_the_source_is_rescanned() {
    let db = memory_db().await;
    // An older build's global Codex cache and the ID saved from it: no provenance.
    set(&db, CODEX_CACHE_KEY, r#"{"default":{"account_key":"default","account_label":"Global","source":"codex debug models","refreshed_at":"2026-01-01T00:00:00Z","models":[{"value":"gpt-5.5","label":"gpt-5.5","description":null}],"error":null,"error_at":null}}"#).await;
    set(&db, "codex_model", "gpt-5.5").await;
    assert!(snapshot(&db).await.unwrap().codex.is_empty());
    assert!(eligible(&db, "codex", None).await.is_empty());
    assert_eq!(default_model_id(&db, "codex", None, None).await.unwrap(), None);

    add_account(&db, "codex", "x1", true).await;
    let jobs = reserve_with(&db, "codex", None).await;
    assert_eq!(jobs.len(), 1);
    complete(&db, &jobs[0].0, &jobs[0].1, found(&["gpt-6.2-sol", "gpt-6.3"], None)).await.unwrap();
    assert_eq!(eligible(&db, "codex", Some("x1")).await, ["gpt-6.2-sol", "gpt-6.3"]);
    // The saved ID the scan did not list is never kept merely because it was saved.
    assert_eq!(setting(&db, "codex_model").await.as_deref(), Some("gpt-6.2-sol"));
}

#[tokio::test]
async fn first_source_scans_once_and_seeds_the_reported_default() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    let jobs = reserve_with(&db, "claude", None).await;
    assert_eq!(jobs.len(), 1);
    // Concurrent triggers while it runs start nothing more, and nothing is offered yet.
    assert!(reserve_with(&db, "claude", None).await.is_empty());
    assert!(entry(&db, "claude", "a1").await.scanning.is_some());
    assert!(eligible(&db, "claude", Some("a1")).await.is_empty());

    let ids = ["claude-opus-5-5[1m]", "claude-opus-5-5", "claude-sonnet-5-5"];
    complete(&db, &jobs[0].0, &jobs[0].1, found(&ids, Some("claude-opus-5-5"))).await.unwrap();
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ids);
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-opus-5-5"));
    // The native profile is not what a run would use while a default account exists.
    assert!(eligible(&db, "claude", None).await.is_empty());
    assert!(reserve_with(&db, "claude", None).await.is_empty(), "a finished scan does not repeat");
}

#[tokio::test]
async fn reported_default_absent_or_off_falls_back_to_the_first_eligible_model() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    set(&db, model_policy::SETTING, r#"{"claude":["claude-m2","claude-m3"],"codex":null}"#).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2", "claude-m3"], Some("claude-m1")).await;
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ["claude-m2", "claude-m3"]);
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-m2"));

    let db = memory_db().await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "codex", &["c1", "c2"], None).await;
    assert_eq!(setting(&db, "codex_model").await.as_deref(), Some("c1"));
}

#[tokio::test]
async fn a_valid_explicit_model_survives_rescans_and_a_removed_one_is_replaced() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2"], Some("claude-m1")).await;
    set(&db, "claude_model", "claude-m2").await;
    rescan(&db, "claude", "a1", found(&["claude-m1", "claude-m2", "claude-m3"], Some("claude-m1"))).await;
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-m2"));
    rescan(&db, "claude", "a1", found(&["claude-m1", "claude-m3"], Some("claude-m3"))).await;
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-m3"));
    assert_eq!(default_model_id(&db, "claude", None, Some("a1")).await.unwrap().as_deref(), Some("claude-m3"));
}

#[tokio::test]
async fn a_late_result_after_removal_or_same_id_re_add_is_dropped() {
    let db = memory_db().await;
    let first = reserve_with(&db, "claude", None).await;
    invalidate(&db, "claude", "default").await.unwrap();
    let again = reserve_with(&db, "claude", None).await;
    assert_eq!(again.len(), 1, "re-adding the same source scans again");
    assert_ne!(again[0].1, first[0].1, "a re-add starts a new lifetime");

    complete(&db, &first[0].0, &first[0].1, found(&["stale"], None)).await.unwrap();
    assert!(eligible(&db, "claude", None).await.is_empty(), "the stale result is not stored");
    complete(&db, &again[0].0, &again[0].1, found(&["fresh"], None)).await.unwrap();
    assert_eq!(eligible(&db, "claude", None).await, ["fresh"]);

    // Removing the last managed account mid-scan: nothing lands, nothing is offered.
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    let jobs = reserve_with(&db, "claude", None).await;
    sqlx::query("DELETE FROM claude_accounts").execute(&db).await.unwrap();
    invalidate(&db, "claude", "a1").await.unwrap();
    complete(&db, &jobs[0].0, &jobs[0].1, found(&["late"], None)).await.unwrap();
    assert!(snapshot(&db).await.unwrap().claude.values().all(|e| e.models.is_empty()));
    assert!(eligible(&db, "claude", Some("a1")).await.is_empty());
}

#[tokio::test]
async fn removing_the_last_codex_account_does_not_activate_a_global_profile() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "claude", &["claude-m1"], None).await;
    scanned(&db, "codex", &["gpt-6.3-astra"], None).await;
    set(&db, "default_engine", "codex").await;

    sqlx::query("DELETE FROM codex_accounts").execute(&db).await.unwrap();
    assert!(reserve_with(&db, "codex", None).await.is_empty());
    assert!(snapshot(&db).await.unwrap().codex.is_empty());
    assert!(eligible(&db, "codex", None).await.is_empty());
    assert_eq!(repair_defaults(&db).await.unwrap().keys, ["default_engine"]);
    assert_eq!(setting(&db, "default_engine").await.as_deref(), Some("claude"));
}

#[tokio::test]
async fn switching_the_default_account_mid_scan_never_fills_the_new_picker() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "claude", "a2", false).await;
    let jobs = reserve_with(&db, "claude", None).await;
    assert_eq!(jobs.len(), 2);
    sqlx::query("UPDATE claude_accounts SET is_default = (id = 'a2')").execute(&db).await.unwrap();
    let a1 = jobs.iter().find(|(s, _, _)| s.id == "a1").unwrap();
    complete(&db, &a1.0, &a1.1, found(&["only-a1"], None)).await.unwrap();
    // The app picker follows a2, still scanning: a1's list is not borrowed.
    assert!(eligible(&db, "claude", Some("a2")).await.is_empty());
    assert_eq!(snapshot(&db).await.unwrap().claude_active_key, "a2");
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ["only-a1"]);
}

#[tokio::test]
async fn failed_and_empty_scans_do_not_loop() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    let jobs = reserve_with(&db, "claude", None).await;
    complete(&db, &jobs[0].0, &jobs[0].1, Err("not logged in".into())).await.unwrap();
    drop(jobs); // the scan task ends here
    assert_eq!(entry(&db, "claude", "a1").await.error.as_deref(), Some("not logged in"));
    assert!(eligible(&db, "claude", Some("a1")).await.is_empty());
    assert!(reserve_with(&db, "claude", None).await.is_empty(), "no automatic retry");

    // A failure after a success keeps that result for the same lifetime, with the error shown.
    rescan(&db, "claude", "a1", found(&["claude-m1"], None)).await;
    rescan(&db, "claude", "a1", Err("timed out".into())).await;
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ["claude-m1"]);
    assert_eq!(entry(&db, "claude", "a1").await.error.as_deref(), Some("timed out"));

    // A completed empty scan clears the list.
    rescan(&db, "claude", "a1", found(&[], None)).await;
    assert!(eligible(&db, "claude", Some("a1")).await.is_empty());
    assert!(entry(&db, "claude", "a1").await.error.is_none());
    assert!(reserve_with(&db, "claude", None).await.is_empty());
}

#[tokio::test]
async fn each_account_keeps_its_own_verified_list() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "claude", "a2", false).await;
    for (source, lifetime, _flight) in reserve_with(&db, "claude", None).await {
        let ids: &[&str] = if source.id == "a1" { &["claude-m1", "claude-m2"] } else { &["claude-m2", "claude-m9"] };
        complete(&db, &source, &lifetime, found(ids, None)).await.unwrap();
    }
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ["claude-m1", "claude-m2"]);
    assert_eq!(eligible(&db, "claude", Some("a2")).await, ["claude-m2", "claude-m9"]);
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-m1"));
    // The app model where the account offers it, else that account's own first model.
    assert_eq!(default_model_id(&db, "claude", None, Some("a2")).await.unwrap().as_deref(), Some("claude-m2"));
    set(&db, "claude_model", "claude-m2").await;
    assert_eq!(default_model_id(&db, "claude", None, Some("a2")).await.unwrap().as_deref(), Some("claude-m2"));
    assert_eq!(default_model_id(&db, "claude", None, Some("a1")).await.unwrap().as_deref(), Some("claude-m2"));
    assert_eq!(default_model_id(&db, "claude", None, Some("gone")).await.unwrap(), None);
}

#[tokio::test]
async fn a_second_engine_keeps_a_valid_default_engine() {
    let db = memory_db().await;
    set(&db, "default_engine", "claude").await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["c1"], None).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "codex", &["x1"], Some("x1")).await;
    assert_eq!(setting(&db, "default_engine").await.as_deref(), Some("claude"));
    assert_eq!(setting(&db, "codex_model").await.as_deref(), Some("x1"));

    // The saved engine lost its last source: the other engine takes over.
    set(&db, "default_engine", "codex").await;
    let _guard = LOCK.lock().await;
    reserve(&db, "codex", Vec::new(), &[], None).await.unwrap();
    assert_eq!(repair_defaults(&db).await.unwrap().keys, ["default_engine"]);
    assert_eq!(setting(&db, "default_engine").await.as_deref(), Some("claude"));
}

/// `"claude "` is Claude: the repair does not move the default engine away from it.
#[tokio::test]
async fn a_padded_default_engine_is_not_moved() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1"], Some("claude-m1")).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "codex", &["gpt-a"], Some("gpt-a")).await;
    set(&db, "default_engine", " claude ").await;
    let repaired = repair_defaults(&db).await.unwrap();
    assert!(!repaired.keys.iter().any(|k| k == "default_engine"), "{:?}", repaired.keys);
}

#[tokio::test]
async fn an_old_failed_check_hides_no_model_and_stays_untouched() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2"], None).await;
    // A verdict the removed model check left in settings: nothing reads or clears it.
    let old = r#"{"a1":{"account_key":"a1","account_label":"a1","checked_at":"t","results":[{"model":"claude-m1","ok":false}]}}"#;
    set(&db, "claude_model_validation_by_account", old).await;
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ["claude-m1", "claude-m2"]);
    // The catalog sent to the UI carries the scans only.
    let json = serde_json::to_value(snapshot(&db).await.unwrap()).unwrap();
    let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["claude", "claude_active_key", "codex", "codex_active_key"]);
    // Dropping the source and scanning it again leaves the row as it was.
    invalidate(&db, "claude", "a1").await.unwrap();
    scanned(&db, "claude", &["claude-m1", "claude-m2"], None).await;
    assert_eq!(setting(&db, "claude_model_validation_by_account").await.as_deref(), Some(old));
}

#[tokio::test]
async fn a_project_override_wins_and_its_list_narrows() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2", "claude-m3"], Some("claude-m1")).await;
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at, default_model_claude, enabled_models) VALUES ('p1', 'p', '/p', 'c', 'claude-m3', ?)",
    )
    .bind(r#"{"claude":["claude-m2","claude-m3"],"codex":null}"#)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(eligible_model_ids(&db, "claude", Some("p1"), Some("a1")).await.unwrap(), ["claude-m2", "claude-m3"]);
    assert_eq!(default_model_id(&db, "claude", Some("p1"), Some("a1")).await.unwrap().as_deref(), Some("claude-m3"));
    assert_eq!(default_model_id(&db, "claude", None, Some("a1")).await.unwrap().as_deref(), Some("claude-m1"));
}

#[tokio::test]
async fn turning_off_the_app_model_moves_it_to_the_reported_default() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2", "claude-m3"], Some("claude-m3")).await;
    set(&db, "claude_model", "claude-m1").await;
    let changes = model_policy::save::save(&db, r#"{"claude":["claude-m2","claude-m3"],"codex":null}"#, false).await.unwrap();
    assert_eq!(changes.defaults.iter().find(|c| c.place == "claude_model").map(|c| c.to.as_str()), Some("claude-m3"));
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-m3"));
}

#[tokio::test]
async fn a_failed_sign_in_check_keeps_the_verified_list_with_a_warning() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1"], None).await;
    let (_, sources) = profiles(&db, "claude").await.unwrap();
    let unchecked = [(sources[0].clone(), "auth status timed out".to_string())];
    {
        let _guard = LOCK.lock().await;
        let (jobs, changed) = reserve(&db, "claude", Vec::new(), &unchecked, None).await.unwrap();
        assert!(jobs.is_empty() && changed, "no scan; the warning is stored");
    }
    assert_eq!(eligible(&db, "claude", Some("a1")).await, ["claude-m1"]);
    assert_eq!(entry(&db, "claude", "a1").await.check_error.as_deref(), Some("auth status timed out"));
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-m1"));

    // The next good check clears the warning without rescanning.
    assert!(reserve_with(&db, "claude", None).await.is_empty());
    assert!(entry(&db, "claude", "a1").await.check_error.is_none());
    // A definitive "signed out" still drops the list.
    let _guard = LOCK.lock().await;
    reserve(&db, "claude", Vec::new(), &[], None).await.unwrap();
    drop(_guard);
    assert!(eligible(&db, "claude", Some("a1")).await.is_empty());
}

#[tokio::test]
async fn a_scan_that_ended_without_saving_is_released_and_can_run_again() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    let jobs = reserve_with(&db, "claude", None).await;
    // While the scan runs, neither a trigger nor a manual rescan starts a second one.
    assert!(reserve_with(&db, "claude", None).await.is_empty());
    {
        let _guard = LOCK.lock().await;
        assert!(reserve(&db, "claude", profiles(&db, "claude").await.unwrap().1, &[], Some("a1")).await.unwrap().0.is_empty());
    }
    // Its task ends without saving: the marker stays, but nothing runs any more.
    drop(jobs);
    assert!(entry(&db, "claude", "a1").await.scanning.is_some());
    assert_eq!(reserve_with(&db, "claude", Some("a1")).await.len(), 1, "a manual rescan recovers");

    // The failure path clears the marker and shows the error with a retry, without looping.
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    let jobs = reserve_with(&db, "claude", None).await;
    release(&db, &jobs[0].0, &jobs[0].1, "database is locked").await.unwrap();
    drop(jobs);
    let failed = entry(&db, "claude", "a1").await;
    assert!(failed.scanning.is_none());
    assert!(failed.error.as_deref().is_some_and(|e| e.contains("database is locked")));
    assert!(reserve_with(&db, "claude", None).await.is_empty());
    assert_eq!(reserve_with(&db, "claude", Some("a1")).await.len(), 1);
}

#[tokio::test]
async fn an_unsettled_engine_keeps_the_users_default_engine() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "claude", &["claude-m1"], None).await;
    scanned(&db, "codex", &["gpt-6.2-sol"], None).await;
    set(&db, "default_engine", "codex").await;
    let (_, codex) = profiles(&db, "codex").await.unwrap();

    // The Codex sign-in check fails without saying "signed out": nothing moves.
    let _guard = LOCK.lock().await;
    reserve(&db, "codex", Vec::new(), &[(codex[0].clone(), "login status timed out".into())], None).await.unwrap();
    assert!(repair_defaults(&db).await.unwrap().keys.is_empty());
    drop(_guard);
    assert_eq!(setting(&db, "default_engine").await.as_deref(), Some("codex"));

    // Re-added, and its first scan fails before any result: still no reason to switch engines.
    {
        let _guard = LOCK.lock().await;
        reserve(&db, "codex", Vec::new(), &[], None).await.unwrap();
    }
    let jobs = reserve_with(&db, "codex", None).await;
    complete(&db, &jobs[0].0, &jobs[0].1, Err("codex crashed".into())).await.unwrap();
    assert_eq!(setting(&db, "default_engine").await.as_deref(), Some("codex"));

    // Signed out for real: the engine moves to the one that is left.
    let _guard = LOCK.lock().await;
    reserve(&db, "codex", Vec::new(), &[], None).await.unwrap();
    assert_eq!(repair_defaults(&db).await.unwrap().keys, ["default_engine"]);
    drop(_guard);
    assert_eq!(setting(&db, "default_engine").await.as_deref(), Some("claude"));
}

/// Another writer holds the write lock when a scan or a reconcile repairs the defaults: the repair
/// waits for it instead of failing with "database is locked".
#[tokio::test]
async fn a_defaults_repair_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    add_account(&app.db, "claude", "a1", true).await;
    scanned(&app.db, "claude", &["claude-m1", "claude-m2"], Some("claude-m1")).await;
    set(&app.db, "claude_model", "claude-gone").await;

    let keys = app.under_concurrent_writer(repair_defaults(&app.db)).await.unwrap().keys;
    assert_eq!(keys, ["claude_model"]);
    assert_eq!(setting(&app.db, "claude_model").await.as_deref(), Some("claude-m1"));
    app.close().await;
}

#[test]
fn a_cache_written_before_aliases_reads_with_none() {
    let row = |extra: &str| format!(
        r#"{{"a1":{{"account_key":"a1","account_label":"A","source":"supportedModels()","refreshed_at":"t","models":[],"error":null,"error_at":null,"lifetime":"l","fingerprint":"f","reported_default":null,"scanning":null{extra}}}}}"#
    );
    let old = parse_cache_map(Some(&row("")));
    assert!(old["a1"].aliases.is_empty());
    // An empty map is left out, so a Codex entry is written as before.
    assert!(!serde_json::to_string(&old["a1"]).unwrap().contains("aliases"));
    let new = parse_cache_map(Some(&row(r#","aliases":{"haiku":"claude-haiku-5-5"}"#)));
    assert_eq!(new["a1"].aliases.get("haiku").map(String::as_str), Some("claude-haiku-5-5"));
    assert!(serde_json::to_string(&new["a1"]).unwrap().contains(r#""aliases":{"haiku":"claude-haiku-5-5"}"#));
}

#[tokio::test]
async fn a_scan_keeps_its_aliases_until_a_good_rescan_replaces_them() {
    let db = memory_db().await;
    scanned_aliases(&db).await;
    let scanned = entry(&db, "claude", "default").await.aliases;
    assert_eq!(scanned.get("haiku").map(String::as_str), Some("claude-haiku-5-5"));
    assert_eq!(scanned.len(), 5);
    // The model policy reads the active source's map.
    assert_eq!(model_policy::load_aliases(&db).await, scanned);
    rescan(&db, "claude", "default", Err("offline".into())).await;
    assert_eq!(entry(&db, "claude", "default").await.aliases, scanned);
    rescan(&db, "claude", "default", found(&["claude-m1"], None)).await;
    assert!(entry(&db, "claude", "default").await.aliases.is_empty());
    assert!(model_policy::load_aliases(&db).await.is_empty());
}

async fn project(db: &Db, id: &str, claude: Option<&str>, codex: Option<&str>, claude_account: Option<&str>) {
    sqlx::query("INSERT INTO projects (id, name, path, created_at, default_model_claude, default_model_codex, claude_account_id) VALUES (?, ?, ?, 'c', ?, ?, ?)")
        .bind(id)
        .bind(format!("Project {id}"))
        .bind(format!("/{id}"))
        .bind(claude)
        .bind(codex)
        .bind(claude_account)
        .execute(db)
        .await
        .unwrap();
}

async fn saved_defaults(db: &Db, id: &str) -> (Option<String>, Option<String>) {
    sqlx::query_as("SELECT default_model_claude, default_model_codex FROM projects WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

/// A CLI update dropped a model a project saved as its own default: the next repair
/// makes it follow the global default (NULL, 0033); a listed one, a project pinned to
/// an account never scanned, and an alias the scan did not map are left alone.
#[tokio::test]
async fn a_scan_clears_project_defaults_the_catalog_dropped() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "claude", &["claude-m1", "claude-m2"], Some("claude-m1")).await;
    scanned(&db, "codex", &["gpt-a"], Some("gpt-a")).await;
    add_account(&db, "claude", "a2", false).await;
    project(&db, "p1", Some("claude-gone"), None, None).await;
    project(&db, "p2", Some("claude-m1"), Some("gpt-a"), None).await;
    project(&db, "p3", None, Some("gpt-gone"), None).await;
    project(&db, "p4", Some("claude-gone"), None, Some("a2")).await;
    project(&db, "p5", Some("sonnet"), None, None).await;

    let repaired = repair_defaults(&db).await.unwrap();
    let cleared: Vec<_> = repaired.projects.iter().map(|c| (c.engine, c.id.as_str(), c.name.as_str(), c.from.as_str())).collect();
    assert_eq!(cleared, [("claude", "p1", "Project p1", "claude-gone"), ("codex", "p3", "Project p3", "gpt-gone")]);
    assert_eq!(saved_defaults(&db, "p1").await, (None, None));
    assert_eq!(saved_defaults(&db, "p2").await, (Some("claude-m1".into()), Some("gpt-a".into())));
    assert_eq!(saved_defaults(&db, "p3").await, (None, None));
    assert_eq!(saved_defaults(&db, "p4").await.0.as_deref(), Some("claude-gone"), "its account has no scan");
    assert_eq!(saved_defaults(&db, "p5").await.0.as_deref(), Some("sonnet"), "not governed without an alias map");
}

/// No proof while a scan runs or the sign-in is unconfirmed; the scan's own end repairs.
#[tokio::test]
async fn a_running_scan_clears_no_project_default() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned(&db, "claude", &["claude-m1"], Some("claude-m1")).await;
    project(&db, "p1", Some("claude-gone"), None, None).await;

    let jobs = reserve_with(&db, "claude", Some("a1")).await;
    assert!(repair_defaults(&db).await.unwrap().is_empty());
    assert_eq!(saved_defaults(&db, "p1").await.0.as_deref(), Some("claude-gone"), "scanning");

    complete(&db, &jobs[0].0, &jobs[0].1, found(&["claude-m1"], Some("claude-m1"))).await.unwrap();
    assert_eq!(saved_defaults(&db, "p1").await.0, None, "the finished scan repairs it");

    project(&db, "p2", Some("claude-gone"), None, None).await;
    let (_, claude) = profiles(&db, "claude").await.unwrap();
    let _guard = LOCK.lock().await;
    reserve(&db, "claude", Vec::new(), &[(claude[0].clone(), "auth status timed out".into())], None).await.unwrap();
    repair_defaults(&db).await.unwrap();
    drop(_guard);
    assert_eq!(saved_defaults(&db, "p2").await.0.as_deref(), Some("claude-gone"), "sign-in not confirmed");
}

/// A Project default stored as a Claude alias (a save accepts one) names the id the
/// account's scan maps it to, so a start without a pick runs it; an alias the scan
/// does not map still falls through to the app default. The app default resolves too.
#[tokio::test]
async fn a_default_stored_as_an_alias_resolves_to_its_mapped_id() {
    let db = memory_db().await;
    scanned_aliases(&db).await;
    set(&db, "claude_model", "claude-haiku-5-5").await;
    project(&db, "p1", Some("sonnet"), None, None).await;
    project(&db, "p2", Some("opusplan"), None, None).await;
    assert_eq!(default_model_id(&db, "claude", Some("p1"), None).await.unwrap().as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(default_model_id(&db, "claude", Some("p2"), None).await.unwrap().as_deref(), Some("claude-haiku-5-5"));
    set(&db, "claude_model", "fable").await;
    assert_eq!(default_model_id(&db, "claude", Some("p2"), None).await.unwrap().as_deref(), Some("claude-fable-5-1"));
}

/// The app default stored as a Claude alias (a settings backup may hold one) survives a
/// repair while the alias maps to an eligible id; one the scan does not map moves.
#[tokio::test]
async fn a_repair_keeps_an_app_default_alias_that_maps_to_an_eligible_id() {
    let db = memory_db().await;
    scanned_aliases(&db).await;
    set(&db, "claude_model", "sonnet").await;
    assert!(repair_defaults(&db).await.unwrap().keys.is_empty());
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("sonnet"));
    set(&db, "claude_model", "opusplan").await;
    assert_eq!(repair_defaults(&db).await.unwrap().keys, ["claude_model"]);
    assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-opus-5-5"));
}
