//! The tier ladder of a Codex worker, for [`super::escalate`] and the policy
//! update's Codex tiers. Pure: the
//! caller hands in the live Codex model list (`active_discovered_models`, a
//! settings read), so nothing here spawns a process or invents a model.
//!
//! The effort goes up first, on the levels the worker's model lists. At its top
//! level the model moves one entry toward the head of the list: Codex lists its
//! default / recommended model first, so an entry further down may be a smaller
//! one (a `-mini`). A worker on the head model stops at its top effort.

use std::cmp::Ordering;

use serde::Serialize;

use super::policy::CodexTier;
use crate::commands::models::ModelOption;

/// One live Codex model: its slug and the effort levels it lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rung {
    pub slug: String,
    pub efforts: Vec<String>,
}

impl Rung {
    /// The cached options in their list order; an option without a slug is dropped.
    pub fn from_options(models: &[ModelOption]) -> Vec<Rung> {
        models
            .iter()
            .filter(|m| !m.value.trim().is_empty())
            .map(|m| Rung { slug: m.value.trim().to_string(), efforts: m.effort_levels.clone() })
            .collect()
    }
}

/// The retry's tier: `model` is set only when the model changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub model: Option<String>,
    pub effort: String,
}

/// Effort levels by rank. Only these pass the resume's effort check
/// (`commands::runs::EFFORT_LEVELS`, minus Claude's `max`); a level Codex lists
/// beyond them (`minimal`, `none`) would be dropped there and the retry would
/// run on the same tier.
pub const LEVELS: [&str; 4] = ["low", "medium", "high", "xhigh"];
/// A model whose levels no one knows steps through these only.
const UNKNOWN_MODEL_LEVELS: [&str; 3] = ["low", "medium", "high"];
/// The lowest effort of the app's Codex floor.
const FLOOR_EFFORT: &str = "medium";
/// The lowest effort of the app's light Codex tier (kinds that only look things up).
const LIGHT_EFFORT: &str = "low";

fn rank(level: &str) -> Option<usize> {
    LEVELS.iter().position(|l| *l == level.trim())
}

/// How `a` stands to `b` on `list` (the slugs on, live order): a slug nearer
/// the head is higher (Codex lists its strongest first), the same slug goes by
/// effort rank in [`LEVELS`]. `None` = not comparable: a slug `list` lacks or an
/// effort outside [`LEVELS`], so a caller never refuses, raises or lowers on a
/// guess. Whether a slug takes the effort is not asked here.
pub fn compare_tiers(a: &CodexTier, b: &CodexTier, list: &[Rung]) -> Option<Ordering> {
    let at = |t: &CodexTier| list.iter().position(|r| Some(r.slug.as_str()) == t.model.as_deref().map(str::trim));
    let (at_a, at_b, rank_a, rank_b) = (at(a), at(b), rank(&a.effort), rank(&b.effort));
    Some(at_b?.cmp(&at_a?).then(rank_a?.cmp(&rank_b?)))
}

