//! The effort levels each engine and model take, and the clamp a run's effort
//! goes through before it is stored and sent. A level the run's engine or model
//! does not take moves to the nearest lower one it takes (none lower: the engine
//! picks), and the run log says so, instead of the sidecar dropping it unseen.

use crate::commands::models::ModelOption;
use crate::commands::runs::EFFORT_LEVELS;
use crate::db::Db;

// Claude models without effort / without `xhigh` / without `max`: the same table
// as `claudeEffortLevels` in sidecar/effort-levels.mjs (which the Claude run
// applies) and src/lib/engineOptions.ts (claude-agent-sdk 0.3.319). Rust cannot
// read the JS one, so `the_table_matches_the_sidecar` fails when they drift.
const NO_EFFORT_MODELS: &[&str] = &["claude-opus-4-0", "claude-opus-4-1", "claude-sonnet-4-0", "claude-sonnet-4-5", "claude-haiku-4-5"];
const NO_XHIGH_MODELS: &[&str] = &["claude-opus-4-5", "claude-opus-4-6", "claude-sonnet-4-6"];
const NO_MAX_MODELS: &[&str] = &["claude-opus-4-5"];
/// Codex (app-server `turn/start` effort) has no `max`.
const CODEX_LEVELS: &[&str] = &["low", "medium", "high", "xhigh"];

/// `m` without a trailing `<marker><digits>` (`digits`: that many, else any).
fn strip_numbered(m: &str, marker: &str, digits: Option<usize>) -> String {
    if let Some(at) = m.rfind(marker) {
        let tail = &m[at + marker.len()..];
        if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) && digits.map_or(true, |n| tail.len() == n) {
            return m[..at].to_string();
        }
    }
    m.to_string()
}

/// `us.anthropic.claude-sonnet-4-5-20250929-v1:0`, `claude-opus-4-6[1m]`,
/// `claude-sonnet-4-5@20250929` → the bare model name (`canonicalClaudeModel`).
fn canonical_claude_model(model: &str) -> String {
    let mut m = model.trim().to_lowercase();
    if let Some(at) = m.find("claude-").filter(|at| *at > 0) {
        m = m[at..].to_string();
    }
    if m.ends_with(']') {
        if let Some(at) = m.find('[') {
            m.truncate(at);
        }
    }
    if let Some(at) = m.find(['@', ':']) {
        m.truncate(at);
    }
    strip_numbered(&strip_numbered(&m, "-v", None), "-", Some(8))
}

/// The levels a Claude run on `model` takes; an unknown model, a family alias or
/// the engine default (`None`) takes all five, like the sidecar.
pub fn claude_levels(model: Option<&str>) -> Vec<&'static str> {
    let m = canonical_claude_model(model.unwrap_or_default());
    if m.starts_with("claude-3-") || NO_EFFORT_MODELS.contains(&m.as_str()) {
        return Vec::new();
    }
    EFFORT_LEVELS
        .iter()
        .copied()
        .filter(|l| !(*l == "xhigh" && NO_XHIGH_MODELS.contains(&m.as_str())) && !(*l == "max" && NO_MAX_MODELS.contains(&m.as_str())))
        .collect()
}

/// The levels a Codex run on `model` takes: the catalog's levels for the slug
/// when it lists any (`effortLevelsFor`), else every Codex level.
pub fn codex_levels(model: Option<&str>, listed: &[ModelOption]) -> Vec<&'static str> {
    let narrowed = model.and_then(|m| listed.iter().find(|o| o.value == m)).map(|o| &o.effort_levels).filter(|l| !l.is_empty());
    CODEX_LEVELS.iter().copied().filter(|l| narrowed.map_or(true, |n| n.iter().any(|x| x == l))).collect()
}

/// The levels a run on `engine` + `model` takes; `listed` is the Codex catalog.
pub fn levels_for(engine: &str, model: Option<&str>, listed: &[ModelOption]) -> Vec<&'static str> {
    if engine == "codex" {
        codex_levels(model, listed)
    } else {
        claude_levels(model)
    }
}

/// How run-log lines and errors name `engine`.
pub fn engine_label(engine: &str) -> &'static str {
    if engine == "codex" {
        "Codex"
    } else {
        "Claude"
    }
}

/// A run's effort that its engine or model does not take, and what it runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clamped {
    pub engine: String,
    pub model: Option<String>,
    pub from: String,
    /// `None`: no lower level fits, so the engine picks.
    pub to: Option<String>,
}

