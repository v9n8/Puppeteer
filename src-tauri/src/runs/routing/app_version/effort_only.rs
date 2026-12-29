//! The light Codex kinds go effort only. Codex 0.179.0's `spawn_agent` text
//! says its sub-agents "inherit your current model by default" ("Omit `model`
//! to use that preferred default"), so a `search` / `docs` cell that names the
//! head of the list makes every look-up sub-agent run on the strongest model,
//! whatever the session runs on. A seed made from this code is effort only
//! already; a database seeded before gets one `app` version where each light
//! cell still in the seed's shape (the cell equals its Codex floor, effort
//! `low`) loses its slug and its floor. A cell of any other shape is the
//! user's and stays.
//!
//! Once = the `routing.codex_light_effort_only` setting, like the light seed,
//! so "Go back to this version" keeps the old cells. It only removes a slug,
//! so it needs no Codex list and never waits.

use super::LIGHT_KINDS;
use crate::db::Db;
use crate::runs::routing::policy::{CodexTier, KindRule};
use crate::runs::routing::update::{Change, CodexFloorMove, CodexMove};

/// Set once the light cells went effort only (or were seeded so); internal, not portable.
const EFFORT_ONLY_SETTING: &str = "routing.codex_light_effort_only";

pub(super) async fn done(db: &Db) -> Result<bool, String> {
    Ok(crate::commands::settings::try_get_setting(db, EFFORT_ONLY_SETTING).await?.is_some())
}

pub(super) async fn mark(db: &Db) -> Result<(), String> {
    crate::commands::settings::set_setting(db, EFFORT_ONLY_SETTING, "1").await
}

