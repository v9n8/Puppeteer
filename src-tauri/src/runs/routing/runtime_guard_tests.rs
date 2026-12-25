//! The net for models turned off: pure rules first, then the worker's start,
//! its routing record and the escalation retry against a migrated in-memory
//! database with simulated scans (`models::fixtures`). Worker ids are unique per
//! test: the clamp map is shared by every test of the process.

use super::*;
use crate::commands::models::fixtures::{add_account, scanned, scanned_aliases, set, REAL_SCAN};
use crate::conductor::defaults::EffortSource;
use crate::model_policy::AliasMap;
use crate::runs::routing::record::Verification;

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn claude(ids: &[&str]) -> EnabledModels {
    EnabledModels { claude: Some(strings(ids)), ..Default::default() }
}

/// The aliases of `fixtures::scanned_aliases`.
fn scanned_map() -> AliasMap {
    [("opus", "claude-opus-5-5"), ("sonnet", "claude-sonnet-5-5"), ("haiku", "claude-haiku-5-5"), ("fable", "claude-fable-5-1")]
        .into_iter()
        .map(|(a, id)| (a.to_string(), id.to_string()))
        .collect()
}

fn real() -> Catalog {
    Catalog { ids: strings(REAL_SCAN), reported_default: Some("claude-opus-5-5".into()) }
}

fn option(slug: &str, efforts: &[&str]) -> ModelOption {
    ModelOption { value: slug.into(), label: slug.into(), description: None, effort_levels: strings(efforts), context_window: None }
}

fn moved_to(m: Option<Moved>) -> (Option<String>, &'static str) {
    let m = m.expect("moved");
    (m.to, m.reason)
}

fn to(model: &str, reason: &'static str) -> (Option<String>, &'static str) {
    (Some(model.to_string()), reason)
}

#[test]
fn an_off_codex_worker_model_moves_to_the_nearest_slug() {
    let listed = [option("gpt-a", &["low", "medium", "high"]), option("gpt-b", &[]), option("gpt-c", &["xhigh"])];
    let catalog = Catalog { ids: strings(&["gpt-a", "gpt-b", "gpt-c"]), reported_default: None };
    let on = EnabledModels { codex: Some(strings(&["gpt-a", "gpt-c"])), ..Default::default() };
    let moved = decide("codex", Some("gpt-b"), None, &on, &catalog, &listed).expect("moved");
    // A tie goes toward the head; the new slug's levels come with it.
    assert_eq!((moved.to.as_deref(), moved.reason), (Some("gpt-a"), "nearest_slug"));
    assert_eq!(moved.efforts, strings(&["low", "medium", "high"]));
    assert_eq!(effort_after(Some(&moved), Some("medium".into())).as_deref(), Some("medium"));
    assert_eq!(effort_after(Some(&moved), Some("xhigh".into())).as_deref(), Some("high"));
    assert_eq!(effort_after(Some(&moved), None), None, "the engine picks");
    assert_eq!(effort_after(None, Some("xhigh".into())).as_deref(), Some("xhigh"), "nothing moved");
    assert_eq!(moved.clamp(), "gpt-b→gpt-a");
}

#[test]
fn an_off_claude_worker_model_moves_to_the_nearest_family() {
    let c = real();
    let moved = |model: &str, on: &EnabledModels| moved_to(decide("claude", Some(model), None, on, &c, &[]));
    assert_eq!(moved("claude-haiku-5-5", &claude(&["claude-sonnet-5-5", "claude-opus-5-5"])), to("sonnet", "nearest_family"));
    assert_eq!(moved("claude-sonnet-5-5", &claude(&["claude-haiku-5-5", "claude-opus-5-5"])), to("opus", "nearest_family"), "tie → up");
    // Fable sits above Opus: with Opus off too, the highest family on.
    assert_eq!(moved("claude-fable-5-2", &claude(&["claude-haiku-5-5", "claude-sonnet-5-5"])), to("sonnet", "nearest_family"));
    // A family member still on wins over another family.
    assert_eq!(moved("claude-opus-5-5", &claude(&["claude-opus-4-8", "claude-sonnet-5-5"])), to("claude-opus-4-8", "same_family"));
    // Nothing on at all: the engine picks.
    let none = decide("claude", Some("claude-opus-5-5"), None, &claude(&[]), &c, &[]).expect("moved");
    assert_eq!((none.to.as_deref(), none.reason), (None, "none_left"));
    assert_eq!(none.note(), "[log:info] Model claude-opus-5-5 is turned off, so this worker uses the engine's default model.\n");
    assert_eq!(none.clamp(), "claude-opus-5-5→default");
}

