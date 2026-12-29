//! What routing may pick now, and where a tier on a model turned off goes.
//!
//! "On" reads the global Settings › Model list only; a project's own,
//! narrower list is the runtime safety net's business. A Claude family is on
//! when the list is open (`null`) or names a `claude-*` id of that family. Fable
//! does not count as Opus here: the `opus` alias never runs Fable. A Codex slug
//! is on when the live list has it and the setting does not turn it off; an
//! empty live list is "unknown" (never scanned), not "all off", so a failed scan
//! never wipes the Codex section.
//!
//! "Nearest on": a Claude tier keeps its effort and moves to the family on
//! at the smallest rank distance, tie → up; its floor moves the same way and the
//! tier is raised to the floor if it ended below it. A Codex tier moves to the
//! slug on nearest in the live list, tie → toward the head (stronger), keeping
//! its effort when the new slug takes it; its Codex floor moves the same way
//! and comes down to the tier if the tier ended below it.

use std::cmp::{Ordering, Reverse};

use super::codex_ladder::{compare_tiers, Rung, LEVELS};
use super::policy::{CodexTier, KindRule};
use super::tier::{Model, Tier};
use super::update::{self, Change};
use crate::commands::models::ModelOption;
use crate::db::Db;
use crate::model_policy::resolve::{family, nearest_slug};
use crate::model_policy::{self, EnabledModels};

/// What routing may pick now, from the global Settings › Model list only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveModels {
    /// Claude families on, ladder order (haiku, sonnet, opus).
    pub claude: Vec<Model>,
    /// Codex slugs on, in live-list order; `efforts` = the slug's routable levels.
    pub codex: Vec<Rung>,
    /// Every slug of the live Codex list in its order, on or off (the "nearest on" distance).
    /// Empty = the list is unknown (never scanned / empty cache).
    pub codex_listed: Vec<String>,
}

impl ActiveModels {
    /// The stored setting and the cached Codex list (settings reads only).
    pub async fn load(db: &Db) -> Self {
        let enabled = model_policy::load_enabled(db).await;
        Self::from_parts(&enabled, &crate::commands::models::active_discovered_models(db).await)
    }

    /// Pure. A slug's efforts: its listed levels that are in [`LEVELS`] (the
    /// others would be dropped at run time), all of them when it lists none; a
    /// slug left with no routable level is not on.
    pub fn from_parts(enabled: &EnabledModels, listed: &[ModelOption]) -> Self {
        let listed = Rung::from_options(listed);
        let codex = listed
            .iter()
            .filter(|r| !model_policy::is_disabled("codex", &r.slug, enabled))
            .map(|r| Rung { slug: r.slug.clone(), efforts: routable_efforts(&r.efforts) })
            .filter(|r| !r.efforts.is_empty())
            .collect();
        ActiveModels { claude: claude_families(enabled), codex, codex_listed: listed.into_iter().map(|r| r.slug).collect() }
    }

    pub fn family_on(&self, model: Model) -> bool {
        self.claude.contains(&model)
    }

    /// Claude efforts are typed (low / medium / high), so only the family can be off.
    pub fn tier_on(&self, tier: Tier) -> bool {
        self.family_on(tier.model)
    }

    /// The slug is on and takes the effort.
    pub fn codex_on(&self, tier: &CodexTier) -> bool {
        self.codex.iter().any(|r| tier.model.as_deref() == Some(r.slug.as_str()) && r.efforts.contains(&tier.effort))
    }

    pub fn codex_known(&self) -> bool {
        !self.codex_listed.is_empty()
    }
}

/// Claude families on: an open list → all three; else a family is on when some id starts
/// with `claude-` and contains its name. Fable is not Opus.
pub fn claude_families(enabled: &EnabledModels) -> Vec<Model> {
    Model::ALL.into_iter().filter(|m| family_listed(enabled, m.as_str())).collect()
}

