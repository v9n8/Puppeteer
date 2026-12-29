//! The Codex part of a recompute. A kind's Codex tier only goes up, with the
//! same thresholds as Claude, one step on the live list
//! ([`codex_ladder::next_up`]). A tier below the kind's own Codex floor
//! ([`KindRule::codex_floor`]) is raised to exactly that floor. A kind without
//! one is never raised: the head of the list is not a floor (a new head
//! leaves every tier where it is).

use std::cmp::Ordering;

use super::{fails_too_often, Basis, Change, CodexMove, Stats};
use crate::runs::routing::codex_ladder::{self, Rung};
use crate::runs::routing::policy::{CodexTier, KindRule};
use crate::runs::routing::report::TierKey;

/// Pure: the Codex moves of a recompute, to apply like the Claude step ups.
/// An empty `list` (Codex never listed its models here) moves nothing: the
/// ladder is the list.
pub fn recompute(table: &[KindRule], stats: &Stats, list: &[Rung]) -> Vec<Change> {
    if list.is_empty() {
        return Vec::new();
    }
    table
        .iter()
        .filter_map(|rule| {
            let current = rule.codex.as_ref()?;
            // Effort only: it runs on the session's model, so no stats are keyed by
            // a slug of its own and there is no slug to step from.
            let model = current.model.as_deref()?;
            let change = |to: CodexTier, basis: Option<Basis>| Change {
                kind: rule.kind.clone(),
                from: None,
                to: None,
                basis,
                floor: None,
                codex: Some(CodexMove { from: Some(current.clone()), to: Some(to), floor: None }),
                cost: None,
                held: None,
            };
            // Below its floor (the list's order changed, or a model it was on
            // went off): a step up rarely reaches it again, so raise it on no
            // counts. A floor the list cannot rank raises nothing.
            let below = |floor: &&CodexTier| codex_ladder::compare_tiers(current, floor, list) == Some(Ordering::Less);
            if let Some(floor) = rule.codex_floor.as_ref().filter(below) {
                return Some(change(floor.clone(), None));
            }
            let key = TierKey::Codex { model: model.to_string(), effort: current.effort.clone() };
            let here = stats.get(&(rule.kind.clone(), key)).copied().unwrap_or_default();
            if !fails_too_often(here) {
                return None;
            }
            let step = codex_ladder::next_up(Some(model), Some(&current.effort), list)?;
            // A step up goes up the same order the floor compares on, so from a
            // tier at or above its floor it cannot land below it.
            let to = CodexTier { model: Some(step.model.unwrap_or_else(|| model.to_string())), effort: step.effort };
            Some(change(to, Some(here)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::routing::report::tests::codex_row;
    use crate::runs::routing::report::DecisionRow;
    use crate::runs::routing::update::{apply, diff, stats, Basis};

    const ALL: [&str; 4] = ["low", "medium", "high", "xhigh"];

    fn rung(slug: &str) -> Rung {
        Rung { slug: slug.into(), efforts: ALL.iter().map(|e| e.to_string()).collect() }
    }

    fn tier(model: &str, effort: &str) -> CodexTier {
        CodexTier { model: Some(model.into()), effort: effort.into() }
    }

    fn table(codex: CodexTier) -> Vec<KindRule> {
        let mut table = crate::runs::routing::policy::v1_table();
        table.iter_mut().find(|r| r.kind == "implement").unwrap().codex = Some(codex);
        table
    }

    /// `n` Codex workers of `implement` on `model / effort`, all sent back for a rework.
    fn reworked(n: usize, model: &str, effort: &str) -> Stats {
        stats(&(0..n).map(|_| DecisionRow { reworked: 1, ..codex_row("implement", model, effort) }).collect::<Vec<_>>())
    }

    /// In the recompute, five failures on the head at `medium` step
    /// the kind's Codex tier up to `high`; the Claude tier stays.
    #[test]
    fn five_failures_on_the_codex_tier_step_it_up() {
        let list = [rung("head"), rung("mini")];
        let table = table(tier("head", "medium"));
        let changes = recompute(&table, &reworked(5, "head", "medium"), &list);
        assert_eq!(
            changes,
            vec![Change {
                kind: "implement".into(),
                from: None,
                to: None,
                basis: Some(Basis { samples: 5, successes: 0, failures: 5, objective_successes: 0 }),
                floor: None,
                codex: Some(CodexMove { from: Some(tier("head", "medium")), to: Some(tier("head", "high")), floor: None }),
                cost: None,
                held: None,
            }]
        );
        let next = apply(&table, &changes);
        let implement = next.iter().find(|r| r.kind == "implement").unwrap();
        assert_eq!(implement.codex, Some(tier("head", "high")));
        assert_eq!(implement.tier, table.iter().find(|r| r.kind == "implement").unwrap().tier, "a Codex move keeps the Claude tier");
        // Too few results, or the Claude recompute: no Codex move.
        assert!(recompute(&table, &reworked(4, "head", "medium"), &list).is_empty());
        assert!(super::super::recompute(&table, &reworked(5, "head", "medium"), &crate::runs::routing::tier::Model::ALL).is_empty());
    }

    #[test]
    fn the_head_at_its_top_effort_or_an_empty_list_moves_nothing() {
        let list = [rung("head"), rung("mini")];
        assert!(recompute(&table(tier("head", "xhigh")), &reworked(5, "head", "xhigh"), &list).is_empty(), "nothing above");
        assert!(recompute(&table(tier("head", "medium")), &reworked(5, "head", "medium"), &[]).is_empty(), "no list");
        assert!(recompute(&table(tier("head", "medium")), &Stats::default(), &[rung("head")]).is_empty(), "at the floor");
    }

    fn floored(codex: CodexTier, floor: CodexTier) -> Vec<KindRule> {
        let mut table = table(codex);
        table.iter_mut().find(|r| r.kind == "implement").unwrap().codex_floor = Some(floor);
        table
    }

    fn moves(changes: &[Change]) -> Vec<(Option<CodexTier>, Option<CodexTier>, bool)> {
        changes.iter().filter_map(|c| c.codex.as_ref().map(|m| (m.from.clone(), m.to.clone(), c.basis.is_some()))).collect()
    }

    /// The list's order changed, so the tier now ranks below its floor: it is
    /// raised to exactly the floor, with or without counts, and the floor stays.
    #[test]
    fn a_tier_below_its_codex_floor_is_raised_to_it() {
        let reordered = [rung("b"), rung("a")];
        for stats in [Stats::default(), reworked(5, "a", "high")] {
            let table = floored(tier("a", "high"), tier("b", "medium"));
            let changes = recompute(&table, &stats, &reordered);
            assert_eq!(
                changes,
                vec![Change {
                    kind: "implement".into(),
                    from: None,
                    to: None,
                    basis: None,
                    floor: None,
                    codex: Some(CodexMove { from: Some(tier("a", "high")), to: Some(tier("b", "medium")), floor: None }),
                    cost: None,
                    held: None,
                }]
            );
            let next = apply(&table, &changes);
            assert_eq!(next.iter().find(|r| r.kind == "implement").unwrap().codex_floor, Some(tier("b", "medium")), "the floor stays");
            assert!(recompute(&next, &Stats::default(), &reordered).is_empty(), "once raised, left");
        }
    }

    /// The head of the list is no longer a floor: a row without one is never
    /// raised, and a seeded floor stays on the model it names.
    #[test]
    fn a_new_head_of_the_list_no_longer_raises_a_tier() {
        assert!(recompute(&table(tier("mini", "low")), &Stats::default(), &[rung("head"), rung("mini")]).is_empty());
        let astra = tier("astra", "medium");
        assert!(recompute(&floored(astra.clone(), astra), &Stats::default(), &[rung("gpt-7"), rung("astra")]).is_empty());
    }

    #[test]
    fn a_step_up_starts_from_the_tier_not_the_head() {
        let list = [rung("head"), rung("mini")];
        let changes = recompute(&floored(tier("mini", "high"), tier("mini", "medium")), &reworked(5, "mini", "high"), &list);
        assert_eq!(moves(&changes), [(Some(tier("mini", "high")), Some(tier("mini", "xhigh")), true)]);
    }

    /// A floor on a slug the list lacks is not comparable: no raise, and a
    /// step up goes as if there were no floor.
    #[test]
    fn a_codex_floor_on_a_slug_not_on_raises_nothing() {
        let list = [rung("head"), rung("mini")];
        let table = floored(tier("mini", "low"), tier("gone", "xhigh"));
        assert!(recompute(&table, &Stats::default(), &list).is_empty());
        assert_eq!(moves(&recompute(&table, &reworked(5, "mini", "low"), &list)), [(Some(tier("mini", "low")), Some(tier("mini", "medium")), true)]);
    }

    /// From any tier at or above its floor, a step up never lands below it.
    #[test]
    fn a_step_up_never_ends_below_the_codex_floor() {
        let list = [rung("head"), rung("mini")];
        let floor = tier("mini", "medium");
        for model in ["head", "mini"] {
            for effort in ALL {
                let from = tier(model, effort);
                if codex_ladder::compare_tiers(&from, &floor, &list) == Some(std::cmp::Ordering::Less) {
                    continue;
                }
                for change in recompute(&floored(from.clone(), floor.clone()), &reworked(5, model, effort), &list) {
                    let to = change.codex.and_then(|m| m.to).unwrap();
                    assert_ne!(codex_ladder::compare_tiers(&to, &floor, &list), Some(std::cmp::Ordering::Less), "{from} → {to}");
                }
            }
        }
    }

    /// An effort-only cell runs on the session's model: no stats are keyed by
    /// it and it has no slug to step from, so it is left as it is.
    #[test]
    fn an_effort_only_cell_is_never_stepped_up_or_given_a_model() {
        let list = [rung("head"), rung("mini")];
        let effort_only = CodexTier { model: None, effort: "low".into() };
        for stats in [reworked(5, "head", "low"), stats(&(0..5).map(|_| DecisionRow { reworked: 1, ..codex_row("implement", "", "low") }).collect::<Vec<_>>())] {
            assert!(recompute(&table(effort_only.clone()), &stats, &list).is_empty());
            assert!(recompute(&floored(effort_only.clone(), tier("head", "medium")), &stats, &list).is_empty(), "a floor it cannot be ranked against");
        }
        assert_eq!(codex_ladder::next_up(None, Some("low"), &list).and_then(|s| s.model), None);
    }

    /// A revert's log names a floor or a Codex tier that changed, not only a tier.
    #[test]
    fn a_revert_logs_floors_and_codex_tiers() {
        let v1 = crate::runs::routing::policy::v1_table();
        let (app, _) = crate::runs::routing::app_version::with_app_floor(&v1);
        let app = apply(&app, &[Change {
            kind: "implement".into(),
            from: None,
            to: None,
            basis: None,
            floor: None,
            codex: Some(CodexMove { from: None, to: Some(tier("head", "medium")), floor: None }),
            cost: None,
            held: None,
        }]);
        let back = diff(&app, &v1);
        let implement = back.iter().find(|c| c.kind == "implement").unwrap();
        assert_eq!(implement.floor, v1.iter().find(|r| r.kind == "implement").unwrap().floor, "the floor goes back");
        assert_eq!(implement.codex, Some(CodexMove { from: Some(tier("head", "medium")), to: None, floor: None }));
        assert_eq!(implement.from, implement.to, "same Claude tier");
        assert_eq!(back.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), vec!["implement", "review", "plan"]);
        assert!(diff(&app, &app).is_empty());
    }
}
