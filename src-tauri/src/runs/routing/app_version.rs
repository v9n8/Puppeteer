//! The one policy version the app itself makes (`source = 'app'`).
//! A stored version is never edited (a resume reads its bytes back,
//! [`super::policy`]), so the new floors and rules 5–6 arrive as a new version
//! built from the current table, once, at startup.
//!
//! "Once" = a `source = 'app'` row exists, not "the table still has the old
//! floors": the content rule would undo a later "Go back to this version" at
//! every startup.
//!
//! The Codex section arrives the same way, once = no version's
//! table has one yet. It needs the live Codex list (its floor is the head of
//! it), so with no list it waits for a later startup.
//!
//! Each Codex cell's Codex floor arrives the same way too: a version where
//! every cell without a floor gets one at the cell (what the cell meant until
//! the floor was stored: never lower than listed), once = some version's
//! table has a `codex_floor`. It needs no Codex list, so it never waits.
//!
//! The Codex text's `task_name` and `Verdict:` rules arrive the
//! same way too: a version with the current table and no change, once = some
//! version's Codex text names `task_name`. A table with no Codex section has
//! no Codex text, so it waits for one; a version made later from this code
//! already has the rules.
//!
//! The light Codex tier on `search` / `docs` (so their sub-agents do not run at
//! the session's effort) arrives the same way too: each such kind with no Codex
//! tier gets an effort-only cell (the session's model, [`codex_ladder::light`])
//! and no Codex floor, once = the `routing.codex_light_seeded` setting, set
//! when the seed ran or found both cells filled. Cells seeded before on the
//! head's slug go effort only once more ([`effort_only`]). Not a table rule: a
//! table cannot tell "the user emptied the cell" from "never seeded", and a
//! revert must not bring the seed back. It needs the list and a table with a
//! Codex section (it never starts one, so the floor kinds keep their seed),
//! else it waits for a later startup.

use super::codex_ladder::{self, Rung};
use super::policy::{CodexTier, KindRule};
use super::tier::{Effort, Model, Tier};
use super::update::{self, Change, CodexFloorMove, CodexMove};
use crate::db::Db;

mod effort_only;

/// The kinds whose work must not drop below Opus. Accepted cost:
/// they can no longer step down on their own.
pub(super) const FLOOR_KINDS: [&str; 3] = ["implement", "review", "plan"];

/// The kinds that only look things up: their Codex tier is the light one.
pub(super) const LIGHT_KINDS: [&str; 2] = ["search", "docs"];

/// Set once the light Codex tier was seeded (or found filled); internal, not portable.
const LIGHT_SETTING: &str = "routing.codex_light_seeded";

pub(super) fn app_floor() -> Tier {
    Tier::new(Model::Opus, Effort::Medium)
}

/// Pure: `table` with the app floor on [`FLOOR_KINDS`] and their tier raised
/// to it when below, and one change per kind that moved. A floor or tier
/// already at or above it stays; a kind with no tier keeps none.
pub fn with_app_floor(table: &[KindRule]) -> (Vec<KindRule>, Vec<Change>) {
    let floor = app_floor();
    let raise = |t: Option<Tier>| t.map(|t| if update::at_or_above(t, Some(floor)) { t } else { floor });
    let mut changes = Vec::new();
    let table = table
        .iter()
        .map(|rule| {
            if !FLOOR_KINDS.contains(&rule.kind.as_str()) {
                return rule.clone();
            }
            let next = KindRule { tier: raise(rule.tier), floor: raise(rule.floor).or(Some(floor)), ..rule.clone() };
            if next != *rule {
                changes.push(Change { kind: rule.kind.clone(), from: rule.tier, to: next.tier, basis: None, floor: next.floor, codex: None, cost: None, held: None });
            }
            next
        })
        .collect();
    (table, changes)
}