#[test]
fn a_claude_alias_of_an_off_family_moves_without_a_scan() {
    let c = Catalog::default();
    let sonnet_only = claude(&["claude-sonnet-5-5"]);
    for alias in ["haiku", "opus[1m]", "fable", " Haiku "] {
        assert!(is_off("claude", alias, &sonnet_only), "{alias}");
        assert_eq!(moved_to(decide("claude", Some(alias), None, &sonnet_only, &c, &[])), to("sonnet", "nearest_family"), "{alias}");
    }
    assert!(!is_off("claude", "sonnet", &sonnet_only));
    // No family of the three on: the engine's default rule on the ids on.
    let fable_only = claude(&["claude-fable-5-2"]);
    assert_eq!(moved_to(decide("claude", Some("haiku"), None, &fable_only, &real(), &[])), to("claude-fable-5-2", "engine_default"));
}

#[test]
fn workers_kept_or_moved_like_the_check_would_refuse() {
    let on = claude(&["claude-sonnet-5-5"]);
    let c = real();
    let keep = |model: Option<&str>, previous: Option<&str>| decide("claude", model, previous, &on, &c, &[]);
    assert_eq!(keep(Some("claude-sonnet-5-5"), None), None, "on");
    assert_eq!(keep(Some("claude-opus-5-5"), Some("claude-opus-5-5")), None, "the model it already ran with");
    assert_eq!(keep(Some("  "), None), None);
    assert_eq!(keep(None, None), None);
    assert_eq!(keep(Some("gpt-6.2-sol"), None), None, "the other engine's model");
    assert_eq!(keep(Some("inherit"), None), None);
    assert!(keep(Some("claude-opus-5-5"), Some("claude-sonnet-5-5")).is_some());
}

#[test]
fn an_off_alias_moves_to_its_family_even_when_the_family_is_on() {
    // `haiku` points at the 5.5 that is off; the older Haiku is on.
    let on = claude(&["claude-opus-5-5", "claude-haiku-4-5-20251001"]).with_claude_aliases(scanned_map());
    assert!(is_off("claude", "haiku", &on) && !is_off("claude", "opus", &on));
    assert_eq!(moved_to(decide("claude", Some("haiku"), None, &on, &real(), &[])), to("claude-haiku-4-5-20251001", "same_family"));
}

#[test]
fn escalation_rungs_drop_off_slugs_but_keep_the_workers_own() {
    let rung = |slug: &str| Rung { slug: slug.into(), efforts: vec![] };
    let listed = vec![rung("a"), rung("b"), rung("c")];
    let codex = |ids: &[&str]| EnabledModels { codex: Some(strings(ids)), ..Default::default() };
    assert_eq!(escalation_rungs(listed.clone(), Some("c"), &codex(&["a"])), vec![rung("a"), rung("c")]);
    assert_eq!(escalation_rungs(listed.clone(), None, &codex(&["a"])), vec![rung("a")]);
    assert_eq!(escalation_rungs(listed.clone(), Some("b"), &EnabledModels::default()), listed, "all on");
}