impl Clamped {
    /// The run-log line (English, like the other `[log:*]` lines).
    pub fn note(&self) -> String {
        let engine = engine_label(&self.engine);
        let with = self.model.as_deref().map_or_else(|| engine.to_string(), |m| format!("{engine} {m}"));
        let uses = self.to.as_deref().map_or_else(|| "the engine picks the effort".to_string(), |to| format!("this run uses {to}"));
        format!("[log:info] Effort {} does not work with {with}, so {uses}.\n", self.from)
    }
}

/// `effort` as a run on `engine` + `model` can use it: kept when taken, else the
/// highest taken level below it, else `None` (the engine picks). Only lowers, so a
/// run never asks for more than it was given.
pub fn clamp(engine: &str, model: Option<&str>, effort: Option<String>, listed: &[ModelOption]) -> (Option<String>, Option<Clamped>) {
    let Some(from) = effort else { return (None, None) };
    let levels = levels_for(engine, model, listed);
    if levels.contains(&from.as_str()) {
        return (Some(from), None);
    }
    let rank = EFFORT_LEVELS.iter().position(|l| *l == from);
    let to = rank.and_then(|r| EFFORT_LEVELS[..r].iter().rev().find(|l| levels.contains(l))).map(|l| l.to_string());
    let clamped = Clamped { engine: engine.to_string(), model: model.map(str::to_string), from, to: to.clone() };
    (to, Some(clamped))
}