/// Pure: `table` with a Codex tier at the app's Codex floor on the
/// [`FLOOR_KINDS`] that have none, its Codex floor at the same tier, and one
/// change per kind seeded. Nothing when `list` gives no floor.
pub fn with_codex_floor(table: &[KindRule], list: &[Rung]) -> (Vec<KindRule>, Vec<Change>) {
    let Some((model, effort)) = codex_ladder::floor(list) else { return (table.to_vec(), Vec::new()) };
    let seed = CodexTier { model: Some(model), effort };
    let mut changes = Vec::new();
    let table = table
        .iter()
        .map(|rule| {
            if !FLOOR_KINDS.contains(&rule.kind.as_str()) || rule.codex.is_some() {
                return rule.clone();
            }
            let floor = Some(CodexFloorMove { from: None, to: Some(seed.clone()) });
            let codex = Some(CodexMove { from: None, to: Some(seed.clone()), floor });
            changes.push(Change { kind: rule.kind.clone(), from: None, to: None, basis: None, floor: None, codex, cost: None, held: None });
            KindRule { codex: Some(seed.clone()), codex_floor: Some(seed.clone()), ..rule.clone() }
        })
        .collect();
    (table, changes)
}

/// Pure: `table` with a Codex floor at the Codex tier on each kind that has a
/// Codex tier and no Codex floor, and one change per kind (the Codex tier stays:
/// `from == to`).
pub fn with_codex_floor_from_cell(table: &[KindRule]) -> (Vec<KindRule>, Vec<Change>) {
    let mut changes = Vec::new();
    let table = table
        .iter()
        .map(|rule| {
            // Effort only has no slug to be a floor.
            let (Some(cell), None) = (rule.codex.as_ref().filter(|c| c.model.is_some()), &rule.codex_floor) else { return rule.clone() };
            let floor = Some(CodexFloorMove { from: None, to: Some(cell.clone()) });
            let codex = Some(CodexMove { from: Some(cell.clone()), to: Some(cell.clone()), floor });
            changes.push(Change { kind: rule.kind.clone(), from: None, to: None, basis: None, floor: None, codex, cost: None, held: None });
            KindRule { codex_floor: Some(cell.clone()), ..rule.clone() }
        })
        .collect();
    (table, changes)
}

/// Pure: `table` with the light Codex tier (effort only, no Codex floor) on
/// the [`LIGHT_KINDS`] that have no Codex tier, and one change per kind
/// seeded. Nothing when `list` gives no tier.
pub fn with_light_codex_tier(table: &[KindRule], list: &[Rung]) -> (Vec<KindRule>, Vec<Change>) {
    let Some(effort) = codex_ladder::light(list) else { return (table.to_vec(), Vec::new()) };
    let seed = CodexTier { model: None, effort };
    let mut changes = Vec::new();
    let table = table
        .iter()
        .map(|rule| {
            if !LIGHT_KINDS.contains(&rule.kind.as_str()) || rule.codex.is_some() {
                return rule.clone();
            }
            let codex = Some(CodexMove { from: None, to: Some(seed.clone()), floor: None });
            changes.push(Change { kind: rule.kind.clone(), from: None, to: None, basis: None, floor: None, codex, cost: None, held: None });
            KindRule { codex: Some(seed.clone()), ..rule.clone() }
        })
        .collect();
    (table, changes)
}

/// Each seeded Codex move into the kind's app floor change, or a change of its own.
fn merge_codex(changes: &mut Vec<Change>, seeded: Vec<Change>) {
    for seed in seeded {
        match changes.iter_mut().find(|c| c.kind == seed.kind) {
            Some(change) => change.codex = seed.codex,
            None => changes.push(seed),
        }
    }
}

async fn exists(db: &Db, query: &str) -> Result<bool, String> {
    sqlx::query_scalar(query).fetch_one(db).await.map_err(|e| e.to_string())
}

async fn light_seeded(db: &Db) -> Result<bool, String> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM settings WHERE key = ?)")
        .bind(LIGHT_SETTING)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
}

/// Make the app version when none exists yet, a Codex section when no
/// version has one and the live Codex list is known, the Codex floors when no
/// version has one, the Codex text's newer rules when no version has them, or
/// the light Codex tier (or its move to effort only) when not made yet;
/// returns the version made.
/// The user hears of it like an automatic update (the pending notice).
pub async fn ensure_app_version(db: &Db) -> Result<Option<i64>, String> {
    let list = Rung::from_options(&crate::commands::models::active_discovered_models(db).await);
    ensure_with(db, &list).await
}