/// The ranks of `levels` that are in [`LEVELS`], deduplicated, low to high.
fn ranked(levels: &[String]) -> Vec<usize> {
    let mut out: Vec<usize> = levels.iter().filter_map(|l| rank(l)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The app's Codex floor, where a new Codex cell is seeded and below which the
/// table warns: the head of the live list (Codex's default / recommended model)
/// at its lowest listed level at or above [`FLOOR_EFFORT`] (the floor effort
/// itself when its levels are not known). `None`: no list, or a head that
/// lists no such level. A row's own floor is [`super::policy::KindRule::codex_floor`].
pub fn floor(list: &[Rung]) -> Option<(String, String)> {
    head_at_least(list, FLOOR_EFFORT)
}

/// The app's light Codex tier, seeded on [`super::app_version::LIGHT_KINDS`]:
/// effort only, the head of the live list's lowest listed level at or above
/// [`LIGHT_EFFORT`] (that level when its levels are not known), and no model.
/// Codex 0.179.0's `spawn_agent` text says its sub-agents "inherit your
/// current model by default" ("Omit `model` to use that preferred default"),
/// so a look-up sub-agent runs on the session's model, never a stronger one.
/// `None`: no list.
pub fn light(list: &[Rung]) -> Option<String> {
    head_at_least(list, LIGHT_EFFORT).map(|(_, effort)| effort)
}

/// The head of `list` at its lowest listed level at or above `level` (`level`
/// itself when its levels are not known); `None`: no list, or no such level.
fn head_at_least(list: &[Rung], level: &str) -> Option<(String, String)> {
    let head = list.first()?;
    let at_least = rank(level)?;
    let levels = ranked(&head.efforts);
    let effort = if levels.is_empty() { Some(at_least) } else { levels.into_iter().find(|r| *r >= at_least) }?;
    Some((head.slug.clone(), LEVELS[effort].to_string()))
}

/// The tier one step above `model` at `effort`, or `None` at the top. An
/// unset effort (the engine picked it) has no known tier, so it is not raised.
pub fn next_up(model: Option<&str>, effort: Option<&str>, list: &[Rung]) -> Option<Step> {
    let current = rank(effort?)?;
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let at = model.and_then(|m| list.iter().position(|r| r.slug == m));
    let levels = at.map(|i| ranked(&list[i].efforts)).unwrap_or_default();
    let (Some(at), false) = (at, levels.is_empty()) else {
        // The model's levels are unknown: the effort goes up, the model never changes.
        return UNKNOWN_MODEL_LEVELS
            .iter()
            .filter_map(|l| rank(l))
            .find(|r| *r > current)
            .map(|r| Step { model: None, effort: LEVELS[r].to_string() });
    };
    if let Some(r) = levels.into_iter().find(|r| *r > current) {
        return Some(Step { model: None, effort: LEVELS[r].to_string() });
    }
    // Toward the head; a model that cannot take this effort is passed over.
    list[..at].iter().rev().filter(|c| Some(c.slug.as_str()) != model).find_map(|c| {
        ranked(&c.efforts)
            .into_iter()
            .find(|r| *r >= current)
            .map(|r| Step { model: Some(c.slug.clone()), effort: LEVELS[r].to_string() })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rung(slug: &str, efforts: &[&str]) -> Rung {
        Rung { slug: slug.into(), efforts: efforts.iter().map(|e| e.to_string()).collect() }
    }

    const ALL: [&str; 4] = ["low", "medium", "high", "xhigh"];

    fn effort(e: &str) -> Option<Step> {
        Some(Step { model: None, effort: e.into() })
    }

    fn model(m: &str, e: &str) -> Option<Step> {
        Some(Step { model: Some(m.into()), effort: e.into() })
    }

    #[test]
    fn the_effort_goes_up_on_the_models_own_levels() {
        let list = [rung("a", &ALL)];
        assert_eq!(next_up(Some("a"), Some("low"), &list), effort("medium"));
        assert_eq!(next_up(Some("a"), Some("medium"), &list), effort("high"));
        assert_eq!(next_up(Some("a"), Some("high"), &list), effort("xhigh"));
        // Listed out of order: still by rank; a level the model skips is skipped.
        let list = [rung("a", &["xhigh", "low", "high"])];
        assert_eq!(next_up(Some("a"), Some("low"), &list), effort("high"));
        assert_eq!(next_up(Some("a"), Some("medium"), &list), effort("high"));
    }

    #[test]
    fn at_the_top_effort_the_model_moves_toward_the_head_of_the_list() {
        let list = [rung("head", &ALL), rung("mid", &ALL), rung("mini", &ALL)];
        assert_eq!(next_up(Some("mid"), Some("xhigh"), &list), model("head", "xhigh"));
        assert_eq!(next_up(Some("mini"), Some("xhigh"), &list), model("mid", "xhigh"), "one entry, not the head");
        // A model further down is never a step up.
        assert_eq!(next_up(Some("head"), Some("xhigh"), &list), None);
        // An entry that cannot take the effort is passed over.
        let list = [rung("head", &ALL), rung("mid", &["low", "medium", "high"]), rung("w", &ALL)];
        assert_eq!(next_up(Some("w"), Some("xhigh"), &list), model("head", "xhigh"));
        let list = [rung("head", &ALL), rung("mid", &[]), rung("w", &ALL)];
        assert_eq!(next_up(Some("w"), Some("xhigh"), &list), model("head", "xhigh"));
        // The effort never goes down: the lowest level at or above it.
        let list = [rung("b", &["high", "xhigh"]), rung("a", &["low", "medium"])];
        assert_eq!(next_up(Some("a"), Some("medium"), &list), model("b", "high"));
        // List order wins over names.
        let list = [rung("z-small", &ALL), rung("a-big", &ALL)];
        assert_eq!(next_up(Some("a-big"), Some("xhigh"), &list), model("z-small", "xhigh"));
    }

    #[test]
    fn the_head_model_at_its_top_effort_has_nothing_above() {
        let list = [rung("head", &ALL), rung("w", &ALL)];
        assert_eq!(next_up(Some("head"), Some("xhigh"), &list), None);
        // The head still steps its effort first.
        assert_eq!(next_up(Some("head"), Some("high"), &list), effort("xhigh"));
        // Every entry toward the head unable to take the effort: nothing above.
        let list = [rung("a", &["low"]), rung("b", &["medium"]), rung("w", &ALL)];
        assert_eq!(next_up(Some("w"), Some("xhigh"), &list), None);
    }

    #[test]
    fn without_a_known_model_only_the_effort_goes_up() {
        let other = [rung("other", &ALL)];
        let bare = [rung("other", &ALL), rung("w", &[])];
        for list in [&[][..], &other[..], &bare[..]] {
            assert_eq!(next_up(Some("w"), Some("low"), list), effort("medium"));
            assert_eq!(next_up(Some("w"), Some("medium"), list), effort("high"));
            assert_eq!(next_up(Some("w"), Some("high"), list), None);
            assert_eq!(next_up(Some("w"), Some("xhigh"), list), None);
        }
    }

    #[test]
    fn an_unset_effort_or_model_is_never_guessed() {
        let list = [rung("head", &ALL), rung("w", &ALL)];
        assert_eq!(next_up(Some("w"), None, &list), None);
        assert_eq!(next_up(Some("w"), Some("max"), &list), None);
        assert_eq!(next_up(Some("w"), Some("turbo"), &list), None);
        assert_eq!(next_up(None, Some("low"), &list), effort("medium"));
        assert_eq!(next_up(Some("  "), Some("high"), &list), None);
    }

    #[test]
    fn levels_codex_lists_that_a_run_cannot_take_are_ignored() {
        let list = [rung("head", &["minimal", "none", "high", "xhigh"]), rung("w", &["minimal", "low", "none"])];
        assert_eq!(next_up(Some("w"), Some("low"), &list), model("head", "high"));
        assert_eq!(next_up(Some("w"), Some("minimal"), &list), None, "not a level a run takes");
        let runnable: Vec<&str> = crate::commands::runs::EFFORT_LEVELS.iter().copied().filter(|e| *e != "max").collect();
        assert_eq!(LEVELS.to_vec(), runnable);
    }

    /// The app's Codex floor is the head of the list at `medium` or above.
    #[test]
    fn the_codex_floor_is_the_head_of_the_list_at_medium() {
        let list = [rung("head", &ALL), rung("w", &ALL)];
        assert_eq!(floor(&list), Some(("head".into(), "medium".into())));
        assert_eq!(floor(&[rung("head", &["low", "high", "xhigh"])]), Some(("head".into(), "high".into())), "its lowest level above");
        assert_eq!(floor(&[rung("head", &[])]), Some(("head".into(), "medium".into())), "levels not known");
        assert_eq!(floor(&[rung("head", &["low"])]), None);
        assert_eq!(floor(&[]), None);
    }

    /// The app's light Codex tier is an effort only: the head's lowest level
    /// at `low` or above, no slug; the floor on the same lists does not move.
    #[test]
    fn the_light_tier_is_the_head_at_its_lowest_level_from_low() {
        let at = |e: &str| Some(("head".to_string(), e.to_string()));
        let effort = |e: &str| Some(e.to_string());
        let three = [rung("head", &["low", "medium", "high"]), rung("w", &ALL)];
        assert_eq!(light(&three), effort("low"));
        assert_eq!(floor(&three), at("medium"));
        let from_medium = [rung("head", &["medium", "high"])];
        assert_eq!(light(&from_medium), effort("medium"), "its lowest level above");
        assert_eq!(floor(&from_medium), at("medium"));
        assert_eq!(light(&[rung("head", &[])]), effort("low"), "levels not known");
        assert_eq!(light(&[rung("head", &["minimal"])]), effort("low"), "no level a run takes: not known");
        assert_eq!(floor(&[rung("head", &["minimal"])]), at("medium"));
        assert_eq!(light(&[]), None);
    }

    /// Model first by list position, then effort; a slug off the list or an
    /// effort outside the levels is not comparable.
    #[test]
    fn codex_tiers_compare_by_list_position_then_effort() {
        use std::cmp::Ordering::*;
        let tier = |m: &str, e: &str| CodexTier { model: Some(m.into()), effort: e.into() };
        let list = [rung("head", &ALL), rung("mini", &ALL)];
        let cmp = |a: CodexTier, b: CodexTier| compare_tiers(&a, &b, &list);
        assert_eq!(cmp(tier("head", "low"), tier("mini", "xhigh")), Some(Greater), "model first");
        assert_eq!(cmp(tier("mini", "xhigh"), tier("head", "low")), Some(Less));
        assert_eq!(cmp(tier("head", "medium"), tier("head", "high")), Some(Less));
        assert_eq!(cmp(tier("head", "medium"), tier("head", "medium")), Some(Equal));
        assert_eq!(cmp(tier(" head ", "medium"), tier("head", "medium")), Some(Equal), "a slug is trimmed");
        assert_eq!(cmp(tier("old", "medium"), tier("head", "medium")), None, "not in the list");
        assert_eq!(cmp(tier("head", "medium"), tier("old", "medium")), None);
        assert_eq!(cmp(tier("head", "minimal"), tier("head", "low")), None, "not a level");
        assert_eq!(cmp(tier("head", "low"), tier("mini", "turbo")), None, "an unknown effort, models apart");
        assert_eq!(compare_tiers(&tier("head", "low"), &tier("head", "low"), &[]), None, "no list");
        // Effort only names no slug: never compared, so never refused or raised.
        let effort_only = CodexTier { model: None, effort: "low".into() };
        assert_eq!(cmp(effort_only.clone(), tier("head", "low")), None);
        assert_eq!(cmp(tier("mini", "low"), effort_only.clone()), None);
        assert_eq!(cmp(effort_only.clone(), effort_only), None);
        // The slug's own levels are not asked: `mini` lists no `xhigh` here.
        let list = [rung("head", &ALL), rung("mini", &["low"])];
        assert_eq!(compare_tiers(&tier("mini", "xhigh"), &tier("mini", "low"), &list), Some(Greater));
    }

    #[test]
    fn rungs_come_from_the_cached_options() {
        let option = |value: &str, levels: &[&str]| ModelOption {
            value: value.into(),
            label: value.into(),
            description: None,
            effort_levels: levels.iter().map(|e| e.to_string()).collect(),
            context_window: None,
        };
        let rungs = Rung::from_options(&[option("gpt-a", &["low", "high"]), option(" ", &["low"]), option("gpt-b", &[])]);
        assert_eq!(rungs, vec![rung("gpt-a", &["low", "high"]), rung("gpt-b", &[])]);
    }
}