/// [`clamp`] for a run that is starting or resuming, with the Codex catalog of
/// the active source; a clamp leaves an `effort_clamped` event.
pub async fn clamp_for_run(db: &Db, run_id: &str, engine: &str, model: Option<&str>, effort: Option<String>) -> (Option<String>, Option<Clamped>) {
    let listed = if engine == "codex" && effort.is_some() {
        crate::commands::models::active_discovered_models(db).await
    } else {
        Vec::new()
    };
    let (effort, clamped) = clamp(engine, model, effort, &listed);
    if let Some(c) = &clamped {
        tracing::info!(event = "effort_clamped", run_id, engine, model = ?model, from = %c.from, to = ?c.to);
    }
    (effort, clamped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::runs::{fallback_effort, resolve_effort};

    fn option(slug: &str, efforts: &[&str]) -> ModelOption {
        let effort_levels = efforts.iter().map(|s| s.to_string()).collect();
        ModelOption { value: slug.into(), label: slug.into(), description: None, effort_levels, context_window: None }
    }

    fn run(engine: &str, model: Option<&str>, effort: &str, listed: &[ModelOption]) -> Option<String> {
        clamp(engine, model, Some(effort.to_string()), listed).0
    }

    #[test]
    fn codex_max_clamps_to_xhigh() {
        let (effort, clamped) = clamp("codex", Some("gpt-5.5"), Some("max".into()), &[]);
        assert_eq!(effort.as_deref(), Some("xhigh"));
        let clamped = clamped.expect("clamped");
        assert_eq!((clamped.from.as_str(), clamped.to.as_deref()), ("max", Some("xhigh")));
        // No model named (the engine default): the same.
        assert_eq!(run("codex", None, "max", &[]).as_deref(), Some("xhigh"));
    }

    #[test]
    fn codex_catalog_levels_narrow_the_clamp() {
        let listed = [option("gpt-a", &["low", "medium", "high"]), option("gpt-b", &[])];
        assert_eq!(run("codex", Some("gpt-a"), "xhigh", &listed).as_deref(), Some("high"));
        assert_eq!(run("codex", Some("gpt-a"), "max", &listed).as_deref(), Some("high"));
        // A slug the catalog lists without levels, or does not list: every Codex level.
        assert_eq!(run("codex", Some("gpt-b"), "xhigh", &listed).as_deref(), Some("xhigh"));
        assert_eq!(run("codex", Some("gpt-z"), "xhigh", &listed).as_deref(), Some("xhigh"));
        // Nothing lower listed: the engine picks.
        let high_only = [option("gpt-h", &["high"])];
        assert_eq!(clamp("codex", Some("gpt-h"), Some("medium".into()), &high_only), (None, Some(Clamped {
            engine: "codex".into(),
            model: Some("gpt-h".into()),
            from: "medium".into(),
            to: None,
        })));
    }

    #[test]
    fn claude_model_without_max_clamps_down() {
        assert_eq!(run("claude", Some("claude-opus-4-5"), "max", &[]).as_deref(), Some("high"));
        assert_eq!(run("claude", Some("claude-opus-4-6"), "xhigh", &[]).as_deref(), Some("high"));
        assert_eq!(run("claude", Some("claude-opus-4-6"), "max", &[]).as_deref(), Some("max"));
        // Provider ids and suffixes name the same model.
        assert_eq!(run("claude", Some("us.anthropic.claude-opus-4-5-20251101-v1:0"), "max", &[]).as_deref(), Some("high"));
        assert_eq!(run("claude", Some("claude-opus-4-6[1m]"), "xhigh", &[]).as_deref(), Some("high"));
    }

    #[test]
    fn claude_model_without_effort_gets_engine_pick() {
        for model in ["claude-sonnet-4-5", "claude-haiku-4-5-20251001", "claude-3-7-sonnet-latest"] {
            let (effort, clamped) = clamp("claude", Some(model), Some("low".into()), &[]);
            assert_eq!(effort, None, "{model}");
            assert_eq!(clamped.and_then(|c| c.to), None, "{model}");
        }
    }

    #[test]
    fn taken_level_is_kept() {
        for (engine, model, level) in [("claude", None, "max"), ("claude", Some("opus"), "max"), ("claude", Some("claude-opus-5-5"), "xhigh"), ("codex", Some("gpt-5.5"), "xhigh")] {
            assert_eq!(clamp(engine, model, Some(level.into()), &[]), (Some(level.to_string()), None), "{engine} {model:?}");
        }
    }

    #[test]
    fn none_stays_none() {
        assert_eq!(clamp("codex", None, None, &[]), (None, None));
        assert_eq!(clamp("claude", Some("claude-sonnet-4-5"), None, &[]), (None, None));
    }

    #[tokio::test]
    async fn worker_pick_is_clamped_like_any_run() {
        let db = crate::commands::models::fixtures::memory_db().await;
        crate::commands::models::fixtures::set(&db, crate::conductor::defaults::WORKER_EFFORT_SETTING, "max").await;
        let (pick, _) = crate::conductor::defaults::worker_effort(&db, None).await;
        // The worker's pick reaches the run as its effort override.
        let effort = resolve_effort(pick, fallback_effort(None, None, ""));
        assert_eq!(effort.as_deref(), Some("max"));
        assert_eq!(clamp_for_run(&db, "w1", "codex", Some("gpt-5.5"), effort.clone()).await.0.as_deref(), Some("xhigh"));
        assert_eq!(clamp_for_run(&db, "w1", "claude", Some("claude-opus-4-5"), effort).await.0.as_deref(), Some("high"));
    }

    #[test]
    fn note_names_engine_and_target() {
        let (_, codex) = clamp("codex", None, Some("max".into()), &[]);
        assert_eq!(codex.expect("clamped").note(), "[log:info] Effort max does not work with Codex, so this run uses xhigh.\n");
        let (_, claude) = clamp("claude", Some("claude-opus-4-5"), Some("max".into()), &[]);
        assert_eq!(claude.expect("clamped").note(), "[log:info] Effort max does not work with Claude claude-opus-4-5, so this run uses high.\n");
        let (_, none) = clamp("claude", Some("claude-sonnet-4-5"), Some("high".into()), &[]);
        assert_eq!(
            none.expect("clamped").note(),
            "[log:info] Effort high does not work with Claude claude-sonnet-4-5, so the engine picks the effort.\n"
        );
    }

    #[test]
    fn the_table_matches_the_sidecar() {
        let quoted = |ids: &[&str]| ids.iter().map(|i| format!("'{i}'")).collect::<Vec<_>>().join(", ");
        let sidecar = include_str!("../../../sidecar/effort-levels.mjs").replace("\r\n", "\n");
        let ui = include_str!("../../../src/lib/engineOptions.ts").replace("\r\n", "\n");
        for (js, ts, ids) in [
            ("NO_EFFORT_MODELS", "CLAUDE_NO_EFFORT", NO_EFFORT_MODELS),
            ("NO_XHIGH_MODELS", "CLAUDE_NO_XHIGH", NO_XHIGH_MODELS),
            ("NO_MAX_MODELS", "CLAUDE_NO_MAX", NO_MAX_MODELS),
        ] {
            assert!(sidecar.contains(&format!("const {js} = [{}]\n", quoted(ids))), "sidecar {js}");
            assert!(ui.contains(&format!("const {ts} = [{}]\n", quoted(ids))), "ui {ts}");
        }
        assert!(ui.contains(&format!("const CODEX_EFFORT_LEVELS: EffortLevel[] = [{}]\n", quoted(CODEX_LEVELS))));
    }
}
