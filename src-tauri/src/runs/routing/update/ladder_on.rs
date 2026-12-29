//! The ladders a recompute steps on, without the models that are off: a
//! recompute must never propose a tier the user turned off in Settings › Model.
//! A Claude step keeps walking the 9-rung ladder until a rung of a family on,
//! so it may jump a whole family (Sonnet off: `haiku/high` → `opus/low`).
//!
//! The Codex ladder stays the raw live list (its levels as listed: an empty
//! list of levels means "unknown" to `codex_ladder`, not "all of them") minus
//! the slugs that are not on, so a step up targets only slugs on and a Codex
//! floor on a slug that is off ranks against nothing (no raise).

use super::{step_down, step_up, ActiveModels, Model, Tier};
use crate::runs::routing::codex_ladder::Rung;

/// The next rung up whose family is in `on`.
pub(super) fn step_up_on(t: Tier, on: &[Model]) -> Option<Tier> {
    std::iter::successors(step_up(t), |n| step_up(*n)).find(|n| on.contains(&n.model))
}

/// The next rung down whose family is in `on`.
pub(super) fn step_down_on(t: Tier, on: &[Model]) -> Option<Tier> {
    std::iter::successors(step_down(t), |n| step_down(*n)).find(|n| on.contains(&n.model))
}

/// `list` (live order, the levels each slug lists) without the slugs `active` does not have on.
pub(super) fn codex_rungs_on(list: Vec<Rung>, active: &ActiveModels) -> Vec<Rung> {
    list.into_iter().filter(|r| active.codex.iter().any(|on| on.slug == r.slug)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::{codex, recompute, Basis, Stats};
    use super::*;
    use crate::commands::models::ModelOption;
    use crate::model_policy::EnabledModels;
    use crate::runs::routing::policy::{CodexTier, KindRule};
    use crate::runs::routing::report::TierKey;
    use crate::runs::routing::tier::Effort::{self, *};
    use Model::*;

    fn t(model: Model, effort: Effort) -> Tier {
        Tier::new(model, effort)
    }

    #[test]
    fn a_step_skips_the_rungs_of_families_that_are_off() {
        let no_sonnet = [Haiku, Opus];
        assert_eq!(step_up_on(t(Haiku, High), &no_sonnet), Some(t(Opus, Low)));
        assert_eq!(step_down_on(t(Opus, Low), &no_sonnet), Some(t(Haiku, High)));
        assert_eq!(step_up_on(t(Haiku, Medium), &no_sonnet), Some(t(Haiku, High)), "a step inside a family on");
        assert_eq!(step_up_on(t(Sonnet, High), &[Haiku, Sonnet]), None, "nothing on above");
        assert_eq!(step_down_on(t(Sonnet, Low), &[Sonnet, Opus]), None, "nothing on below");
        assert_eq!(step_up_on(t(Haiku, Low), &[]), None);
        // Every family on: the plain ladder.
        for model in Model::ALL {
            for effort in Effort::ALL {
                assert_eq!(step_up_on(t(model, effort), &Model::ALL), step_up(t(model, effort)));
                assert_eq!(step_down_on(t(model, effort), &Model::ALL), step_down(t(model, effort)));
            }
        }
    }

    fn row(kind: &str, tier: Tier, floor: Tier) -> KindRule {
        KindRule { kind: kind.into(), tier: Some(tier), floor: Some(floor), codex: None, codex_floor: None }
    }

    fn stats(kind: &str, tier: Tier, successes: u32, failures: u32) -> Stats {
        let basis = Basis { samples: successes + failures, successes, failures, objective_successes: successes };
        Stats::from([((kind.to_string(), TierKey::Claude(tier)), basis)])
    }

    #[test]
    fn a_recompute_never_proposes_a_family_that_is_off() {
        let no_sonnet = [Haiku, Opus];
        let failing = stats("test", t(Haiku, High), 0, 5);
        let up = recompute(&[row("test", t(Haiku, High), t(Haiku, Low))], &failing, &no_sonnet);
        assert_eq!(up.apply.iter().map(|c| c.to).collect::<Vec<_>>(), [Some(t(Opus, Low))]);

        let proven = stats("test", t(Haiku, High), 20, 0);
        let down = recompute(&[row("test", t(Opus, Low), t(Haiku, Low))], &proven, &no_sonnet);
        assert_eq!(down.apply.iter().map(|c| c.to).collect::<Vec<_>>(), [Some(t(Haiku, High))]);

        // Opus off: a failing top of Sonnet has nowhere to go.
        let failing = stats("test", t(Sonnet, High), 0, 5);
        assert!(recompute(&[row("test", t(Sonnet, High), t(Sonnet, Low))], &failing, &[Haiku, Sonnet]).is_empty());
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

    fn codex_on(slugs: &[&str]) -> EnabledModels {
        EnabledModels { codex: Some(slugs.iter().map(|s| s.to_string()).collect()), ..EnabledModels::default() }
    }

    #[test]
    fn the_codex_ladder_keeps_only_the_slugs_on() {
        let listed = [option("a", &["medium", "high"]), option("b", &["low", "medium"]), option("c", &[])];
        let list = || Rung::from_options(&listed);
        let active = |slugs: &[&str]| ActiveModels::from_parts(&codex_on(slugs), &listed);
        // The raw levels stay, `c`'s empty list included.
        let kept = codex_rungs_on(list(), &active(&["a", "c"]));
        assert_eq!(kept, vec![list()[0].clone(), list()[2].clone()]);
        assert!(codex_rungs_on(Vec::new(), &active(&["a"])).is_empty());

        // The floor compares on the slugs on: a tier on `c` below its floor on
        // `a` is raised to it; with `a` off the floor is not comparable.
        let mut table = crate::runs::routing::policy::v1_table();
        let implement = table.iter_mut().find(|r| r.kind == "implement").unwrap();
        implement.codex = Some(CodexTier { model: Some("c".into()), effort: "medium".into() });
        implement.codex_floor = Some(CodexTier { model: Some("a".into()), effort: "medium".into() });
        let raised = |slugs: &[&str]| {
            let changes = codex::recompute(&table, &Stats::default(), &codex_rungs_on(list(), &active(slugs)));
            changes.into_iter().filter_map(|c| c.codex?.to).filter_map(|t| t.model).collect::<Vec<_>>()
        };
        assert_eq!(raised(&["a", "b", "c"]), ["a"]);
        assert!(raised(&["b", "c"]).is_empty(), "the floor's slug is off");
        assert!(raised(&["c"]).is_empty());
    }
}
