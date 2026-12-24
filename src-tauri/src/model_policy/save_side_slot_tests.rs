//! The Codex fallback and the sub-agent model: turned off, a save sets them
//! back to "" (no Codex fallback / the session's model), as run time already does.

use super::*;
use crate::commands::models::fixtures::{memory_db, set};

fn enabled(raw: &str) -> EnabledModels {
    EnabledModels::parse(Some(raw))
}

fn change(place: &str, from: &str, to: &str) -> DefaultChange {
    DefaultChange::setting(place, from, to.to_string())
}

fn places(changes: &[DefaultChange]) -> Vec<&str> {
    changes.iter().map(|c| c.place.as_str()).collect()
}

const SONNET_HAIKU: &str = r#"{"claude":["claude-sonnet-4-6","claude-haiku-4-5"],"codex":["gpt-5.5"]}"#;

#[test]
fn a_codex_fallback_turned_off_goes_off() {
    let slots = DefaultSlots { codex_fallback_model: "gpt-5.4".into(), ..Default::default() };
    assert_eq!(reassign_defaults(&slots, &enabled(SONNET_HAIKU)), vec![change("codex_fallback_model", "gpt-5.4", "")]);
    // Off already, or every Codex model on: nothing moves.
    let off = DefaultSlots { codex_fallback_model: String::new(), ..Default::default() };
    assert!(reassign_defaults(&off, &enabled(SONNET_HAIKU)).is_empty());
    assert!(reassign_defaults(&slots, &enabled(r#"{"claude":[],"codex":null}"#)).is_empty());
}

#[test]
fn a_sub_agent_model_turned_off_goes_back_to_the_sessions() {
    let slots = |m: &str| DefaultSlots { claude_subagent_model: m.into(), ..Default::default() };
    assert_eq!(
        reassign_defaults(&slots("claude-opus-4-8"), &enabled(SONNET_HAIKU)),
        vec![change("claude_subagent_model", "claude-opus-4-8", "")]
    );
    // `default` and `inherit` name no model, even when the scan maps `default` to an id that is off.
    let mapped = enabled(SONNET_HAIKU).with_claude_aliases(
        [("default", "claude-opus-5-5"), ("haiku", "claude-haiku-5-5")]
            .into_iter()
            .map(|(a, id)| (a.to_string(), id.to_string()))
            .collect(),
    );
    for stays in ["", "inherit", "default", "claude-sonnet-4-6"] {
        assert!(reassign_defaults(&slots(stays), &mapped).is_empty(), "{stays:?}");
    }
    // An alias whose model is off moves like an id.
    assert_eq!(reassign_defaults(&slots("haiku"), &mapped), vec![change("claude_subagent_model", "haiku", "")]);
}

#[test]
fn the_new_slots_come_after_the_global_defaults_and_before_projects() {
    let slots = DefaultSlots {
        claude_model: "claude-opus-4-8".into(),
        claude_fallback_model: Some("claude-opus-4-8".into()),
        codex_fallback_model: "gpt-5.4".into(),
        claude_subagent_model: "claude-opus-4-8".into(),
        projects: vec![ProjectModels { id: "p1".into(), name: "A".into(), claude: Some("claude-opus-4-8".into()), ..Default::default() }],
        ..Default::default()
    };
    assert_eq!(
        places(&reassign_defaults(&slots, &enabled(SONNET_HAIKU))),
        vec!["claude_model", "claude_fallback_model", "codex_fallback_model", "claude_subagent_model", "project.default_model_claude"]
    );
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

#[tokio::test]
async fn a_dry_run_lists_both_slots_and_the_save_writes_them() {
    let db = memory_db().await;
    set(&db, "codex_fallback_model", "gpt-5.4").await;
    set(&db, "claude_subagent_model", "claude-opus-4-8").await;
    let dry = save(&db, SONNET_HAIKU, true).await.unwrap().defaults;
    assert!(dry.contains(&change("codex_fallback_model", "gpt-5.4", "")), "{dry:?}");
    assert!(dry.contains(&change("claude_subagent_model", "claude-opus-4-8", "")), "{dry:?}");
    assert_eq!(setting(&db, "codex_fallback_model").await.as_deref(), Some("gpt-5.4"));
    assert_eq!(setting(&db, "claude_subagent_model").await.as_deref(), Some("claude-opus-4-8"));

    assert_eq!(save(&db, SONNET_HAIKU, false).await.unwrap().defaults, dry);
    assert_eq!(setting(&db, "codex_fallback_model").await.as_deref(), Some(""));
    assert_eq!(setting(&db, "claude_subagent_model").await.as_deref(), Some(""));
    // Nothing left to move the second time.
    let again = save(&db, SONNET_HAIKU, false).await.unwrap().defaults;
    assert!(!places(&again).iter().any(|p| *p == "codex_fallback_model" || *p == "claude_subagent_model"), "{again:?}");
}