async fn ensure_with(db: &Db, list: &[Rung]) -> Result<Option<i64>, String> {
    let _one_at_a_time = update::LOCK.lock().await;
    let floors_made = exists(db, "SELECT EXISTS (SELECT 1 FROM routing_policies WHERE source = 'app')").await?;
    // `codex` is written only for a kind that has a Codex tier.
    let codex_made = exists(db, r#"SELECT EXISTS (SELECT 1 FROM routing_policies WHERE table_json LIKE '%"codex":%')"#).await?;
    let codex_rules_made = exists(db, "SELECT EXISTS (SELECT 1 FROM routing_policies WHERE codex_text LIKE '%task_name%')").await?;
    // Written only for a kind with a Codex floor; `"codex":` above does not match it.
    let codex_floor_made = exists(db, r#"SELECT EXISTS (SELECT 1 FROM routing_policies WHERE table_json LIKE '%"codex_floor":%')"#).await?;
    let light_made = light_seeded(db).await?;
    let effort_only_made = effort_only::done(db).await?;
    if floors_made && codex_made && codex_rules_made && codex_floor_made && light_made && effort_only_made {
        return Ok(None);
    }
    let (_, current) = update::current_table(db).await?;
    let (table, mut changes) = if floors_made { (current, Vec::new()) } else { with_app_floor(&current) };
    let (table, seeded) = if codex_made { (table, Vec::new()) } else { with_codex_floor(&table, list) };
    // A cell seeded just above already has its floor, so a fresh install makes one version.
    let (table, floored) = if codex_floor_made { (table, Vec::new()) } else { with_codex_floor_from_cell(&table) };
    // Only into a Codex section that exists (seeded just above or before).
    let light_due = !light_made && table.iter().any(|rule| rule.codex.is_some()) && codex_ladder::light(list).is_some();
    let (table, light) = if light_due { with_light_codex_tier(&table, list) } else { (table, Vec::new()) };
    // Only cells seeded before this call: a seed made just above is effort only already.
    let effort_only_due = light_made && !effort_only_made;
    let (table, converted) = if effort_only_due { effort_only::with_light_effort_only(&table) } else { (table, Vec::new()) };
    let codex_rules_due = !codex_rules_made && table.iter().any(|rule| rule.codex.is_some());
    if floors_made && seeded.is_empty() && floored.is_empty() && light.is_empty() && converted.is_empty() && !codex_rules_due {
        if light_due {
            // Both cells were filled already: nothing to seed, ever.
            crate::commands::settings::set_setting(db, LIGHT_SETTING, "1").await?;
        }
        if light_due || effort_only_due {
            effort_only::mark(db).await?;
        }
        return Ok(None);
    }
    merge_codex(&mut changes, seeded);
    merge_codex(&mut changes, floored);
    merge_codex(&mut changes, light);
    merge_codex(&mut changes, converted);
    // The first one is made even with no floor to move: it brings rules 5–6.
    let version = update::create_version(db, "app", &table, &changes).await?;
    crate::commands::settings::set_setting(db, update::NOTICE_SETTING, &version.to_string()).await?;
    if light_due {
        crate::commands::settings::set_setting(db, LIGHT_SETTING, "1").await?;
    }
    if light_due || effort_only_due {
        effort_only::mark(db).await?;
    }
    Ok(Some(version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::routing::policy::{self, v1_table};
    use Effort::*;
    use Model::*;

    pub(super) async fn db() -> Db {
        let db = policy::tests::db().await;
        policy::ensure_seeded(&db).await.unwrap();
        db
    }

    pub(super) async fn versions(db: &Db) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT version, source FROM routing_policies ORDER BY version").fetch_all(db).await.unwrap()
    }

    pub(super) async fn table_of(db: &Db, version: i64) -> Vec<KindRule> {
        let json: String =
            sqlx::query_scalar("SELECT table_json FROM routing_policies WHERE version = ?").bind(version).fetch_one(db).await.unwrap();
        serde_json::from_str(&json).unwrap()
    }

    pub(super) fn rule<'a>(table: &'a [KindRule], kind: &str) -> &'a KindRule {
        table.iter().find(|r| r.kind == kind).unwrap()
    }

    /// From the seeded version 1, one `app` version with the new
    /// floors, a notice, and nothing more on a second startup.
    #[tokio::test]
    async fn the_app_version_raises_the_floors_once() {
        let db = db().await;
        assert_eq!(ensure_app_version(&db).await.unwrap(), Some(2));
        assert_eq!(versions(&db).await, vec![(1, "default".into()), (2, "app".into())]);
        let v1 = v1_table();
        let v2 = table_of(&db, 2).await;
        for kind in FLOOR_KINDS {
            assert_eq!(rule(&v2, kind).floor, Some(Tier::new(Opus, Medium)), "{kind}");
            assert_eq!(rule(&v2, kind).tier, rule(&v1, kind).tier, "{kind} was on opus/medium already");
        }
        for kind in ["search", "docs", "test", "other"] {
            assert_eq!(rule(&v2, kind), rule(&v1, kind), "{kind} unchanged");
        }
        let text = policy::text_of(&db, 2).await.unwrap();
        assert!(text.contains("implement, review, plan: opus / medium"), "{text}");
        assert!(text.contains("Verdict: PASS"));
        assert_eq!(policy::current(&db).await.map(|(v, _)| v), Some(2), "new sessions bind to it");

        let notice = update::take_notice(&db).await.unwrap().unwrap();
        assert_eq!(notice.version, 2);
        let floor = Some(Tier::new(Opus, Medium));
        let tier = Some(Tier::new(Opus, Medium));
        assert_eq!(
            notice.changes,
            FLOOR_KINDS.map(|kind| Change { kind: kind.into(), from: tier, to: tier, basis: None, floor, codex: None, cost: None, held: None }).to_vec()
        );

        // A second startup.
        assert_eq!(ensure_app_version(&db).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 2);
        assert_eq!(update::take_notice(&db).await.unwrap(), None);
    }

    /// A kind stepped below the new floor is raised to it; a revert after the
    /// app version is kept at the next startup.
    #[tokio::test]
    async fn a_tier_below_the_floor_is_raised_and_a_revert_is_kept() {
        let db = db().await;
        let mut lowered = v1_table();
        lowered.iter_mut().find(|r| r.kind == "implement").unwrap().tier = Some(Tier::new(Sonnet, Low));
        lowered.iter_mut().find(|r| r.kind == "review").unwrap().tier = Some(Tier::new(Opus, High));
        sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text) VALUES (2, 'c', 'auto', ?, 'V2')")
            .bind(serde_json::to_string(&lowered).unwrap())
            .execute(&db)
            .await
            .unwrap();

        assert_eq!(ensure_app_version(&db).await.unwrap(), Some(3));
        let v3 = table_of(&db, 3).await;
        assert_eq!(rule(&v3, "implement").tier, Some(Tier::new(Opus, Medium)), "raised");
        assert_eq!(rule(&v3, "review").tier, Some(Tier::new(Opus, High)), "above the floor: kept");
        let text = policy::text_of(&db, 3).await.unwrap();
        assert!(text.contains("- implement: opus / medium\n") && text.contains("- review: opus / high\n"), "{text}");

        update::revert(&db, 1).await.unwrap();
        assert_eq!(ensure_app_version(&db).await.unwrap(), None, "the user went back: no new app version");
        assert_eq!(versions(&db).await.last(), Some(&(4, "revert".to_string())));
    }

    pub(super) fn list() -> Vec<Rung> {
        let all = ["low", "medium", "high", "xhigh"].map(String::from).to_vec();
        vec![Rung { slug: "gpt-head".into(), efforts: all.clone() }, Rung { slug: "gpt-mini".into(), efforts: all }]
    }

    fn codex_of(table: &[KindRule]) -> Vec<(&str, Option<&CodexTier>)> {
        table.iter().map(|r| (r.kind.as_str(), r.codex.as_ref())).collect()
    }

    /// On a first startup with the Codex list known, the one app
    /// version also seeds `implement` / `review` / `plan` at the app's Codex floor
    /// (the head at `medium`), with its Codex text; nothing more after.
    #[tokio::test]
    async fn the_app_version_seeds_the_codex_floor_once() {
        let db = db().await;
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), Some(2));
        let v2 = table_of(&db, 2).await;
        let head = CodexTier { model: Some("gpt-head".into()), effort: "medium".into() };
        for kind in FLOOR_KINDS {
            assert_eq!(rule(&v2, kind).codex.as_ref(), Some(&head), "{kind}");
            assert_eq!(rule(&v2, kind).codex_floor.as_ref(), Some(&head), "{kind}: its Codex floor is the seeded cell");
            assert_eq!(rule(&v2, kind).floor, Some(Tier::new(Opus, Medium)), "{kind}");
        }
        let light = CodexTier { model: None, effort: "low".into() };
        for kind in LIGHT_KINDS {
            assert_eq!((rule(&v2, kind).codex.as_ref(), rule(&v2, kind).codex_floor.as_ref()), (Some(&light), None), "{kind}: effort only");
        }
        let seeded = |k: &&str| FLOOR_KINDS.contains(k) || LIGHT_KINDS.contains(k);
        assert!(codex_of(&v2).iter().filter(|(k, _)| !seeded(k)).all(|(_, c)| c.is_none()));
        let codex_text = policy::codex_text_of(&db, 2).await.unwrap();
        assert!(codex_text.contains("- implement: gpt-head / medium (minimum gpt-head / medium)\n"), "{codex_text}");
        assert!(policy::text_of(&db, 2).await.unwrap().contains("7. For a Codex worker"));
        let notice = update::take_notice(&db).await.unwrap().unwrap();
        let implement = notice.changes.iter().find(|c| c.kind == "implement").unwrap();
        assert_eq!((implement.floor, implement.codex.clone()), (
            Some(Tier::new(Opus, Medium)),
            Some(CodexMove { from: None, to: Some(head.clone()), floor: Some(CodexFloorMove { from: None, to: Some(head) }) })
        ));
        assert_eq!(notice.changes.len(), 5, "one change per kind");
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 2);
    }

    /// With no Codex list the floors come first; the Codex section waits for a
    /// startup that knows the list, then comes once; a revert to a version
    /// without it is kept.
    #[tokio::test]
    async fn the_codex_section_waits_for_the_list_and_comes_once() {
        let db = db().await;
        assert_eq!(ensure_with(&db, &[]).await.unwrap(), Some(2));
        assert!(codex_of(&table_of(&db, 2).await).iter().all(|(_, c)| c.is_none()));
        assert_eq!(policy::codex_text_of(&db, 2).await, None);
        assert_eq!(ensure_with(&db, &[]).await.unwrap(), None, "still no list: retried later");
        update::take_notice(&db).await.unwrap();

        assert_eq!(ensure_with(&db, &list()).await.unwrap(), Some(3));
        assert_eq!(versions(&db).await.last(), Some(&(3, "app".to_string())));
        let (v2, v3) = (table_of(&db, 2).await, table_of(&db, 3).await);
        for kind in FLOOR_KINDS {
            assert_eq!(rule(&v3, kind).floor, rule(&v2, kind).floor, "{kind}: floors kept");
            assert!(rule(&v3, kind).codex.is_some(), "{kind}");
        }
        let changes = update::take_notice(&db).await.unwrap().unwrap().changes;
        assert!(changes.iter().all(|c| c.codex.is_some() && c.from.is_none() && c.floor.is_none()), "only the Codex section");

        update::revert(&db, 2).await.unwrap();
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None, "the user went back: no new Codex section");
        assert_eq!(versions(&db).await.len(), 4);
    }

    /// An install whose Codex text predates the `task_name` and
    /// `Verdict:` rules gets them in one `app` version of the same table, with
    /// no change; not again on the next startup, and a later version with an
    /// older text (a revert made by an older build) is kept.
    #[tokio::test]
    async fn the_codex_rules_reach_an_older_codex_text_once() {
        let db = db().await;
        // The light tier has a test of its own; here it is done already.
        crate::commands::settings::set_setting(&db, LIGHT_SETTING, "1").await.unwrap();
        let (floors, _) = with_app_floor(&v1_table());
        let (table, _) = with_codex_floor(&floors, &list());
        let old_text = |version: i64, source: &'static str| {
            sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text, codex_text) VALUES (?, 'c', ?, ?, 'V', 'OLD CODEX')")
                .bind(version)
                .bind(source)
                .bind(serde_json::to_string(&table).unwrap())
                .execute(&db)
        };
        old_text(2, "app").await.unwrap();
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), Some(3));
        assert_eq!(versions(&db).await.last(), Some(&(3, "app".to_string())));
        assert_eq!(table_of(&db, 3).await, table, "same table");
        let codex_text = policy::codex_text_of(&db, 3).await.unwrap();
        assert!(codex_text.contains("`review_auth_diff`") && codex_text.contains("`Verdict: PASS`"), "{codex_text}");
        assert_eq!(update::take_notice(&db).await.unwrap().unwrap().changes, Vec::<Change>::new());

        // A second startup.
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None);
        // A newer version with the old text (an older build's revert): kept.
        old_text(4, "revert").await.unwrap();
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None, "the user went back: no new version");
        assert_eq!(versions(&db).await.len(), 4);
    }

    async fn texts(db: &Db) -> Vec<(String, Option<String>)> {
        sqlx::query_as("SELECT text, codex_text FROM routing_policies ORDER BY version").fetch_all(db).await.unwrap()
    }

    /// A table whose Codex cells predate the Codex floor (a dev database:
    /// `implement` / `review` / `plan` on one slug, no floor) gets one `app`
    /// version with each floor at its cell, with no Codex list needed; never
    /// again, even after going back to a version without floors.
    #[tokio::test]
    async fn old_codex_cells_get_their_codex_floor_once() {
        let db = db().await;
        // The light tier has a test of its own; here it is done already.
        crate::commands::settings::set_setting(&db, LIGHT_SETTING, "1").await.unwrap();
        let astra = CodexTier { model: Some("gpt-6.3-astra".into()), effort: "medium".into() };
        let (mut old, _) = with_app_floor(&v1_table());
        for rule in old.iter_mut().filter(|r| FLOOR_KINDS.contains(&r.kind.as_str())) {
            rule.codex = Some(astra.clone());
        }
        let codex_text = policy::codex_policy_text(2, &old).unwrap();
        sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text, codex_text) VALUES (2, 'c', 'app', ?, 'V2', ?)")
            .bind(serde_json::to_string(&old).unwrap())
            .bind(&codex_text)
            .execute(&db)
            .await
            .unwrap();
        let before = texts(&db).await;

        assert_eq!(ensure_with(&db, &[]).await.unwrap(), Some(3));
        assert_eq!(versions(&db).await.last(), Some(&(3, "app".to_string())));
        let v3 = table_of(&db, 3).await;
        for (new, was) in v3.iter().zip(&old) {
            let expected = KindRule { codex_floor: was.codex.clone(), ..was.clone() };
            assert_eq!(*new, expected, "{}: only the Codex floor, from its cell", was.kind);
        }
        assert!(policy::codex_text_of(&db, 3).await.unwrap().contains("- implement: gpt-6.3-astra / medium (minimum gpt-6.3-astra / medium)\n"));
        assert_eq!(texts(&db).await[..2], before[..], "stored texts are never rewritten");
        let notice = update::take_notice(&db).await.unwrap().unwrap();
        assert_eq!(notice.version, 3);
        let seeded = |kind: &str| Change {
            kind: kind.into(),
            from: None,
            to: None,
            basis: None,
            floor: None,
            codex: Some(CodexMove {
                from: Some(astra.clone()),
                to: Some(astra.clone()),
                floor: Some(CodexFloorMove { from: None, to: Some(astra.clone()) }),
            }),
            cost: None,
            held: None,
        };
        assert_eq!(notice.changes, FLOOR_KINDS.map(seeded).to_vec());

        // A second startup; then the user goes back to the version without floors.
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None);
        update::revert(&db, 2).await.unwrap();
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None, "the user went back: no new Codex floors");
        assert_eq!(versions(&db).await.len(), 4);
    }

    /// `gpt-head` with `head` levels, then `gpt-mini`.
    pub(super) fn head_with(head: &[&str]) -> Vec<Rung> {
        let levels = |l: &[&str]| l.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        vec![Rung { slug: "gpt-head".into(), efforts: levels(head) }, Rung { slug: "gpt-mini".into(), efforts: levels(&["low", "high"]) }]
    }

    pub(super) fn tier_of(model: &str, effort: &str) -> CodexTier {
        CodexTier { model: Some(model.into()), effort: effort.into() }
    }

    /// Insert `table` as `version`, with its Codex text.
    pub(super) async fn insert_version(db: &Db, version: i64, source: &str, table: &[KindRule]) {
        sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text, codex_text) VALUES (?, 'c', ?, ?, 'V', ?)")
            .bind(version)
            .bind(source)
            .bind(serde_json::to_string(table).unwrap())
            .bind(policy::codex_policy_text(version, table))
            .execute(db)
            .await
            .unwrap();
    }

    /// A table with the app floors and the floor kinds' Codex cells; once a
    /// test stores it as an `app` version, only the light tier is due.
    pub(super) fn floors_and_codex(list: &[Rung]) -> Vec<KindRule> {
        let (floors, _) = with_app_floor(&v1_table());
        with_codex_floor(&floors, list).0
    }

    /// `search` and `docs` get an effort-only Codex tier (the head's lowest
    /// level from `low`, no slug, no Codex floor), once; `test` and `other`
    /// stay unset.
    #[tokio::test]
    async fn the_light_codex_tier_seeds_search_and_docs_once() {
        let db = db().await;
        let list = head_with(&["low", "medium", "high"]);
        assert_eq!(ensure_with(&db, &list).await.unwrap(), Some(2));
        let v2 = table_of(&db, 2).await;
        let light = CodexTier { model: None, effort: "low".into() };
        for kind in LIGHT_KINDS {
            assert_eq!((rule(&v2, kind).codex.as_ref(), rule(&v2, kind).codex_floor.as_ref()), (Some(&light), None), "{kind}");
        }
        for kind in ["test", "other"] {
            assert_eq!(rule(&v2, kind).codex, None, "{kind}");
        }
        // More in `policy::codex`.
        let codex_text = policy::codex_text_of(&db, 2).await.unwrap();
        assert!(codex_text.contains("- docs: leave model unset (inherits this session's model), reasoning_effort low\n"), "{codex_text}");
        let notice = update::take_notice(&db).await.unwrap().unwrap();
        let seeded = Some(CodexMove { from: None, to: Some(light), floor: None });
        for kind in LIGHT_KINDS {
            assert_eq!(notice.changes.iter().filter(|c| c.kind == kind).map(|c| c.codex.clone()).collect::<Vec<_>>(), vec![seeded.clone()], "{kind}");
        }
        assert!(light_seeded(&db).await.unwrap());
        assert!(super::effort_only::done(&db).await.unwrap(), "seeded effort only: nothing to convert");

        // A second startup.
        assert_eq!(ensure_with(&db, &list).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 2);
    }

    /// A cell the user filled stays; once seeded, a cell the user emptied stays
    /// empty.
    #[tokio::test]
    async fn a_filled_light_cell_is_kept_and_an_emptied_one_stays_empty() {
        let db = db().await;
        let list = list();
        let mut table = floors_and_codex(&list);
        let mine = tier_of("gpt-mini", "high");
        table.iter_mut().find(|r| r.kind == "search").unwrap().codex = Some(mine.clone());
        insert_version(&db, 2, "app", &table).await;

        assert_eq!(ensure_with(&db, &list).await.unwrap(), Some(3));
        let mut v3 = table_of(&db, 3).await;
        assert_eq!((rule(&v3, "search").codex.as_ref(), rule(&v3, "search").codex_floor.as_ref()), (Some(&mine), None), "kept");
        assert_eq!(rule(&v3, "docs").codex, Some(CodexTier { model: None, effort: "low".into() }));
        let notice = update::take_notice(&db).await.unwrap().unwrap();
        assert_eq!(notice.changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), vec!["docs"]);

        let search = v3.iter_mut().find(|r| r.kind == "search").unwrap();
        (search.codex, search.codex_floor) = (None, None);
        insert_version(&db, 4, "manual", &v3).await;
        assert_eq!(ensure_with(&db, &list).await.unwrap(), None, "emptied by the user: not seeded again");
        assert_eq!(versions(&db).await.len(), 4);
    }

    /// Both cells filled: no version, and the seed counts as done.
    #[tokio::test]
    async fn both_light_cells_filled_make_no_version_and_count_as_done() {
        let db = db().await;
        let list = list();
        let mut table = floors_and_codex(&list);
        for rule in table.iter_mut().filter(|r| LIGHT_KINDS.contains(&r.kind.as_str())) {
            rule.codex = Some(tier_of("gpt-mini", "low"));
        }
        insert_version(&db, 2, "app", &table).await;
        assert_eq!(ensure_with(&db, &list).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 2);
        assert!(light_seeded(&db).await.unwrap());
    }

    /// With no Codex list the light tier waits; a later startup that knows the
    /// list seeds it.
    #[tokio::test]
    async fn the_light_tier_waits_for_the_list() {
        let db = db().await;
        let list = list();
        let table = floors_and_codex(&list);
        insert_version(&db, 2, "app", &table).await;
        assert_eq!(ensure_with(&db, &[]).await.unwrap(), None);
        assert!(!light_seeded(&db).await.unwrap());

        assert_eq!(ensure_with(&db, &list).await.unwrap(), Some(3));
        let v3 = table_of(&db, 3).await;
        assert!(LIGHT_KINDS.iter().all(|k| rule(&v3, k).codex == Some(CodexTier { model: None, effort: "low".into() })));
        assert!(light_seeded(&db).await.unwrap());
    }

    /// A head that lists only `low` gives no Codex floor, so no Codex section;
    /// the light tier does not start one on its own.
    #[tokio::test]
    async fn a_table_without_a_codex_section_gets_no_light_tier() {
        let db = db().await;
        let list = head_with(&["low"]);
        assert_eq!(ensure_with(&db, &list).await.unwrap(), Some(2));
        assert!(codex_of(&table_of(&db, 2).await).iter().all(|(_, c)| c.is_none()));
        assert_eq!(policy::codex_text_of(&db, 2).await, None);
        assert!(!light_seeded(&db).await.unwrap());
    }

    #[tokio::test]
    async fn a_table_without_codex_cells_gets_no_codex_floor_version() {
        let db = db().await;
        let (floors, _) = with_app_floor(&v1_table());
        sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text) VALUES (2, 'c', 'app', ?, 'V2')")
            .bind(serde_json::to_string(&floors).unwrap())
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(ensure_with(&db, &[]).await.unwrap(), None);
        assert_eq!(with_codex_floor_from_cell(&floors), (floors.clone(), Vec::new()));
        assert_eq!(versions(&db).await.len(), 2);
    }

    #[test]
    fn floors_already_high_enough_stay_and_a_kind_with_no_tier_keeps_none() {
        let mut table = v1_table();
        for rule in table.iter_mut().filter(|r| r.kind == "plan") {
            rule.floor = Some(Tier::new(Opus, High));
            rule.tier = Some(Tier::new(Opus, High));
        }
        for rule in table.iter_mut().filter(|r| r.kind == "review") {
            rule.tier = None;
            rule.floor = None;
        }
        let (next, changes) = with_app_floor(&table);
        assert_eq!(rule(&next, "plan"), rule(&table, "plan"));
        assert_eq!(rule(&next, "review").tier, None);
        assert_eq!(rule(&next, "review").floor, Some(Tier::new(Opus, Medium)));
        assert_eq!(changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), vec!["implement", "review"]);
        // Old `changes_json` (no `floor`) still reads, and a move with none writes none.
        let old: Change = serde_json::from_str(r#"{"kind":"docs","from":null,"to":null,"basis":null}"#).unwrap();
        assert_eq!(old.floor, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("floor"));
    }
}
