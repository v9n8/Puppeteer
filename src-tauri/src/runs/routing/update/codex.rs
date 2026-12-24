//! The Codex part of a recompute. A kind's Codex tier only goes
//! up: it is seeded at the Codex floor (the head of the live list at
//! `medium`, [`crate::runs::routing::app_version`]), so a step down would go
//! below it. Up uses the same thresholds as Claude, one step on the live list
//! ([`codex_ladder::next_up`]), and only onto a tier at or above the floor.
//! A tier left below the floor by a new head of the list is raised to it
//! ([`codex_ladder::raise_to_floor`]).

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
            let change = |to: CodexTier, basis: Option<Basis>| Change {
                kind: rule.kind.clone(),
                from: None,
                to: None,
                basis,
                floor: None,
                codex: Some(CodexMove { from: Some(current.clone()), to: Some(to) }),
                cost: None,
                held: None,
            };
            // The section is seeded once, so a later change of the list's head
            // leaves the tier below the floor, where a step up rarely reaches
            // it again: raise it, like the app floor, on no counts.
            if !codex_ladder::is_at_or_above_floor(&current.model, &current.effort, list) {
                if let Some((model, effort)) = codex_ladder::raise_to_floor(&current.effort, list) {
                    return Some(change(CodexTier { model, effort }, None));
                }
            }
            let key = TierKey::Codex { model: current.model.clone(), effort: current.effort.clone() };
            let here = stats.get(&(rule.kind.clone(), key)).copied().unwrap_or_default();
            if !fails_too_often(here) {
                return None;
            }
            let step = codex_ladder::next_up(Some(&current.model), Some(&current.effort), list)?;
            let to = CodexTier { model: step.model.unwrap_or_else(|| current.model.clone()), effort: step.effort };
            codex_ladder::is_at_or_above_floor(&to.model, &to.effort, list).then(|| change(to, Some(here)))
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
        CodexTier { model: model.into(), effort: effort.into() }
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
                codex: Some(CodexMove { from: Some(tier("head", "medium")), to: Some(tier("head", "high")) }),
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

    /// The list's head changed since the section was seeded, so
    /// the tier is below the floor. It is raised to the new head, with or
    /// without counts, and keeps a higher effort.
    #[test]
    fn a_new_head_of_the_list_raises_a_tier_below_the_floor() {
        let moved = [rung("new-head"), rung("head")];
        for stats in [Stats::default(), reworked(5, "head", "medium")] {
            let changes = recompute(&table(tier("head", "medium")), &stats, &moved);
            assert_eq!(
                changes,
                vec![Change {
                    kind: "implement".into(),
                    from: None,
                    to: None,
                    basis: None,
                    floor: None,
                    codex: Some(CodexMove { from: Some(tier("head", "medium")), to: Some(tier("new-head", "medium")) }),
                    cost: None,
                    held: None,
                }]
            );
        }
        let to = |t: CodexTier| recompute(&table(t), &Stats::default(), &moved)[0].codex.as_ref().and_then(|m| m.to.clone());
        assert_eq!(to(tier("head", "xhigh")), Some(tier("new-head", "xhigh")));
        assert_eq!(to(tier("new-head", "low")), Some(tier("new-head", "medium")), "an effort under the floor");
        // Once raised, the next recompute leaves it.
        assert!(recompute(&table(tier("new-head", "medium")), &Stats::default(), &moved).is_empty());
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
            codex: Some(CodexMove { from: None, to: Some(tier("head", "medium")) }),
            cost: None,
            held: None,
        }]);
        let back = diff(&app, &v1);
        let implement = back.iter().find(|c| c.kind == "implement").unwrap();
        assert_eq!(implement.floor, v1.iter().find(|r| r.kind == "implement").unwrap().floor, "the floor goes back");
        assert_eq!(implement.codex, Some(CodexMove { from: Some(tier("head", "medium")), to: None }));
        assert_eq!(implement.from, implement.to, "same Claude tier");
        assert_eq!(back.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), vec!["implement", "review", "plan"]);
        assert!(diff(&app, &app).is_empty());
    }
}
