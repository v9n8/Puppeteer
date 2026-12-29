use serde_json::json;

use super::super::tests::db;
use super::super::{current_table, diff, setting};
use super::*;
use crate::commands::settings::set_setting;
use crate::model_policy::EnabledModels;
use crate::runs::routing::app_version::with_app_floor;
use crate::runs::routing::policy::v1_table;
use Effort::*;
use Model::*;

fn rung(slug: &str, efforts: &[&str]) -> Rung {
    Rung { slug: slug.into(), efforts: efforts.iter().map(|e| e.to_string()).collect() }
}

fn codex(model: &str, effort: &str) -> CodexTier {
    CodexTier { model: Some(model.into()), effort: effort.into() }
}

fn t(model: Model, effort: Effort) -> Option<Tier> {
    Some(Tier::new(model, effort))
}

/// Every Claude family on; Codex lists gpt-a (medium, high) then gpt-b (no levels listed).
fn all_on() -> ActiveModels {
    ActiveModels {
        claude: Model::ALL.to_vec(),
        codex: vec![rung("gpt-a", &["medium", "high"]), rung("gpt-b", &["low", "medium", "high", "xhigh"])],
        codex_listed: vec!["gpt-a".into(), "gpt-b".into()],
    }
}

/// `save` with a given model list, under the lock as `save` takes it.
async fn save_with(db: &Db, table: serde_json::Value, active: &ActiveModels) -> Result<Saved, String> {
    let submitted = parse_submitted(table)?;
    let _one_at_a_time = super::super::LOCK.lock().await;
    save_locked(db, submitted, active).await
}

async fn reset_with(db: &Db, active: &ActiveModels) -> Result<Reset, String> {
    let _one_at_a_time = super::super::LOCK.lock().await;
    reset_locked(db, active).await
}

fn row<'a>(table: &'a mut [KindRule], kind: &str) -> &'a mut KindRule {
    table.iter_mut().find(|r| r.kind == kind).unwrap()
}

async fn versions(db: &Db) -> Vec<(i64, String)> {
    sqlx::query_as("SELECT version, source FROM routing_policies ORDER BY version").fetch_all(db).await.unwrap()
}

