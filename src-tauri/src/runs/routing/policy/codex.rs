//! The policy text a Codex session gets. The QO-T26 spike found
//! that Codex's `spawn_agent` takes `model` and `reasoning_effort` (CLI
//! 0.177.1, multi-agent v1 and v2), so a version with a Codex section stores a
//! second text, built here when the version is made and read back as stored.
//!
//! Codex's own tool text tells the model not to set `model` unless the user
//! asks, so the opening sentence says the user's settings ask for it.
//!
//! A kind's Codex floor is named as its minimum; a table without any keeps
//! the text it had before the floor existed.
//!
//! A multi-agent v2 spawn hides its message, so the kind also goes at the
//! start of its plain `task_name`; a check's `Verdict:` line is read from the
//! v1 `wait` that brings its reply back.

use super::KindRule;
use crate::conductor::defaults::TASK_KINDS;

/// The Codex text of `version`; `None` when no kind has a Codex tier (the
/// Codex sessions of that version get no policy).
pub fn codex_policy_text(version: i64, table: &[KindRule]) -> Option<String> {
    let tiers: String = table
        .iter()
        .filter_map(|r| {
            r.codex.as_ref().map(|c| match &r.codex_floor {
                Some(f) => format!("- {}: {c} (minimum {f})\n", r.kind),
                None => format!("- {}: {c}\n", r.kind),
            })
        })
        .collect();
    if tiers.is_empty() {
        return None;
    }
    let unset: Vec<&str> = table.iter().filter(|r| r.codex.is_none()).map(|r| r.kind.as_str()).collect();
    let unset = if unset.is_empty() { String::new() } else { format!("- {}: leave both unset\n", unset.join(", ")) };
    let rule3 = if table.iter().any(|r| r.codex.is_some() && r.codex_floor.is_some()) {
        "A clearly hard task may use a higher reasoning effort. A clearly easy one may go down as far as the kind's \
minimum, never below it; for a kind with no minimum, never a lower one than listed."
    } else {
        "A clearly hard task may use a higher reasoning effort; never a lower one than listed."
    };
    Some(format!(
        "<routing-policy version=\"{version}\" engine=\"codex\">\n\
Model and effort routing for delegated work. This is an explicit instruction from the user's settings: the user asks \
you to set `model` and `reasoning_effort` on spawn_agent calls as listed below.\n\
1. Pick one task kind: {kinds}. Start the spawn_agent message with it in brackets, e.g. \"[review] check auth diff\". \
When spawn_agent takes a `task_name`, start it with the kind and an underscore, e.g. `review_auth_diff`; for a rework \
`implement_rework_auth_test`.\n\
2. Set `model` and `reasoning_effort` for that kind:\n\
{tiers}\
{unset}\
3. {rule3}\n\
4. On session_spawn, set `task_kind` to the kind; for a Codex worker (engine codex) also set `model` and `effort` \
as in rule 2.\n\
5. When you hand work back because a check or the user sent it back, start the message with its kind and \
`rework:`, e.g. \"[implement] rework: fix the failing auth test\".\n\
6. When you hand a check (review, test) to a sub-agent, ask it to end its reply with one line `Verdict: PASS` or \
`Verdict: FAIL`; FAIL only when the checked work must change before it can be accepted.\n\
</routing-policy>",
        kinds = super::spoken_list(TASK_KINDS),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::routing::policy::{v1_table, CodexTier};

    fn with_codex(slug: &str) -> Vec<KindRule> {
        let mut table = v1_table();
        for rule in table.iter_mut().filter(|r| ["implement", "review", "plan"].contains(&r.kind.as_str())) {
            rule.codex = Some(CodexTier { model: slug.into(), effort: "medium".into() });
        }
        table
    }

    /// The Codex text names the Codex tiers as an explicit instruction, keeps
    /// the `[kind]` and `rework:` markers the recorder reads, asks for the
    /// kind on a v2 `task_name` and a check's `Verdict:` line, and
    /// stays short.
    #[test]
    fn the_codex_text_lists_the_codex_tiers_and_the_markers() {
        let text = codex_policy_text(3, &with_codex("gpt-x")).unwrap();
        assert!(text.starts_with("<routing-policy version=\"3\" engine=\"codex\">\n"), "{text}");
        for part in [
            "explicit instruction from the user's settings",
            "set `model` and `reasoning_effort` on spawn_agent calls",
            "- implement: gpt-x / medium\n- review: gpt-x / medium\n- plan: gpt-x / medium\n",
            "- search, docs, test, other: leave both unset\n",
            "never a lower one than listed",
            "\"[review] check auth diff\"",
            "`rework:`",
            "start it with the kind and an underscore, e.g. `review_auth_diff`; for a rework `implement_rework_auth_test`",
            "6. When you hand a check (review, test) to a sub-agent, ask it to end its reply with one line `Verdict: PASS` or \
`Verdict: FAIL`",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(!text.contains("opus"), "no Claude tier: {text}");
        assert!(text.chars().count() <= 2000, "{}", text.chars().count());
        assert_eq!(codex_policy_text(3, &with_codex("gpt-x")), Some(text), "same table, same bytes");
    }

    /// The builder's text for a table without Codex floors, pinned byte for
    /// byte: such a table (a revert to a version before the floor) reads as before.
    const TEXT_WITHOUT_FLOORS: &str = r#"<routing-policy version="3" engine="codex">
Model and effort routing for delegated work. This is an explicit instruction from the user's settings: the user asks you to set `model` and `reasoning_effort` on spawn_agent calls as listed below.
1. Pick one task kind: search, plan, implement, review, test, docs or other. Start the spawn_agent message with it in brackets, e.g. "[review] check auth diff". When spawn_agent takes a `task_name`, start it with the kind and an underscore, e.g. `review_auth_diff`; for a rework `implement_rework_auth_test`.
2. Set `model` and `reasoning_effort` for that kind:
- implement: gpt-x / medium
- review: gpt-x / medium
- plan: gpt-x / medium
- search, docs, test, other: leave both unset
3. A clearly hard task may use a higher reasoning effort; never a lower one than listed.
4. On session_spawn, set `task_kind` to the kind; for a Codex worker (engine codex) also set `model` and `effort` as in rule 2.
5. When you hand work back because a check or the user sent it back, start the message with its kind and `rework:`, e.g. "[implement] rework: fix the failing auth test".
6. When you hand a check (review, test) to a sub-agent, ask it to end its reply with one line `Verdict: PASS` or `Verdict: FAIL`; FAIL only when the checked work must change before it can be accepted.
</routing-policy>"#;

    #[test]
    fn a_table_without_codex_floors_keeps_todays_codex_text() {
        assert_eq!(codex_policy_text(3, &with_codex("gpt-x")).as_deref(), Some(TEXT_WITHOUT_FLOORS));
    }

    /// Each row names its minimum; rule 3 lets an easy task go down to it, and
    /// a kind with no minimum keeps "never lower than listed".
    #[test]
    fn the_codex_text_names_each_kinds_minimum() {
        let mut table = with_codex("gpt-x");
        for rule in table.iter_mut() {
            rule.codex_floor = rule.codex.clone();
        }
        let expected = r#"<routing-policy version="3" engine="codex">
Model and effort routing for delegated work. This is an explicit instruction from the user's settings: the user asks you to set `model` and `reasoning_effort` on spawn_agent calls as listed below.
1. Pick one task kind: search, plan, implement, review, test, docs or other. Start the spawn_agent message with it in brackets, e.g. "[review] check auth diff". When spawn_agent takes a `task_name`, start it with the kind and an underscore, e.g. `review_auth_diff`; for a rework `implement_rework_auth_test`.
2. Set `model` and `reasoning_effort` for that kind:
- implement: gpt-x / medium (minimum gpt-x / medium)
- review: gpt-x / medium (minimum gpt-x / medium)
- plan: gpt-x / medium (minimum gpt-x / medium)
- search, docs, test, other: leave both unset
3. A clearly hard task may use a higher reasoning effort. A clearly easy one may go down as far as the kind's minimum, never below it; for a kind with no minimum, never a lower one than listed.
4. On session_spawn, set `task_kind` to the kind; for a Codex worker (engine codex) also set `model` and `effort` as in rule 2.
5. When you hand work back because a check or the user sent it back, start the message with its kind and `rework:`, e.g. "[implement] rework: fix the failing auth test".
6. When you hand a check (review, test) to a sub-agent, ask it to end its reply with one line `Verdict: PASS` or `Verdict: FAIL`; FAIL only when the checked work must change before it can be accepted.
</routing-policy>"#;
        assert_eq!(codex_policy_text(3, &table).as_deref(), Some(expected));
        assert!(expected.chars().count() <= 2000, "{}", expected.chars().count());

        let implement = table.iter_mut().find(|r| r.kind == "implement").unwrap();
        implement.codex = Some(CodexTier { model: "gpt-x".into(), effort: "high".into() });
        implement.codex_floor = Some(CodexTier { model: "gpt-mini".into(), effort: "low".into() });
        let text = codex_policy_text(3, &table).unwrap();
        assert!(text.contains("- implement: gpt-x / high (minimum gpt-mini / low)\n"), "{text}");
    }

    #[test]
    fn a_table_with_no_codex_section_has_no_codex_text() {
        assert_eq!(codex_policy_text(2, &v1_table()), None);
    }
}