/// Pure: `table` with each [`LIGHT_KINDS`] cell in the old seed's shape made
/// effort only at `low` with no Codex floor, and one change per kind.
pub(super) fn with_light_effort_only(table: &[KindRule]) -> (Vec<KindRule>, Vec<Change>) {
    let mut changes = Vec::new();
    let table = table
        .iter()
        .map(|rule| {
            let seed_shaped = |c: &CodexTier| c.model.is_some() && c.effort == "low" && rule.codex_floor.as_ref() == Some(c);
            let Some(old) = rule.codex.as_ref().filter(|c| LIGHT_KINDS.contains(&rule.kind.as_str()) && seed_shaped(c)) else {
                return rule.clone();
            };
            let to = CodexTier { model: None, effort: old.effort.clone() };
            let floor = Some(CodexFloorMove { from: Some(old.clone()), to: None });
            let codex = Some(CodexMove { from: Some(old.clone()), to: Some(to.clone()), floor });
            changes.push(Change { kind: rule.kind.clone(), from: None, to: None, basis: None, floor: None, codex, cost: None, held: None });
            KindRule { codex: Some(to), codex_floor: None, ..rule.clone() }
        })
        .collect();
    (table, changes)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{db, floors_and_codex, head_with, insert_version, list, rule, table_of, tier_of, versions};
    use super::super::{ensure_with, with_codex_floor_from_cell, with_light_codex_tier, FLOOR_KINDS, LIGHT_SETTING};
    use super::*;
    use crate::runs::routing::{policy, update};

    fn effort_only(effort: &str) -> CodexTier {
        CodexTier { model: None, effort: effort.into() }
    }

    /// The table an older build seeded: `search` / `docs` on the head at `low`,
    /// each with its Codex floor at the cell.
    fn seeded_by_head() -> Vec<KindRule> {
        let mut table = floors_and_codex(&list());
        for rule in table.iter_mut().filter(|r| LIGHT_KINDS.contains(&r.kind.as_str())) {
            (rule.codex, rule.codex_floor) = (Some(tier_of("gpt-head", "low")), Some(tier_of("gpt-head", "low")));
        }
        table
    }

    async fn light_seeded_before(db: &Db) {
        crate::commands::settings::set_setting(db, LIGHT_SETTING, "1").await.unwrap();
    }

    fn cells<'a>(table: &'a [KindRule], kind: &str) -> (Option<&'a CodexTier>, Option<&'a CodexTier>) {
        (rule(table, kind).codex.as_ref(), rule(table, kind).codex_floor.as_ref())
    }

    /// The seed keeps the level the head lists from `low` up, without the slug.
    #[test]
    fn a_head_without_low_seeds_effort_only_at_its_lowest_level() {
        let table = floors_and_codex(&list());
        let (from_medium, _) = with_light_codex_tier(&table, &head_with(&["medium", "high"]));
        let (unknown, _) = with_light_codex_tier(&table, &head_with(&[]));
        for kind in LIGHT_KINDS {
            assert_eq!(cells(&from_medium, kind), (Some(&effort_only("medium")), None), "{kind}");
            assert_eq!(cells(&unknown, kind), (Some(&effort_only("low")), None), "{kind}: levels not known");
        }
    }

    /// A database seeded with the head gets one `app` version, with no Codex
    /// list needed: both light cells effort only at `low`, no Codex floor, the
    /// floor kinds untouched; never again.
    #[tokio::test]
    async fn seeded_light_cells_go_effort_only_once() {
        let db = db().await;
        light_seeded_before(&db).await;
        let old = seeded_by_head();
        insert_version(&db, 2, "app", &old).await;

        assert_eq!(ensure_with(&db, &[]).await.unwrap(), Some(3));
        assert_eq!(versions(&db).await.last(), Some(&(3, "app".to_string())));
        let v3 = table_of(&db, 3).await;
        for kind in LIGHT_KINDS {
            assert_eq!(cells(&v3, kind), (Some(&effort_only("low")), None), "{kind}");
        }
        for kind in FLOOR_KINDS {
            assert_eq!(rule(&v3, kind), rule(&old, kind), "{kind}");
        }
        let codex_text = policy::codex_text_of(&db, 3).await.unwrap();
        assert!(codex_text.contains("- search: leave model unset (inherits this session's model), reasoning_effort low\n"), "{codex_text}");
        assert!(!codex_text.contains("- search: gpt-head") && !codex_text.contains("- docs: gpt-head"), "{codex_text}");
        let notice = update::take_notice(&db).await.unwrap().unwrap();
        assert_eq!(notice.version, 3);
        let head_low = Some(tier_of("gpt-head", "low"));
        let converted = Some(CodexMove { from: head_low.clone(), to: Some(effort_only("low")), floor: Some(CodexFloorMove { from: head_low, to: None }) });
        let moves: Vec<_> = notice.changes.iter().map(|c| (c.kind.as_str(), c.codex.clone())).collect();
        assert_eq!(moves, vec![("search", converted.clone()), ("docs", converted)]);
        assert!(done(&db).await.unwrap());

        // A second startup, now with a list.
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 3);
    }

    /// Only the seed's shape converts; a revert to the version before it is kept.
    #[tokio::test]
    async fn cells_out_of_the_seed_shape_are_kept_and_a_revert_is_kept() {
        let set = |cell: CodexTier, floor: Option<CodexTier>| {
            let mut table = seeded_by_head();
            let search = table.iter_mut().find(|r| r.kind == "search").unwrap();
            (search.codex, search.codex_floor) = (Some(cell), floor);
            table
        };
        for table in [
            set(tier_of("gpt-mini", "medium"), Some(tier_of("gpt-head", "low"))),
            set(tier_of("gpt-head", "medium"), Some(tier_of("gpt-head", "medium"))),
            set(tier_of("gpt-head", "low"), None),
            set(effort_only("low"), None),
        ] {
            let (next, changes) = with_light_effort_only(&table);
            assert_eq!(rule(&next, "search"), rule(&table, "search"), "kept");
            assert_eq!(cells(&next, "docs"), (Some(&effort_only("low")), None), "the other light cell converts");
            assert_eq!(changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), vec!["docs"]);
        }
        // Not a light kind: kept even in the seed's shape.
        let mut table = seeded_by_head();
        let test = table.iter_mut().find(|r| r.kind == "test").unwrap();
        (test.codex, test.codex_floor) = (Some(tier_of("gpt-head", "low")), Some(tier_of("gpt-head", "low")));
        assert_eq!(rule(&with_light_effort_only(&table).0, "test"), rule(&table, "test"));

        let db = db().await;
        light_seeded_before(&db).await;
        let old = seeded_by_head();
        insert_version(&db, 2, "app", &old).await;
        assert_eq!(ensure_with(&db, &[]).await.unwrap(), Some(3));
        update::revert(&db, 2).await.unwrap();
        assert_eq!(table_of(&db, 4).await, old);
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None, "the user went back: not converted again");
        assert_eq!(versions(&db).await.len(), 4);
    }

    /// Both light cells the user's own: no version, and the conversion counts as done.
    #[tokio::test]
    async fn no_seed_shaped_cell_makes_no_version_but_marks_it_done() {
        let db = db().await;
        light_seeded_before(&db).await;
        let mut table = floors_and_codex(&list());
        for rule in table.iter_mut().filter(|r| LIGHT_KINDS.contains(&r.kind.as_str())) {
            rule.codex = Some(tier_of("gpt-mini", "high"));
        }
        insert_version(&db, 2, "app", &table).await;
        assert_eq!(ensure_with(&db, &list()).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 2);
        assert!(done(&db).await.unwrap());
    }

    /// An effort-only cell has no slug to be a floor: it gets none.
    #[test]
    fn an_effort_only_cell_gets_no_codex_floor_from_its_cell() {
        let mut table = policy::v1_table();
        table.iter_mut().find(|r| r.kind == "search").unwrap().codex = Some(effort_only("low"));
        assert_eq!(with_codex_floor_from_cell(&table), (table.clone(), Vec::new()));
    }
}