#[test]
fn active_aliases_list_what_a_sub_agent_may_run() {
    assert_eq!(active_aliases(&EnabledModels::default()), None, "all on");
    assert_eq!(active_aliases(&claude(&[])).as_deref(), Some("[]"));
    assert_eq!(active_aliases(&claude(&["claude-sonnet-5-5", "claude-opus-5-5"])).as_deref(), Some(r#"["sonnet","opus"]"#));
    // Fable is a family of its own here, not Opus.
    let three = ["claude-haiku-4-5-20251001", "claude-sonnet-5-5", "claude-opus-5-5"];
    assert_eq!(active_aliases(&claude(&three)).as_deref(), Some(r#"["haiku","sonnet","opus"]"#));
    assert_eq!(active_aliases(&claude(&[&three[..], &["claude-fable-5"][..]].concat())), None);
    // An alias that points at an off id is left out even though its family is on.
    let off_alias = claude(&[&three[..], &["claude-fable-5-1"][..]].concat()).with_claude_aliases(scanned_map());
    assert_eq!(active_aliases(&off_alias).as_deref(), Some(r#"["sonnet","opus","fable"]"#));
}

/// Project `p1` with a conductor `c42` and a worker `worker` of `engine`, on
/// `model`, after a scan of the real Claude list and its aliases.
async fn worker_db(worker: &str, engine: &str, model: Option<&str>) -> Db {
    let db = crate::commands::response_styles::tests::test_db().await;
    scanned_aliases(&db).await;
    insert_worker(&db, worker, engine, model).await;
    db
}

async fn insert_worker(db: &Db, worker: &str, engine: &str, model: Option<&str>) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, engine, role, conductor_run_id, model, effort, status, created_at) \
         VALUES ('c42', 'p1', 'session', 'claude', 'conductor', NULL, 'claude-opus-5-5', 'high', 'running', 'c'), \
                (?, 'p1', 'session', ?, 'worker', 'c42', ?, 'medium', 'running', 'c')",
    )
    .bind(worker)
    .bind(engine)
    .bind(model)
    .execute(db)
    .await
    .unwrap();
}

async fn worker_row(db: &Db, worker: &str) -> (Option<String>, Option<String>, Option<String>) {
    sqlx::query_as("SELECT requested_model, resolved_model, clamp FROM routing_decisions WHERE worker_run_id = ? ORDER BY rowid DESC")
        .bind(worker)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_moved_worker_starts_and_its_record_says_so() {
    let db = worker_db("w42-moved", "claude", None).await;
    set(&db, "enabled_models", r#"{"claude":["claude-sonnet-5-5","claude-opus-5-5"],"codex":null}"#).await;
    let off = "claude-haiku-5-5";
    let refused = crate::model_policy::ensure_allowed(&db, "p1", "claude", Some(off), None, Some(off)).await.unwrap_err();
    assert!(refused.starts_with("model_disabled:"), "without the net: {refused}");

    let (model, moved) = for_worker(&db, "w42-moved", "p1", "claude", true, Some(off.into()), None).await;
    assert_eq!(model.as_deref(), Some("sonnet"));
    assert_eq!(moved.expect("moved").note(), "[log:info] Model claude-haiku-5-5 is turned off, so this worker uses sonnet.\n");
    crate::model_policy::ensure_allowed(&db, "p1", "claude", model.as_deref(), None, Some(off)).await.unwrap();

    // The start marks the run on the moved model, then `session_spawn` records it.
    sqlx::query("UPDATE runs SET model = ? WHERE id = 'w42-moved'").bind(&model).execute(&db).await.unwrap();
    let args = serde_json::json!({ "model": off, "task_kind": "review" });
    super::super::worker::spawned(&db, "c42", "w42-moved", &args, EffortSource::Param).await;
    let clamp = format!("{off}→sonnet");
    assert_eq!(worker_row(&db, "w42-moved").await, (Some(off.into()), Some("sonnet".into()), Some(clamp)));
    assert_eq!(take_clamp("w42-moved"), None, "taken by the record");
}

#[tokio::test]
async fn a_user_session_on_an_off_model_is_still_refused() {
    let db = crate::commands::response_styles::tests::test_db().await;
    add_account(&db, "claude", "ca-1", true).await;
    scanned_aliases(&db).await;
    set(&db, "enabled_models", r#"{"claude":["claude-sonnet-5-5"],"codex":null}"#).await;
    let off = "claude-haiku-5-5";
    let (model, moved) = for_worker(&db, "s42-user", "p1", "claude", false, Some(off.into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some(off), None), "not a worker: untouched");
    let refused = crate::commands::runs::session_selection::checked_model(&db, "claude", "p1", None, Some(off), None).await.unwrap_err();
    assert!(refused.starts_with("session_model_unavailable"), "{refused}");
    let refused = crate::model_policy::ensure_allowed(&db, "p1", "claude", Some(off), None, Some(off)).await.unwrap_err();
    assert!(refused.starts_with("model_disabled:"), "{refused}");
}

#[tokio::test]
async fn a_project_list_narrows_the_worker_move() {
    let db = worker_db("w42-project", "claude", None).await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "codex", &["gpt-a", "gpt-b", "gpt-c"], None).await;
    sqlx::query(r#"UPDATE projects SET enabled_models = '{"claude":["claude-sonnet-5-5"],"codex":["gpt-a","gpt-c"]}' WHERE id = 'p1'"#)
        .execute(&db)
        .await
        .unwrap();
    let (model, _) = for_worker(&db, "w42-project", "p1", "claude", true, Some("claude-opus-5-5".into()), None).await;
    assert_eq!(model.as_deref(), Some("sonnet"), "on in Settings, off in the project");
    let (model, moved) = for_worker(&db, "w42-project", "p1", "codex", true, Some("gpt-b".into()), None).await;
    assert_eq!((model.as_deref(), moved.map(|m| m.reason)), (Some("gpt-a"), Some("nearest_slug")));
    // Another project keeps the global list: nothing to move.
    let (model, moved) = for_worker(&db, "w42-project", "p2", "codex", true, Some("gpt-b".into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some("gpt-b"), None));
    assert_eq!(take_clamp("w42-project"), None, "a start that kept its model clears the last move");
}

#[tokio::test]
async fn a_worker_start_without_a_model_clears_the_last_move() {
    let db = worker_db("w42-none", "claude", None).await;
    remember("w42-none", Some("claude-haiku-5-5→sonnet".into()));
    let (model, moved) = for_worker(&db, "w42-none", "p1", "claude", true, None, None).await;
    assert_eq!((model, moved), (None, None));
    assert_eq!(take_clamp("w42-none"), None);
    // Not a worker: its entry (none can exist) is left alone.
    remember("s42-none", Some("x→y".into()));
    for_worker(&db, "s42-none", "p1", "claude", false, None, None).await;
    assert_eq!(take_clamp("s42-none").as_deref(), Some("x→y"));
}

#[tokio::test]
async fn an_off_alias_worker_takes_the_newest_id_on_of_its_family() {
    let db = worker_db("w42-alias", "claude", None).await;
    set(&db, "enabled_models", r#"{"claude":["claude-opus-5-5","claude-haiku-4-5-20251001","claude-fable-5-2"],"codex":null}"#).await;
    let start = |model: &str| for_worker(&db, "w42-alias", "p1", "claude", true, Some(model.into()), None);
    let (model, moved) = start("haiku").await;
    assert_eq!((model.as_deref(), moved.map(|m| m.reason)), (Some("claude-haiku-4-5-20251001"), Some("same_family")));
    // `fable` runs 5.1 by the scan, not "the newest": 5.1 is off, 5.2 is on.
    let (model, _) = start("fable").await;
    assert_eq!(model.as_deref(), Some("claude-fable-5-2"));
    let (model, moved) = start("opus").await;
    assert_eq!((model.as_deref(), moved), (Some("opus"), None), "its id is on");
}

#[tokio::test]
async fn an_alias_retry_on_an_off_id_resumes_on_the_same_family() {
    let previous = "claude-haiku-4-5-20251001";
    let db = worker_db("w42-retry-alias", "claude", Some(previous)).await;
    set(&db, "enabled_models", r#"{"claude":["claude-haiku-4-5-20251001","claude-sonnet-5"],"codex":null}"#).await;
    // The escalation asks for `sonnet`, whose id (5.5) is off; 5 is on.
    let (model, _) = for_worker(&db, "w42-retry-alias", "p1", "claude", true, Some("sonnet".into()), Some(previous)).await;
    assert_eq!(model.as_deref(), Some("claude-sonnet-5"));
    crate::model_policy::ensure_allowed(&db, "p1", "claude", model.as_deref(), Some(previous), Some("sonnet")).await.unwrap();
    // An effort-only retry names no model: the worker keeps its own.
    let (model, moved) = for_worker(&db, "w42-retry-alias", "p1", "claude", true, Some(previous.into()), Some(previous)).await;
    assert_eq!((model.as_deref(), moved), (Some(previous), None));
}

#[tokio::test]
async fn an_escalation_retry_row_gets_the_clamp() {
    let db = worker_db("w42-retry", "claude", Some("claude-haiku-4-5-20251001")).await;
    set(&db, "enabled_models", r#"{"claude":["claude-haiku-4-5-20251001","claude-sonnet-5"],"codex":null}"#).await;
    super::super::worker::spawned(&db, "c42", "w42-retry", &serde_json::json!({}), EffortSource::WorkerSetting).await;
    super::super::worker::verified(&db, "w42-retry", Verification::Fail).await;
    let closed = super::super::escalate::close_and_read(&db, "w42-retry").await.unwrap();
    let previous = closed.model.clone();
    let (model, _) = for_worker(&db, "w42-retry", "p1", "claude", true, Some("sonnet".into()), previous.as_deref()).await;
    sqlx::query("UPDATE runs SET model = ?, status = 'running' WHERE id = 'w42-retry'").bind(&model).execute(&db).await.unwrap();
    let retry = super::super::escalate::record_retry(&db, &closed.row_id, Some("sonnet")).await.unwrap();
    note_retry(&db, &retry, "w42-retry").await;
    assert_eq!(worker_row(&db, "w42-retry").await, (Some("sonnet".into()), Some("claude-sonnet-5".into()), Some("sonnet→claude-sonnet-5".into())));
    // Nothing remembered: the row is left as it is.
    note_retry(&db, &closed.row_id, "w42-retry").await;
    let failed: Option<String> = sqlx::query_scalar("SELECT clamp FROM routing_decisions WHERE id = ?").bind(&closed.row_id).fetch_one(&db).await.unwrap();
    assert_eq!(failed, None);
}

/// Mark the native Claude source's entry (`default`) as `field` = `value`, as a running
/// scan or a failed sign-in check leaves it.
async fn mark_claude_entry(db: &Db, field: &str, value: &str) {
    sqlx::query("UPDATE settings SET value = json_set(value, ?, ?) WHERE key = 'claude_models_cache_by_account'")
        .bind(format!("$.default.{field}"))
        .bind(value)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_worker_on_a_model_the_catalog_dropped_moves() {
    // Claude: the project default names an Opus the CLI no longer lists; nothing is off by the list.
    let gone = "claude-opus-4-1";
    let db = worker_db("w42-gone", "claude", None).await;
    let (model, moved) = for_worker(&db, "w42-gone", "p1", "claude", true, Some(gone.into()), None).await;
    assert_eq!(model.as_deref(), Some("claude-opus-5-5"), "the newest Opus the catalog lists");
    let moved = moved.expect("moved");
    assert!(moved.not_in_catalog);
    assert_eq!(moved.note(), "[log:info] Model claude-opus-4-1 is no longer in the CLI's model list, so this worker uses claude-opus-5-5.\n");
    assert_eq!(take_clamp("w42-gone").as_deref(), Some("claude-opus-4-1→claude-opus-5-5"));
    // The CLI cannot run it even when the worker ran with it before.
    let (model, _) = for_worker(&db, "w42-gone", "p1", "claude", true, Some(gone.into()), Some(gone)).await;
    assert_eq!(model.as_deref(), Some("claude-opus-5-5"));

    // Codex: a slug the catalog dropped has no position, so the engine's default rule picks.
    let db = crate::commands::response_styles::tests::test_db().await;
    add_account(&db, "codex", "x1", true).await;
    scanned(&db, "codex", &["gpt-a", "gpt-b"], Some("gpt-a")).await;
    insert_worker(&db, "w42-gone-codex", "codex", None).await;
    let (model, moved) = for_worker(&db, "w42-gone-codex", "p1", "codex", true, Some("gpt-gone".into()), None).await;
    assert_eq!((model.as_deref(), moved.as_ref().map(|m| m.reason)), (Some("gpt-a"), Some("engine_default")));
    assert_eq!(take_clamp("w42-gone-codex").as_deref(), Some("gpt-gone→gpt-a"));
}

#[tokio::test]
async fn a_worker_keeps_its_model_until_the_catalog_is_ready() {
    // Codex was never scanned: no proof the slug is gone.
    let db = worker_db("w42-unready", "claude", None).await;
    let (model, moved) = for_worker(&db, "w42-unready", "p1", "codex", true, Some("gpt-gone".into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some("gpt-gone"), None));
    // Claude while a scan runs, then after a sign-in check that could not answer.
    let gone = "claude-opus-4-1";
    mark_claude_entry(&db, "scanning", "elsewhere").await;
    let (model, moved) = for_worker(&db, "w42-unready", "p1", "claude", true, Some(gone.into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some(gone), None), "scanning");
    sqlx::query("UPDATE settings SET value = json_remove(value, '$.default.scanning') WHERE key = 'claude_models_cache_by_account'")
        .execute(&db)
        .await
        .unwrap();
    mark_claude_entry(&db, "check_error", "auth status timed out").await;
    let (model, moved) = for_worker(&db, "w42-unready", "p1", "claude", true, Some(gone.into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some(gone), None), "sign-in not confirmed");
    // No Claude scan at all.
    let db = crate::commands::response_styles::tests::test_db().await;
    insert_worker(&db, "w42-unscanned", "claude", None).await;
    let (model, moved) = for_worker(&db, "w42-unscanned", "p1", "claude", true, Some(gone.into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some(gone), None), "no scan");
}

#[tokio::test]
async fn an_alias_with_no_scan_map_is_not_moved_by_the_catalog() {
    let db = crate::commands::response_styles::tests::test_db().await;
    scanned(&db, "claude", REAL_SCAN, Some("claude-opus-5-5")).await;
    insert_worker(&db, "w42-no-map", "claude", None).await;
    let (model, moved) = for_worker(&db, "w42-no-map", "p1", "claude", true, Some("sonnet".into()), None).await;
    assert_eq!((model.as_deref(), moved), (Some("sonnet"), None), "an alias the scan did not map is not governed");
}

fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let body = &src[src.find(from).unwrap()..];
    &body[..body.find(to).unwrap()]
}

/// The spawns need an AppHandle, so the source is checked: start and resume
/// move a worker after the session check and before the refusal, the start
/// adjusts the effort after resolving it, and both logs get the note.
#[test]
fn start_and_resume_move_a_worker_before_the_check() {
    let start = include_str!("../../commands/runs/start.rs").replace("\r\n", "\n");
    let resume = include_str!("../../commands/runs/resume.rs").replace("\r\n", "\n");
    let net = "crate::runs::routing::runtime_guard::for_worker(";
    for (body, check, logged) in [
        (section(&start, "pub(crate) async fn start_run_inner(", "\n}\n"), "session_selection::checked_model(", "log_buf.lock().await.push_str(&moved.note());"),
        (section(&resume, "pub(crate) async fn resume_run_with(", "\n}\n"), "session_selection::checked_resume_model(", "buf.push_str(&model_moved.as_ref().map(|m| m.note()).unwrap_or_default());"),
    ] {
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("missing {s}"));
        assert_eq!(body.matches(net).count(), 1);
        assert!(at(check) < at(net) && at(net) < at("crate::model_policy::ensure_allowed("));
        assert!(body[at(net)..at("crate::model_policy::ensure_allowed(")].contains("is_worker"), "only a worker moves");
        assert!(body.contains(logged), "{logged}");
    }
    let start = section(&start, "pub(crate) async fn start_run_inner(", "\n}\n");
    assert!(start.find("let effort = resolve_effort(").unwrap() < start.find("runtime_guard::effort_after(model_moved.as_ref(), effort)").unwrap());
}
