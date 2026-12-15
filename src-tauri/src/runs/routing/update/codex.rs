//! The Codex part of a recompute (QO-FR08-09). A kind's Codex tier only goes
//! up: it is seeded at the Codex floor (the head of the live list at
//! `medium`, [`crate::runs::routing::app_version`]), so a step down would go
//! below it. Up uses the same thresholds as Claude, one step on the live list
//! ([`codex_ladder::next_up`]), and only onto a tier at or above the floor.

use super::{fails_too_often, Change, CodexMove, Stats};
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
            let key = TierKey::Codex { model: current.model.clone(), effort: current.effort.clone() };
            let here = stats.get(&(rule.kind.clone(), key)).copied().unwrap_or_default();
            if !fails_too_often(here) {
                return None;
            }
            let step = codex_ladder::next_up(Some(&current.model), Some(&current.effort), list)?;
            let to = CodexTier { model: step.model.unwrap_or_else(|| current.model.clone()), effort: step.effort };
            codex_ladder::is_at_or_above_floor(&to.model, &to.effort, list).then(|| Change {
                kind: rule.kind.clone(),
                from: None,
                to: None,
                basis: Some(here),
                floor: None,
                codex: Some(CodexMove { from: Some(current.clone()), to: Some(to) }),
            })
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

    /// QO-AC83 in the recompute: five failures on the head at `medium` step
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
            }]
        );
        let next = apply(&table, &changes);
        let implement = next.iter().find(|r| r.kind == "implement").unwrap();
        assert_eq!(implement.codex, Some(tier("head", "high")));
        assert_eq!(implement.tier, table.iter().find(|r| r.kind == "implement").unwrap().tier, "a Codex move keeps the Claude tier");
        // Too few results, or the Claude recompute: no Codex move.
        assert!(recompute(&table, &reworked(4, "head", "medium"), &list).is_empty());
        assert!(super::super::recompute(&table, &reworked(5, "head", "medium")).is_empty());
    }

    #[test]
    fn the_head_at_its_top_effort_or_an_empty_list_moves_nothing() {
        let list = [rung("head"), rung("mini")];
        assert!(recompute(&table(tier("head", "xhigh")), &reworked(5, "head", "xhigh"), &list).is_empty(), "nothing above");
        assert!(recompute(&table(tier("head", "medium")), &reworked(5, "head", "medium"), &[]).is_empty(), "no list");
        // A tier off the head (the list's head changed since) is below the floor: a step that stays there is not made.
        let moved = [rung("new-head"), rung("head")];
        assert!(recompute(&table(tier("head", "medium")), &reworked(5, "head", "medium"), &moved).is_empty());
        // At its top effort it moves to the new head, which meets the floor.
        let changes = recompute(&table(tier("head", "xhigh")), &reworked(5, "head", "xhigh"), &moved);
        assert_eq!(changes[0].codex.as_ref().and_then(|m| m.to.clone()), Some(tier("new-head", "xhigh")));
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