/// Whether the family `name` (`haiku` … `fable`) is on: an open list, or a
/// `claude-*` id of that family (`model_policy::resolve::family`, Fable its own).
pub fn family_listed(enabled: &EnabledModels, name: &str) -> bool {
    let Some(ids) = enabled.claude.as_deref() else { return true };
    ids.iter().any(|id| id.to_ascii_lowercase().starts_with("claude-") && family(id) == Some(name))
}

/// A slug's listed levels that are in [`LEVELS`], in that order; none listed → all of them.
fn routable_efforts(listed: &[String]) -> Vec<String> {
    LEVELS
        .iter()
        .filter(|level| listed.is_empty() || listed.iter().any(|l| l.trim() == **level))
        .map(|level| level.to_string())
        .collect()
}

/// A Codex level's rank in [`LEVELS`]; one outside them ranks as `medium`.
fn level_rank(level: &str) -> usize {
    let rank = |l: &str| LEVELS.iter().position(|x| *x == l.trim());
    rank(level).or_else(|| rank("medium")).unwrap_or(0)
}

/// The family on nearest to `model`: smallest rank distance, tie → higher.
/// `None` when nothing is on.
pub fn nearest_family(model: Model, on: &[Model]) -> Option<Model> {
    on.iter().copied().min_by_key(|m| ((*m as i32 - model as i32).abs(), Reverse(*m)))
}

/// Nearest on for one row's Claude tier and floor. A row whose families are on is left
/// as it is, even below its floor: nothing was moved. Nothing on → (None, None).
pub fn nearest_claude(tier: Option<Tier>, floor: Option<Tier>, on: &[Model]) -> (Option<Tier>, Option<Tier>) {
    let is_on = |t: Option<Tier>| t.is_none_or(|t| on.contains(&t.model));
    if is_on(tier) && is_on(floor) {
        return (tier, floor);
    }
    if on.is_empty() {
        return (None, None);
    }
    let moved = |t: Option<Tier>| t.and_then(|t| nearest_family(t.model, on).map(|m| Tier::new(m, t.effort)));
    let (tier, floor) = (moved(tier), moved(floor));
    match (tier, floor) {
        (Some(t), Some(f)) if !update::at_or_above(t, Some(f)) => (Some(f), Some(f)),
        _ => (tier, floor),
    }
}

/// `effort` when `levels` has it; else the level nearest by rank in [`LEVELS`],
/// tie → higher. An effort outside [`LEVELS`] ranks as `medium` (the app's Codex
/// floor effort). `None` only for empty `levels`.
pub fn nearest_effort(effort: &str, levels: &[String]) -> Option<String> {
    if levels.iter().any(|l| l == effort) {
        return Some(effort.to_string());
    }
    let want = level_rank(effort);
    levels.iter().min_by_key(|l| (level_rank(l).abs_diff(want), Reverse(level_rank(l)))).cloned()
}

/// Nearest on for one Codex tier: kept while the list is unknown (unknown is not off),
/// the tier is on or it is effort only (no model to be off); `None` when no slug is on.
/// A slug the live list lacks starts from the head (the strongest, and the app's Codex floor).
pub fn nearest_codex(tier: &CodexTier, active: &ActiveModels) -> Option<CodexTier> {
    if tier.model.is_none() || !active.codex_known() || active.codex_on(tier) {
        return Some(tier.clone());
    }
    let listed = &active.codex_listed;
    let from = listed.iter().position(|s| tier.model.as_deref() == Some(s.as_str())).unwrap_or(0);
    let slug = nearest_slug(listed, from, |s| active.codex.iter().any(|r| r.slug == s))?;
    let rung = active.codex.iter().find(|r| r.slug == slug)?;
    let effort = nearest_effort(&tier.effort, &rung.efforts)?;
    Some(CodexTier { model: Some(rung.slug.clone()), effort })
}

