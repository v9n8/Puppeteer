//! The model a side task, a fallback or a worker may use instead of one that is
//! turned off: one rule, so every safety net picks the same replacement.
//!
//! 1. the model itself while it is on (an alias stays an alias);
//! 2. Claude: the newest id on in the same family; Codex: the nearest slug on in
//!    the catalog order, a tie going toward the head (the stronger one);
//! 3. the engine's own default rule (`commands::models::replacement`);
//! 4. nothing: the caller sets no model and the engine picks.

use super::{is_disabled, EnabledModels};
use crate::commands::models::{preferred, snapshot};
use crate::db::Db;

/// One engine's verified list of the active source, in CLI / catalog order (a
/// model that failed validation left out), and the default it reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub ids: Vec<String>,
    pub reported_default: Option<String>,
}

/// Empty with no scan or when the catalog cannot be read.
pub async fn load_catalog(db: &Db, engine: &str) -> Catalog {
    let caches = match snapshot(db).await {
        Ok(caches) => caches,
        Err(e) => {
            tracing::warn!(event = "model_catalog_read_failed", engine, error = %e);
            return Catalog::default();
        }
    };
    let (map, key) = match engine {
        "claude" => (&caches.claude, &caches.claude_active_key),
        "codex" => (&caches.codex, &caches.codex_active_key),
        _ => return Catalog::default(),
    };
    Catalog {
        ids: caches.models(engine, key).into_iter().map(|m| m.value).collect(),
        reported_default: map.get(key).and_then(|e| e.reported_default.clone()),
    }
}

/// Which step of [`resolve_allowed`] gave the model, for the caller's log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Kept,
    SameFamily,
    NearestSlug,
    EngineDefault,
    NoneLeft,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Kept => "kept",
            Reason::SameFamily => "same_family",
            Reason::NearestSlug => "nearest_slug",
            Reason::EngineDefault => "engine_default",
            Reason::NoneLeft => "none_left",
        }
    }
}

/// The model to use (`None` = set none) and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    pub model: Option<String>,
    pub reason: Reason,
}

/// Fable is a family of its own: the `opus` alias never runs it.
const FAMILIES: &[&str] = &["haiku", "sonnet", "opus", "fable"];

/// The family of a Claude id or alias, by name (`haiku`, `sonnet`, `opus`, `fable`).
pub(crate) fn family(id: &str) -> Option<&'static str> {
    let id = id.to_ascii_lowercase();
    FAMILIES.iter().copied().find(|f| id.contains(f))
}

/// The context variant (`[1m]`), or "" for the plain model.
fn context(id: &str) -> &str {
    id.find('[').map_or("", |i| &id[i..])
}

/// The scan lists a family's newest id first, so the first one on is the newest;
/// one with the same context window wins over one without.
fn same_family(id: &str, on: &[String]) -> Option<String> {
    let f = family(id)?;
    let kin: Vec<&String> = on.iter().filter(|m| family(m) == Some(f)).collect();
    kin.iter().find(|m| context(m) == context(id)).or(kin.first()).map(|m| m.to_string())
}

/// The entry of `listed` nearest to index `from` for which `is_on` holds, a tie
/// going toward the head (the stronger model); `None` when none is on. The one
/// "nearest Codex slug" rule: each caller decides where a slug `listed` lacks starts.
pub fn nearest_slug<'a>(listed: &'a [String], from: usize, is_on: impl Fn(&str) -> bool) -> Option<&'a str> {
    listed
        .iter()
        .enumerate()
        .filter(|(_, id)| is_on(id))
        .min_by_key(|(i, _)| (i.abs_diff(from), *i))
        .map(|(_, id)| id.as_str())
}

/// The slug on closest to `slug` by position in the catalog; a slug the catalog
/// does not list has no position.
fn nearest(slug: &str, ids: &[String], on: &[String]) -> Option<String> {
    let p = ids.iter().position(|id| id == slug)?;
    nearest_slug(ids, p, |id| on.iter().any(|o| o == id)).map(str::to_string)
}