async fn stored(db: &Db, version: i64) -> (String, String, String) {
    sqlx::query_as("SELECT table_json, text, changes_json FROM routing_policies WHERE version = ?")
        .bind(version)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn add(db: &Db, version: i64, source: &str, table: &[KindRule]) {
    sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text, changes_json) VALUES (?, 'c', ?, ?, 'T', '[]')")
        .bind(version)
        .bind(source)
        .bind(serde_json::to_string(table).unwrap())
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_table_comes_with_the_choices_that_are_on() {
    let db = db().await;
    let got = get_with(&db, &all_on()).await.unwrap();
    assert_eq!((got.version, got.source.as_str(), got.auto_update, got.base), (1, "default", true, Some(1)));
    assert_eq!(got.table, v1_table());
    assert_eq!(
        got.options,
        TableOptions { claude: Model::ALL.to_vec(), claude_efforts: Effort::ALL.to_vec(), codex: all_on().codex }
    );
    assert_eq!(got.app_floor.keys().map(String::as_str).collect::<Vec<_>>(), ["implement", "plan", "review"]);
    assert!(got.app_floor.values().all(|f| *f == Tier::new(Opus, Medium)));
    assert_eq!(got.codex_floor, Some(codex("gpt-a", "medium")));
    let wire = serde_json::to_value(&got).unwrap();
    assert_eq!(wire["options"]["claude"], json!(["haiku", "sonnet", "opus"]));
    assert_eq!(wire["options"]["codex"][0], json!({"slug": "gpt-a", "efforts": ["medium", "high"]}));

    // The head of the list off: the floor is the first slug on.
    let head_off = ActiveModels { codex: vec![all_on().codex[1].clone()], ..all_on() };
    assert_eq!(get_with(&db, &head_off).await.unwrap().codex_floor, Some(codex("gpt-b", "medium")));
    // Only Sonnet ids on; only Fable ids on (Opus is not on).
    let only = |ids: &str| ActiveModels::from_parts(&EnabledModels::parse(Some(ids)), &[]);
    let sonnet = get_with(&db, &only(r#"{"claude":["claude-sonnet-5-5"]}"#)).await.unwrap();
    assert_eq!(sonnet.options.claude, [Sonnet]);
    assert!(sonnet.options.codex.is_empty() && sonnet.codex_floor.is_none(), "no Codex list: nothing to offer");
    assert!(get_with(&db, &only(r#"{"claude":["claude-fable-5"]}"#)).await.unwrap().options.claude.is_empty());

    set_setting(&db, AUTO_SETTING, "false").await.unwrap();
    assert!(!get_with(&db, &all_on()).await.unwrap().auto_update);
}

#[tokio::test]
async fn saving_a_changed_table_makes_a_manual_version() {
    let db = db().await;
    set_setting(&db, PROPOSAL_SETTING, r#"{"based_on":1}"#).await.unwrap();
    let mut table = v1_table();
    row(&mut table, "search").tier = t(Haiku, High);
    row(&mut table, "review").codex = Some(codex("gpt-a", "high"));
    row(&mut table, "docs").codex = Some(codex("gpt-b", "xhigh"));

    let saved = save_with(&db, serde_json::to_value(&table).unwrap(), &all_on()).await.unwrap();
    assert_eq!(saved, Saved { version: 2, created: true });
    assert_eq!(versions(&db).await, [(1, "default".into()), (2, "manual".into())]);
    let (table_json, text, changes) = stored(&db, 2).await;
    assert_eq!(serde_json::from_str::<Vec<KindRule>>(&table_json).unwrap(), table);
    assert_eq!(serde_json::from_str::<Vec<Change>>(&changes).unwrap(), diff(&v1_table(), &table));
    assert!(text.contains("- search: haiku / high\n"), "{text}");
    assert_eq!(setting(&db, AUTO_SETTING).await.as_deref(), Some("false"));
    assert_eq!(setting(&db, PROPOSAL_SETTING).await, None);
}

#[tokio::test]
async fn saving_the_same_table_makes_nothing() {
    let db = db().await;
    set_setting(&db, PROPOSAL_SETTING, r#"{"based_on":1}"#).await.unwrap();
    let saved = save_with(&db, serde_json::to_value(v1_table()).unwrap(), &all_on()).await.unwrap();
    assert_eq!(saved, Saved { version: 1, created: false });
    assert_eq!(versions(&db).await.len(), 1);
    assert_eq!(setting(&db, AUTO_SETTING).await, None);
    assert!(setting(&db, PROPOSAL_SETTING).await.is_some());
}

#[test]
fn validation_refuses_a_broken_table() {
    let current = v1_table();
    let active = all_on();
    let refused = |table: Vec<KindRule>, active: &ActiveModels| validate(table, &current, active).unwrap_err();
    let edited = |kind: &str, edit: &dyn Fn(&mut KindRule)| {
        let mut table = v1_table();
        edit(row(&mut table, kind));
        table
    };

    let missing: Vec<KindRule> = v1_table().into_iter().filter(|r| r.kind != "docs").collect();
    assert!(refused(missing, &active).starts_with("routing_kind_missing:docs: "));
    let mut unknown = v1_table();
    unknown.push(KindRule { kind: "deploy".into(), tier: None, floor: None, codex: None, codex_floor: None });
    assert!(refused(unknown, &active).starts_with("routing_kind_unknown:deploy: "));
    let mut duplicate = v1_table();
    duplicate.push(v1_table()[0].clone());
    assert!(refused(duplicate, &active).starts_with("routing_kind_duplicate:search: "));

    let no_haiku = ActiveModels { claude: vec![Sonnet, Opus], ..all_on() };
    assert!(refused(v1_table(), &no_haiku).starts_with("routing_model_off:search: "), "the floor's family is off");
    let no_opus = ActiveModels { claude: vec![Haiku, Sonnet], ..all_on() };
    assert!(refused(v1_table(), &no_opus).starts_with("routing_model_off:implement: "), "the tier's family is off");
    let below = edited("docs", &|r| r.tier = t(Haiku, High));
    assert!(refused(below, &active).starts_with("routing_below_floor:docs: "));
    let slug_off = edited("implement", &|r| r.codex = Some(codex("gpt-z", "medium")));
    assert!(refused(slug_off, &active).starts_with("routing_codex_off:implement: "));
    let effort = edited("implement", &|r| r.codex = Some(codex("gpt-a", "low")));
    assert!(refused(effort, &active).starts_with("routing_codex_effort:implement: "));

    // Allowed: a Codex tier on any kind, a tier below the app floor, no tier at all.
    let mut fine = edited("search", &|r| r.codex = Some(codex("gpt-b", "xhigh")));
    row(&mut fine, "implement").tier = t(Sonnet, Medium);
    row(&mut fine, "plan").tier = None;
    assert_eq!(validate(fine.clone(), &current, &active), Ok(fine));
}

#[test]
fn an_unknown_codex_list_accepts_only_unchanged_codex_cells() {
    let unknown = ActiveModels { claude: Model::ALL.to_vec(), ..ActiveModels::default() };
    let mut current = v1_table();
    row(&mut current, "implement").codex = Some(codex("gpt-old", "medium"));
    assert_eq!(validate(current.clone(), &current, &unknown), Ok(current.clone()));
    let mut changed = current.clone();
    row(&mut changed, "implement").codex = Some(codex("gpt-old", "high"));
    assert!(validate(changed, &current, &unknown).unwrap_err().starts_with("routing_codex_off:implement: "));
    let mut added = current.clone();
    row(&mut added, "search").codex = Some(codex("gpt-old", "medium"));
    assert!(validate(added, &current, &unknown).unwrap_err().starts_with("routing_codex_off:search: "));
}

#[tokio::test]
async fn a_refused_save_writes_nothing() {
    let db = db().await;
    set_setting(&db, PROPOSAL_SETTING, r#"{"based_on":1}"#).await.unwrap();
    let mut xhigh = serde_json::to_value(v1_table()).unwrap();
    xhigh[0]["tier"]["effort"] = json!("xhigh");
    let missing = serde_json::to_value(&v1_table()[1..]).unwrap();
    let no_haiku = ActiveModels { claude: vec![Sonnet, Opus], ..all_on() };
    for (table, active, code) in [
        (xhigh, all_on(), "routing_table_invalid: "),
        (json!({"not": "a list"}), all_on(), "routing_table_invalid: "),
        (missing, all_on(), "routing_kind_missing:search: "),
        (serde_json::to_value(v1_table()).unwrap(), no_haiku, "routing_model_off:search: "),
    ] {
        let err = save_with(&db, table, &active).await.unwrap_err();
        assert!(err.starts_with(code), "{err}");
    }
    assert_eq!(versions(&db).await.len(), 1);
    assert_eq!(setting(&db, AUTO_SETTING).await, None);
    assert!(setting(&db, PROPOSAL_SETTING).await.is_some());
}

#[tokio::test]
async fn row_order_does_not_count_as_a_change() {
    let db = db().await;
    let mut reversed = v1_table();
    reversed.reverse();
    assert_eq!(save_with(&db, serde_json::to_value(&reversed).unwrap(), &all_on()).await, Ok(Saved { version: 1, created: false }));

    row(&mut reversed, "search").tier = t(Haiku, High);
    assert_eq!(save_with(&db, serde_json::to_value(&reversed).unwrap(), &all_on()).await, Ok(Saved { version: 2, created: true }));
    let mut ordered = v1_table();
    row(&mut ordered, "search").tier = t(Haiku, High);
    let (table_json, text, _) = stored(&db, 2).await;
    assert_eq!(serde_json::from_str::<Vec<KindRule>>(&table_json).unwrap(), ordered, "stored in the current order");
    assert_eq!(text, policy::policy_text(2, &ordered, &Model::ALL));
}

#[tokio::test]
async fn reset_takes_the_newest_app_made_table() {
    let db = db().await;
    let (app_table, _) = with_app_floor(&v1_table());
    let mut auto_table = app_table.clone();
    row(&mut auto_table, "test").tier = t(Sonnet, High);
    let mut mine = v1_table();
    row(&mut mine, "search").tier = t(Haiku, Low);
    add(&db, 2, "app", &app_table).await;
    add(&db, 3, "auto", &auto_table).await;
    for (version, source) in [(4, "manual"), (5, "revert"), (6, "model_off"), (7, "reset")] {
        add(&db, version, source, &mine).await;
    }
    set_setting(&db, AUTO_SETTING, "false").await.unwrap();
    set_setting(&db, PROPOSAL_SETTING, r#"{"based_on":7}"#).await.unwrap();
    let got = get_with(&db, &all_on()).await.unwrap();
    assert_eq!((got.version, got.source.as_str(), &got.table, got.base), (7, "reset", &mine, Some(3)), "the highest version");

    let reset = reset_with(&db, &all_on()).await.unwrap();
    assert_eq!(reset, Reset { version: 8, created: true, adjusted: vec![] });
    assert_eq!(current_table(&db).await.unwrap(), (8, auto_table.clone()));
    assert_eq!(versions(&db).await.last(), Some(&(8, "reset".to_string())));
    let (_, _, changes) = stored(&db, 8).await;
    assert_eq!(serde_json::from_str::<Vec<Change>>(&changes).unwrap(), diff(&mine, &auto_table));
    assert_eq!(setting(&db, AUTO_SETTING).await.as_deref(), Some("true"));
    assert_eq!(setting(&db, PROPOSAL_SETTING).await, None);
}

#[tokio::test]
async fn reset_moves_the_app_table_off_models_that_are_off() {
    let db = db().await;
    let enabled = r#"{"claude":["claude-haiku-4-5","claude-sonnet-5-5"],"codex":null}"#;
    set_setting(&db, crate::model_policy::SETTING, enabled).await.unwrap();

    let reset = reset(&db).await.unwrap();
    assert_eq!((reset.version, reset.created), (2, true));
    let moved: Vec<_> = reset.adjusted.iter().map(|c| (c.kind.as_str(), c.from, c.to)).collect();
    let opus_to_sonnet = (t(Opus, Medium), t(Sonnet, Medium));
    assert_eq!(
        moved,
        [
            ("implement", opus_to_sonnet.0, opus_to_sonnet.1),
            ("review", opus_to_sonnet.0, opus_to_sonnet.1),
            ("plan", opus_to_sonnet.0, opus_to_sonnet.1)
        ]
    );
    let (table_json, text, _) = stored(&db, 2).await;
    assert!(!table_json.contains("opus"), "{table_json}");
    assert!(text.contains("Steps: model haiku < sonnet; effort low"), "{text}");
    assert_eq!(versions(&db).await.last(), Some(&(2, "reset".to_string())));
}

#[tokio::test]
async fn reset_on_the_app_table_makes_no_version_but_turns_updates_on() {
    let db = db().await;
    set_setting(&db, AUTO_SETTING, "false").await.unwrap();
    set_setting(&db, PROPOSAL_SETTING, r#"{"based_on":1}"#).await.unwrap();
    assert_eq!(reset_with(&db, &all_on()).await, Ok(Reset { version: 1, created: false, adjusted: vec![] }));
    assert_eq!(versions(&db).await.len(), 1);
    assert_eq!(setting(&db, AUTO_SETTING).await.as_deref(), Some("true"));
    assert_eq!(setting(&db, PROPOSAL_SETTING).await, None);
}

/// The model list is read under the routing lock, so a writer that holds the
/// lock (as a model list save may) and turns a model off is seen by a save or
/// reset that waited for it.
#[tokio::test]
async fn a_save_or_reset_waiting_for_the_lock_reads_the_model_list_after_it() {
    let db = db().await;
    let opus_off = r#"{"claude":["claude-haiku-4-5","claude-sonnet-5-5"],"codex":null}"#;
    let held = super::super::LOCK.lock().await;
    let saving = tokio::spawn({
        let db = db.clone();
        async move { save(&db, serde_json::to_value(v1_table()).unwrap()).await }
    });
    let resetting = tokio::spawn({
        let db = db.clone();
        async move { reset(&db).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    set_setting(&db, crate::model_policy::SETTING, opus_off).await.unwrap();
    drop(held);
    let saved = saving.await.unwrap();
    assert!(saved.as_ref().is_err_and(|e| e.starts_with("routing_model_off:implement: ")), "{saved:?}");
    let reset = resetting.await.unwrap().unwrap();
    assert!(reset.created && reset.adjusted.iter().all(|c| c.to.is_some_and(|t| t.model != Opus)), "{reset:?}");
}

/// `v1_table` with review's Codex tier and Codex floor set.
fn review_codex(cell: Option<CodexTier>, floor: Option<CodexTier>) -> Vec<KindRule> {
    let mut table = v1_table();
    let review = row(&mut table, "review");
    (review.codex, review.codex_floor) = (cell, floor);
    table
}

/// A Codex floor left on a row whose Codex cell was cleared is dropped, not
/// refused: the UI sends the whole row back. Dropped, the table equals the
/// current one, so no version is made.
#[tokio::test]
async fn a_codex_floor_without_a_codex_tier_is_dropped() {
    let stale = review_codex(None, Some(codex("gpt-a", "high")));
    let saved = validate(stale, &v1_table(), &all_on()).unwrap();
    assert_eq!(saved, v1_table());
    assert!(saved.iter().all(|r| r.codex_floor.is_none()));

    let db = db().await;
    let stale = review_codex(None, Some(codex("gpt-a", "high")));
    assert_eq!(save_with(&db, serde_json::to_value(&stale).unwrap(), &all_on()).await, Ok(Saved { version: 1, created: false }));
    assert_eq!(versions(&db).await.len(), 1);
}

#[test]
fn a_codex_tier_below_its_codex_floor_is_refused() {
    let check = |cell: CodexTier, floor: CodexTier| {
        let table = review_codex(Some(cell), Some(floor));
        validate(table.clone(), &v1_table(), &all_on()).map(|saved| assert_eq!(saved, table))
    };
    assert_eq!(
        check(codex("gpt-a", "medium"), codex("gpt-a", "high")),
        Err("routing_codex_below_floor:review: The review row's Codex tier gpt-a / medium is below its Codex floor gpt-a / high.".into())
    );
    let err = check(codex("gpt-b", "xhigh"), codex("gpt-a", "medium")).unwrap_err();
    assert!(err.starts_with("routing_codex_below_floor:review: "), "model first: {err}");
    assert_eq!(check(codex("gpt-a", "medium"), codex("gpt-b", "xhigh")), Ok(()), "a stronger model");
    assert_eq!(check(codex("gpt-a", "high"), codex("gpt-a", "high")), Ok(()), "at the floor");
}

#[test]
fn a_codex_floor_on_a_slug_off_is_refused() {
    let table = review_codex(Some(codex("gpt-a", "medium")), Some(codex("gpt-z", "medium")));
    assert_eq!(
        validate(table, &v1_table(), &all_on()),
        Err("routing_codex_off:review: The review row's Codex floor model gpt-z is turned off in Settings › Model or not listed.".into())
    );
}

#[test]
fn a_codex_floor_effort_the_slug_lacks_is_refused() {
    let table = review_codex(Some(codex("gpt-a", "medium")), Some(codex("gpt-a", "low")));
    assert_eq!(
        validate(table, &v1_table(), &all_on()),
        Err("routing_codex_effort:review: The review row's Codex floor model gpt-a does not take effort low.".into())
    );
}

/// An unknown live list cannot check a floor: one the row already had stays,
/// any other is refused, and none is compared.
#[test]
fn an_unknown_codex_list_accepts_only_an_unchanged_codex_floor() {
    let unknown = ActiveModels { claude: Model::ALL.to_vec(), ..ActiveModels::default() };
    let current = review_codex(Some(codex("gpt-old", "medium")), Some(codex("gpt-older", "high")));
    assert_eq!(validate(current.clone(), &current, &unknown), Ok(current.clone()));
    let changed = review_codex(Some(codex("gpt-old", "medium")), Some(codex("gpt-older", "medium")));
    assert!(validate(changed, &current, &unknown).unwrap_err().starts_with("routing_codex_off:review: "));
}

/// Each row's Codex floor reaches the UI inside `table`; the payload's own
/// `codex_floor` is still the app's Codex floor.
#[tokio::test]
async fn the_table_rows_carry_their_codex_floor() {
    let db = db().await;
    let table = review_codex(Some(codex("gpt-b", "high")), Some(codex("gpt-b", "low")));
    add(&db, 2, "manual", &table).await;
    let got = get_with(&db, &all_on()).await.unwrap();
    assert_eq!(row(&mut got.table.clone(), "review").codex_floor, Some(codex("gpt-b", "low")));
    assert_eq!(got.codex_floor, Some(codex("gpt-a", "medium")));
    let wire = serde_json::to_value(&got).unwrap();
    let review = wire["table"].as_array().unwrap().iter().find(|r| r["kind"] == "review").unwrap().clone();
    assert_eq!(review["codex_floor"], json!({"model": "gpt-b", "effort": "low"}));
    assert!(wire["table"][0].get("codex_floor").is_none(), "absent when none");
}

fn effort_only(effort: &str) -> CodexTier {
    CodexTier { model: None, effort: effort.into() }
}

/// An effort-only cell names no model, so nothing is off and the list need not
/// be known; its Codex floor (and a floor naming no model) is dropped.
#[test]
fn an_effort_only_cell_saves_and_drops_its_codex_floor() {
    let unknown = ActiveModels { claude: Model::ALL.to_vec(), ..ActiveModels::default() };
    for active in [all_on(), unknown] {
        let mut table = v1_table();
        row(&mut table, "search").codex = Some(effort_only("low"));
        row(&mut table, "implement").codex = Some(effort_only("xhigh"));
        assert_eq!(validate(table.clone(), &v1_table(), &active), Ok(table.clone()), "{active:?}");

        let mut floored = table.clone();
        row(&mut floored, "search").codex_floor = Some(codex("gpt-b", "low"));
        row(&mut floored, "implement").codex_floor = Some(effort_only("low"));
        assert_eq!(validate(floored, &v1_table(), &active), Ok(table), "{active:?}");
    }
    let mut table = v1_table();
    let review = row(&mut table, "review");
    (review.codex, review.codex_floor) = (Some(codex("gpt-b", "high")), Some(effort_only("low")));
    let saved = validate(table, &v1_table(), &all_on()).unwrap();
    assert_eq!(saved.iter().find(|r| r.kind == "review").unwrap().codex_floor, None, "a floor names a slug");
}

#[test]
fn an_effort_only_cell_with_an_unknown_effort_is_refused() {
    let mut table = v1_table();
    row(&mut table, "search").codex = Some(effort_only("minimal"));
    assert!(validate(table, &v1_table(), &all_on()).unwrap_err().starts_with("routing_codex_effort:search: "));
}