/// Nearest on for one row's Codex tier and floor: both move like
/// [`nearest_codex`]; when one moved and the tier ended below the floor, the
/// floor comes down to the tier (the tier is never raised onto another model).
/// A row whose slugs are on is left as it is, even below its floor: nothing
/// was moved, and the recompute raises it. No tier → no floor.
pub fn nearest_codex_and_floor(
    codex: Option<&CodexTier>,
    floor: Option<&CodexTier>,
    active: &ActiveModels,
) -> (Option<CodexTier>, Option<CodexTier>) {
    let next = codex.and_then(|c| nearest_codex(c, active));
    let next_floor = next.as_ref().and(floor).and_then(|f| nearest_codex(f, active));
    let moved = next.as_ref() != codex || next_floor.as_ref() != floor;
    match (&next, &next_floor) {
        (Some(c), Some(f)) if moved && compare_tiers(c, f, &active.codex) == Some(Ordering::Less) => (next.clone(), next),
        _ => (next, next_floor),
    }
}

/// Every row moved off the models that are off, in the same row order, and the
/// changes. A table on models that are on comes back as it is, with none.
pub fn reconcile(table: &[KindRule], active: &ActiveModels) -> (Vec<KindRule>, Vec<Change>) {
    let moved: Vec<KindRule> = table
        .iter()
        .map(|rule| {
            let (tier, floor) = nearest_claude(rule.tier, rule.floor, &active.claude);
            let (codex, codex_floor) = nearest_codex_and_floor(rule.codex.as_ref(), rule.codex_floor.as_ref(), active);
            KindRule { kind: rule.kind.clone(), tier, floor, codex, codex_floor }
        })
        .collect();
    let changes = update::diff(table, &moved);
    (moved, changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::routing::policy::v1_table;
    use crate::runs::routing::tier::Effort::{self, *};
    use Model::*;

    fn enabled(claude: Option<&[&str]>, codex: Option<&[&str]>) -> EnabledModels {
        let list = |ids: Option<&[&str]>| ids.map(|ids| ids.iter().map(|i| i.to_string()).collect());
        EnabledModels { claude: list(claude), codex: list(codex), ..EnabledModels::default() }
    }

    fn option(slug: &str, efforts: &[&str]) -> ModelOption {
        ModelOption {
            value: slug.into(),
            label: slug.into(),
            description: None,
            effort_levels: efforts.iter().map(|e| e.to_string()).collect(),
            context_window: None,
        }
    }

    fn rung(slug: &str, efforts: &[&str]) -> Rung {
        Rung { slug: slug.into(), efforts: efforts.iter().map(|e| e.to_string()).collect() }
    }

    fn codex(model: &str, effort: &str) -> CodexTier {
        CodexTier { model: Some(model.into()), effort: effort.into() }
    }

    fn t(model: Model, effort: Effort) -> Option<Tier> {
        Some(Tier::new(model, effort))
    }

    fn levels(l: &[&str]) -> Vec<String> {
        l.iter().map(|e| e.to_string()).collect()
    }

    #[test]
    fn families_follow_the_global_list() {
        assert_eq!(claude_families(&enabled(None, None)), vec![Haiku, Sonnet, Opus]);
        assert_eq!(claude_families(&enabled(Some(&["claude-sonnet-4-5", "claude-sonnet-5-5"]), None)), vec![Sonnet]);
        assert_eq!(claude_families(&enabled(Some(&["claude-fable-5"]), None)), vec![], "Fable is not Opus");
        assert_eq!(claude_families(&enabled(Some(&[]), None)), vec![]);
        assert_eq!(claude_families(&enabled(Some(&["opus"]), None)), vec![], "an alias is not an id");
        assert_eq!(claude_families(&enabled(Some(&["Claude-Opus-5-5[1m]", "claude-haiku-4-5"]), None)), vec![Haiku, Opus]);
    }

    #[test]
    fn codex_on_is_listed_and_not_disabled() {
        let listed = [
            option("gpt-a", &["high", "medium", "minimal", "medium"]),
            option("gpt-b", &[]),
            option("gpt-c", &["minimal"]),
            option("gpt-d", &["low"]),
        ];
        let active = ActiveModels::from_parts(&enabled(Some(&["claude-opus-5-5"]), Some(&["gpt-a", "gpt-b", "gpt-c"])), &listed);
        assert_eq!(active.claude, vec![Opus]);
        assert_eq!(
            active.codex,
            vec![rung("gpt-a", &["medium", "high"]), rung("gpt-b", &["low", "medium", "high", "xhigh"])],
            "levels outside LEVELS dropped, none listed → all; only `minimal` → not routable; gpt-d off"
        );
        assert_eq!(active.codex_listed, levels(&["gpt-a", "gpt-b", "gpt-c", "gpt-d"]));
        assert!(active.codex_on(&codex("gpt-a", "high")));
        assert!(!active.codex_on(&codex("gpt-a", "low")));
        assert!(!active.codex_on(&codex("gpt-d", "low")));
        assert!(active.tier_on(Tier::new(Opus, Low)) && !active.tier_on(Tier::new(Sonnet, High)));
        // An open Codex list keeps every listed slug; an empty cache is unknown.
        assert_eq!(ActiveModels::from_parts(&enabled(None, None), &listed).codex.len(), 3);
        let unknown = ActiveModels::from_parts(&enabled(None, None), &[]);
        assert!(!unknown.codex_known() && unknown.codex.is_empty());
    }

    #[tokio::test]
    async fn load_reads_the_setting_and_the_codex_cache() {
        use crate::commands::models::fixtures::{add_account, memory_db, scanned, set};
        let db = memory_db().await;
        assert_eq!(ActiveModels::load(&db).await, ActiveModels::from_parts(&EnabledModels::default(), &[]));
        add_account(&db, "codex", "x1", true).await;
        scanned(&db, "codex", &["gpt-6.2-sol", "gpt-6.2-astra"], None).await;
        set(&db, "enabled_models", r#"{"claude":["claude-sonnet-5-5"],"codex":["gpt-6.2-astra"]}"#).await;
        let active = ActiveModels::load(&db).await;
        assert_eq!(active.claude, vec![Sonnet]);
        assert_eq!(active.codex.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(), ["gpt-6.2-astra"]);
        assert_eq!(active.codex_listed, levels(&["gpt-6.2-sol", "gpt-6.2-astra"]));
    }

    #[test]
    fn a_tie_goes_up() {
        assert_eq!(nearest_family(Sonnet, &[Haiku, Opus]), Some(Opus));
        assert_eq!(nearest_family(Haiku, &[Sonnet, Opus]), Some(Sonnet));
        assert_eq!(nearest_family(Opus, &[Haiku]), Some(Haiku));
        assert_eq!(nearest_family(Sonnet, &[Sonnet]), Some(Sonnet));
        assert_eq!(nearest_family(Sonnet, &[]), None);
    }

    #[test]
    fn the_floor_moves_and_the_tier_is_raised_to_it() {
        // Haiku off: the floor moves up, keeping its effort; the tier was already above it.
        assert_eq!(nearest_claude(t(Sonnet, Low), t(Haiku, Low), &[Sonnet, Opus]), (t(Sonnet, Low), t(Sonnet, Low)));
        assert_eq!(nearest_claude(t(Haiku, High), t(Haiku, Low), &[Sonnet, Opus]), (t(Sonnet, High), t(Sonnet, Low)));
        // Sonnet off, tie → up for both: the tier ends below the floor and is raised to it.
        assert_eq!(nearest_claude(t(Sonnet, Low), t(Sonnet, Medium), &[Haiku, Opus]), (t(Opus, Medium), t(Opus, Medium)));
        // Opus off: tier moves down, the floor on Sonnet stays; still at or above it.
        assert_eq!(nearest_claude(t(Opus, Medium), t(Sonnet, Medium), &[Haiku, Sonnet]), (t(Sonnet, Medium), t(Sonnet, Medium)));
        // Opus off with an Opus floor: both move down together.
        assert_eq!(nearest_claude(t(Opus, High), t(Opus, Medium), &[Sonnet]), (t(Sonnet, High), t(Sonnet, Medium)));
    }

    #[test]
    fn no_family_on_leaves_the_agent_to_choose() {
        assert_eq!(nearest_claude(t(Sonnet, Low), t(Haiku, Low), &[]), (None, None));
        assert_eq!(nearest_claude(None, None, &[]), (None, None));
        let none_on = ActiveModels::default();
        let (table, changes) = reconcile(&v1_table(), &none_on);
        assert!(table.iter().all(|r| r.tier.is_none() && r.floor.is_none()));
        assert_eq!(changes.len(), 6, "every kind but `other` changed");
    }

    #[test]
    fn rows_on_models_that_are_on_do_not_move() {
        let all = ActiveModels { claude: Model::ALL.to_vec(), ..ActiveModels::default() };
        assert_eq!(reconcile(&v1_table(), &all), (v1_table(), vec![]));
        // Below its floor, but nothing is off: left as it is.
        assert_eq!(nearest_claude(t(Haiku, Low), t(Sonnet, Medium), &Model::ALL), (t(Haiku, Low), t(Sonnet, Medium)));
        // Haiku off: only `search` moves, and the changes say so.
        let (table, changes) = reconcile(&v1_table(), &ActiveModels { claude: vec![Sonnet, Opus], ..all });
        assert_eq!(table[0].floor, t(Sonnet, Low));
        assert_eq!(table[1..], v1_table()[1..]);
        assert_eq!(changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), ["search"]);
        assert_eq!(changes[0].floor, t(Sonnet, Low));
    }

    /// Rule 3 offers only the families on; with Haiku off the table no longer names it either.
    #[test]
    fn rule_three_names_only_the_families_on() {
        use crate::runs::routing::policy::policy_text;
        let (table, _) = crate::runs::routing::app_version::with_app_floor(&v1_table());
        let active = ActiveModels { claude: vec![Sonnet, Opus], ..ActiveModels::default() };
        let (table, _) = reconcile(&table, &active);
        let text = policy_text(2, &table, &active.claude);
        assert!(text.contains("Steps: model sonnet < opus; effort low < medium < high. Never go below"), "{text}");
        assert!(!text.contains("haiku"), "{text}");
        assert!(text.chars().count() <= 2000, "{}", text.chars().count());
        // The caller's order does not matter; nothing on leaves the efforts only.
        assert_eq!(policy_text(2, &table, &[Opus, Sonnet]), text);
        assert!(policy_text(2, &table, &[]).contains("Steps: effort low < medium < high. Never go below"));
    }

    #[test]
    fn a_codex_tie_goes_toward_the_head() {
        let on = |rungs: Vec<Rung>| ActiveModels { codex: rungs, codex_listed: levels(&["a", "b", "c"]), ..ActiveModels::default() };
        let (a, c) = (rung("a", &["medium"]), rung("c", &["medium"]));
        assert_eq!(nearest_codex(&codex("b", "medium"), &on(vec![a.clone(), c.clone()])), Some(codex("a", "medium")));
        assert_eq!(nearest_codex(&codex("c", "medium"), &on(vec![a.clone()])), Some(codex("a", "medium")));
        assert_eq!(nearest_codex(&codex("a", "medium"), &on(vec![c])), Some(codex("c", "medium")));
        assert_eq!(nearest_codex(&codex("a", "medium"), &on(vec![])), None);
    }

    #[test]
    fn a_family_is_listed_by_a_claude_id_of_its_name() {
        let e = enabled(Some(&["claude-fable-5-2", "Claude-Haiku-4-5", "sonnet"]), None);
        let listed: Vec<bool> = ["haiku", "sonnet", "opus", "fable"].iter().map(|f| family_listed(&e, f)).collect();
        assert_eq!(listed, [true, false, false, true], "an alias is not an id; Fable is not Opus");
        assert!(family_listed(&enabled(None, None), "opus"), "an open list");
    }

    #[test]
    fn an_effort_the_new_slug_lacks_takes_the_nearest_tie_up() {
        assert_eq!(nearest_effort("medium", &levels(&["low", "high"])).as_deref(), Some("high"));
        assert_eq!(nearest_effort("xhigh", &levels(&["low", "medium"])).as_deref(), Some("medium"));
        assert_eq!(nearest_effort("low", &levels(&["low", "medium"])).as_deref(), Some("low"));
        assert_eq!(nearest_effort("minimal", &levels(&["low", "high"])).as_deref(), Some("high"), "ranks as medium");
        assert_eq!(nearest_effort("high", &[]), None);
        // Through a whole tier: slug b off, a takes the cell, without `xhigh`.
        let active = ActiveModels {
            codex: vec![rung("a", &["low", "medium", "high"]), rung("c", &["xhigh"])],
            codex_listed: levels(&["a", "b", "c"]),
            ..ActiveModels::default()
        };
        assert_eq!(nearest_codex(&codex("b", "xhigh"), &active), Some(codex("a", "high")));
        // Slug on, effort not taken: same slug, nearest effort.
        assert_eq!(nearest_codex(&codex("c", "medium"), &active), Some(codex("c", "xhigh")));
    }

    /// The Codex floor moves like its cell; a cell left below its floor brings
    /// the floor down to it (the cell never jumps to another model). Each
    /// move is in the changes.
    #[test]
    fn the_codex_floor_moves_with_the_codex_tier() {
        let all = ["low", "medium", "high", "xhigh"];
        let on = |listed: &[&str], on: &[&str]| ActiveModels {
            claude: Model::ALL.to_vec(),
            codex: on.iter().map(|s| rung(s, &all)).collect(),
            codex_listed: levels(listed),
        };
        let row = |cell: CodexTier, floor: CodexTier| {
            let mut table = v1_table();
            (table[3].codex, table[3].codex_floor) = (Some(cell), Some(floor));
            table
        };
        // One change for the row: (cell from, cell to, floor from, floor to).
        let moved = |table: &[KindRule], active: &ActiveModels| {
            let (next, changes) = reconcile(table, active);
            let logged = changes
                .iter()
                .map(|c| {
                    let m = c.codex.clone().unwrap();
                    let f = m.floor.unwrap();
                    (c.kind.clone(), m.from, m.to, f.from, f.to)
                })
                .collect::<Vec<_>>();
            (next[3].codex.clone(), next[3].codex_floor.clone(), logged)
        };
        let s = |m: &str, e: &str| Some(codex(m, e));
        let one = |a, b, c, d| vec![("implement".to_string(), a, b, c, d)];

        // `b` off, both on it: tie toward the head for both.
        let table = row(codex("b", "high"), codex("b", "medium"));
        assert_eq!(
            moved(&table, &on(&["a", "b", "c"], &["a", "c"])),
            (s("a", "high"), s("a", "medium"), one(s("b", "high"), s("a", "high"), s("b", "medium"), s("a", "medium")))
        );
        // Only the floor's slug off: the cell stays, the change says so.
        let table = row(codex("a", "high"), codex("b", "medium"));
        assert_eq!(
            moved(&table, &on(&["a", "b", "c"], &["a", "c"])),
            (s("a", "high"), s("a", "medium"), one(s("a", "high"), s("a", "high"), s("b", "medium"), s("a", "medium")))
        );
        // The cell moves below its floor: the floor comes down to the cell.
        let table = row(codex("b", "low"), codex("c", "high"));
        assert_eq!(
            moved(&table, &on(&["b", "c"], &["c"])),
            (s("c", "low"), s("c", "low"), one(s("b", "low"), s("c", "low"), s("c", "high"), s("c", "low")))
        );
        // Every slug off: no cell, no floor.
        let table = row(codex("b", "high"), codex("b", "medium"));
        assert_eq!(moved(&table, &on(&["a", "b", "c"], &[])), (None, None, one(s("b", "high"), None, s("b", "medium"), None)));
        // An unknown list: both kept, nothing logged.
        let unknown = ActiveModels { claude: Model::ALL.to_vec(), ..ActiveModels::default() };
        assert_eq!(reconcile(&table, &unknown), (table.clone(), vec![]));
    }

    /// Nothing moved, so nothing is lowered: a reordered list may rank a cell
    /// below its floor, which the recompute raises, not the model check.
    #[test]
    fn a_row_on_slugs_on_keeps_a_codex_floor_above_its_tier() {
        let mut table = v1_table();
        (table[3].codex, table[3].codex_floor) = (Some(codex("b", "high")), Some(codex("a", "medium")));
        let all = ["low", "medium", "high", "xhigh"];
        let active = ActiveModels { claude: Model::ALL.to_vec(), codex: vec![rung("a", &all), rung("b", &all)], codex_listed: levels(&["a", "b"]) };
        assert_eq!(reconcile(&table, &active), (table.clone(), vec![]));
        assert_eq!(nearest_codex_and_floor(table[3].codex.as_ref(), table[3].codex_floor.as_ref(), &active), (Some(codex("b", "high")), Some(codex("a", "medium"))));
    }

    /// An effort-only cell names no model, so a model turned off never moves
    /// it, even with every slug off; the slug cells around it still move.
    #[test]
    fn model_off_reconcile_keeps_an_effort_only_cell() {
        let effort_only = CodexTier { model: None, effort: "low".into() };
        let mut table = v1_table();
        table[0].codex = Some(effort_only.clone());
        table[3].codex = Some(codex("gone", "medium"));
        let some_on = ActiveModels { claude: Model::ALL.to_vec(), codex: vec![rung("a", &["medium"])], codex_listed: levels(&["x", "a"]) };
        let (moved, changes) = reconcile(&table, &some_on);
        assert_eq!((moved[0].codex.as_ref(), moved[0].codex_floor.as_ref()), (Some(&effort_only), None));
        assert_eq!(moved[3].codex, Some(codex("a", "medium")));
        assert_eq!(changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), ["implement"]);
        let none_on = ActiveModels { codex: vec![], ..some_on };
        let (moved, changes) = reconcile(&table, &none_on);
        assert_eq!(moved[0].codex, Some(effort_only));
        assert_eq!(changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), ["implement"]);
    }

    #[test]
    fn codex_cells_without_a_list_or_a_slug_on() {
        let cell = codex("gone", "medium");
        assert_eq!(nearest_codex(&cell, &ActiveModels::default()), Some(cell.clone()), "unknown list: kept");
        let none_on = ActiveModels { codex_listed: levels(&["a"]), ..ActiveModels::default() };
        assert_eq!(nearest_codex(&codex("a", "medium"), &none_on), None);
        let head_on = ActiveModels { codex: vec![rung("a", &["medium"])], codex_listed: levels(&["x", "a"]), ..none_on };
        assert_eq!(nearest_codex(&cell, &head_on), Some(codex("a", "medium")), "not listed: from the head");
        // A whole row: its Claude tier stays, its Codex cell moves.
        let mut table = v1_table();
        table[3].codex = Some(codex("x", "medium"));
        let (moved, changes) = reconcile(&table, &ActiveModels { claude: Model::ALL.to_vec(), ..head_on });
        assert_eq!(moved[3].codex, Some(codex("a", "medium")));
        assert_eq!(moved[3].tier, table[3].tier);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].codex.as_ref().map(|m| m.to.clone()), Some(Some(codex("a", "medium"))));
    }
}