/// The model a run may use for `model` on `engine` (see the module doc).
pub fn resolve_allowed(engine: &str, model: &str, enabled: &EnabledModels, catalog: &Catalog) -> Allowed {
    let model = model.trim();
    if model.is_empty() {
        return Allowed { model: None, reason: Reason::Kept };
    }
    if !is_disabled(engine, model, enabled) {
        return Allowed { model: Some(model.to_string()), reason: Reason::Kept };
    }
    let on: Vec<String> = catalog.ids.iter().filter(|id| !is_disabled(engine, id, enabled)).cloned().collect();
    let near = match engine {
        "claude" => same_family(enabled.resolve_alias(model), &on).map(|m| (m, Reason::SameFamily)),
        "codex" => nearest(model, &catalog.ids, &on).map(|m| (m, Reason::NearestSlug)),
        _ => None,
    };
    let picked = near.or_else(|| {
        preferred(&on, &[catalog.reported_default.as_deref()]).map(|m| (m, Reason::EngineDefault))
    });
    match picked {
        Some((m, reason)) => Allowed { model: Some(m), reason },
        None => Allowed { model: None, reason: Reason::NoneLeft },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::REAL_SCAN;

    fn strings(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    fn claude_on(ids: &[&str]) -> EnabledModels {
        EnabledModels { claude: Some(strings(ids)), ..Default::default() }.with_claude_aliases(
            [
                ("haiku", "claude-haiku-5-5"),
                ("sonnet", "claude-sonnet-5-5"),
                ("fable", "claude-fable-5-1"),
                ("opus[1m]", "claude-opus-5-5[1m]"),
            ]
            .into_iter()
            .map(|(a, id)| (a.to_string(), id.to_string()))
            .collect(),
        )
    }

    fn claude_catalog() -> Catalog {
        Catalog { ids: strings(REAL_SCAN), reported_default: Some("claude-opus-5-5".into()) }
    }

    fn got(model: Option<&str>, reason: Reason) -> Allowed {
        Allowed { model: model.map(str::to_string), reason }
    }

    #[test]
    fn claude_keeps_a_model_that_is_on() {
        let e = claude_on(&["claude-haiku-5-5", "claude-opus-5-5"]);
        let c = claude_catalog();
        assert_eq!(resolve_allowed("claude", " claude-haiku-5-5 ", &e, &c), got(Some("claude-haiku-5-5"), Reason::Kept));
        // An alias whose id is on stays an alias; an alias the scan did not list is not governed.
        assert_eq!(resolve_allowed("claude", "haiku", &e, &c), got(Some("haiku"), Reason::Kept));
        assert_eq!(resolve_allowed("claude", "opus", &e, &c), got(Some("opus"), Reason::Kept));
        assert_eq!(resolve_allowed("claude", "  ", &e, &c), got(None, Reason::Kept));
    }

    #[test]
    fn claude_moves_to_the_newest_model_on_in_the_family() {
        let e = claude_on(&["claude-opus-5-5", "claude-haiku-4-5-20251001", "claude-fable-5-2"]);
        let c = claude_catalog();
        let older_haiku = got(Some("claude-haiku-4-5-20251001"), Reason::SameFamily);
        assert_eq!(resolve_allowed("claude", "claude-haiku-5-5", &e, &c), older_haiku);
        assert_eq!(resolve_allowed("claude", "haiku", &e, &c), older_haiku);
        // `fable` runs 5.1 (not the newest); 5.2 is on.
        assert_eq!(resolve_allowed("claude", "fable", &e, &c), got(Some("claude-fable-5-2"), Reason::SameFamily));
        // Fable is not Opus: an off Opus never lands on Fable.
        let e = claude_on(&["claude-fable-5-2", "claude-opus-4-8"]);
        assert_eq!(resolve_allowed("claude", "claude-opus-5-5", &e, &c), got(Some("claude-opus-4-8"), Reason::SameFamily));
    }

    #[test]
    fn claude_keeps_the_context_window_when_it_can() {
        let ids = ["claude-opus-5-5[1m]", "claude-opus-5-5", "claude-opus-4-8", "claude-opus-4-8[1m]", "claude-opus-4-7"];
        let c = Catalog { ids: strings(&ids), reported_default: None };
        // The plain 4.8 comes first, the 1M one keeps the window.
        let e = claude_on(&["claude-opus-4-8", "claude-opus-4-8[1m]"]);
        assert_eq!(resolve_allowed("claude", "opus[1m]", &e, &c), got(Some("claude-opus-4-8[1m]"), Reason::SameFamily));
        // No 1M Opus on: the family matters more than the window.
        let e = claude_on(&["claude-opus-4-7"]);
        assert_eq!(resolve_allowed("claude", "opus[1m]", &e, &c), got(Some("claude-opus-4-7"), Reason::SameFamily));
        // And a plain model prefers a plain one.
        let e = claude_on(&["claude-opus-4-8[1m]", "claude-opus-4-7"]);
        assert_eq!(resolve_allowed("claude", "claude-opus-5-5", &e, &c), got(Some("claude-opus-4-7"), Reason::SameFamily));
    }

    #[test]
    fn claude_with_no_family_left_takes_the_engine_default() {
        let c = claude_catalog();
        let e = claude_on(&["claude-sonnet-4-6", "claude-opus-5-5"]);
        assert_eq!(resolve_allowed("claude", "haiku", &e, &c), got(Some("claude-opus-5-5"), Reason::EngineDefault));
        // The reported default is off too: the first id on, in CLI order.
        let e = claude_on(&["claude-sonnet-4-6", "claude-opus-4-8"]);
        assert_eq!(resolve_allowed("claude", "haiku", &e, &c), got(Some("claude-opus-4-8"), Reason::EngineDefault));
        // An id on that the catalog does not list is not offered.
        let e = claude_on(&["claude-unlisted"]);
        assert_eq!(resolve_allowed("claude", "haiku", &e, &c), got(None, Reason::NoneLeft));
        assert_eq!(resolve_allowed("claude", "sonnet", &claude_on(&[]), &c), got(None, Reason::NoneLeft));
    }

    fn codex_on(ids: &[&str]) -> EnabledModels {
        EnabledModels { codex: Some(strings(ids)), ..Default::default() }
    }

    fn codex_catalog() -> Catalog {
        Catalog { ids: strings(&["a", "b", "c", "d", "e"]), reported_default: Some("d".into()) }
    }

    #[test]
    fn codex_keeps_a_slug_on_else_moves_to_the_nearest_one() {
        let c = codex_catalog();
        assert_eq!(resolve_allowed("codex", "c", &codex_on(&["c"]), &c), got(Some("c"), Reason::Kept));
        // A tie goes toward the head of the list (the stronger slug).
        assert_eq!(resolve_allowed("codex", "c", &codex_on(&["d", "b"]), &c), got(Some("b"), Reason::NearestSlug));
        assert_eq!(resolve_allowed("codex", "c", &codex_on(&["e"]), &c), got(Some("e"), Reason::NearestSlug));
        assert_eq!(resolve_allowed("codex", "a", &codex_on(&["e", "c"]), &c), got(Some("c"), Reason::NearestSlug));
    }

    #[test]
    fn the_nearest_slug_goes_toward_the_head_on_a_tie() {
        let listed = strings(&["a", "b", "c", "d"]);
        let on = |ids: &'static [&'static str]| move |s: &str| ids.contains(&s);
        assert_eq!(nearest_slug(&listed, 1, on(&["a", "c"])), Some("a"));
        assert_eq!(nearest_slug(&listed, 0, on(&["d"])), Some("d"), "the far side");
        assert_eq!(nearest_slug(&listed, 2, on(&["c", "a"])), Some("c"), "itself when on");
        assert_eq!(nearest_slug(&listed, 1, on(&[])), None);
    }

    #[test]
    fn codex_off_the_catalog_takes_the_engine_default_or_nothing() {
        let c = codex_catalog();
        assert_eq!(resolve_allowed("codex", "gpt-old", &codex_on(&["b", "d"]), &c), got(Some("d"), Reason::EngineDefault));
        assert_eq!(resolve_allowed("codex", "gpt-old", &codex_on(&["b", "e"]), &c), got(Some("b"), Reason::EngineDefault));
        assert_eq!(resolve_allowed("codex", "c", &codex_on(&[]), &c), got(None, Reason::NoneLeft));
        assert_eq!(Reason::NoneLeft.as_str(), "none_left");
    }
}
