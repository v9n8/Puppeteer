//! SE-56: what a side chat's model is told about being a side chat. Sent as a
//! seed before the first prompt of every side chat spawn (Claude
//! `PUPPETEER_SEED_STYLE`, Codex `PUPPETEER_CODEX_SEED_STYLE`), never in the
//! recorded append: that one is the main session's, byte for byte, and the
//! prompt cache depends on it (`runs::claude_prompt`). A side chat holds the
//! main session's whole history, so without this a turn woken by a background
//! task it started can carry on the main session's plan.

/// The guidance (fixed English, model-facing; no i18n).
pub const GUIDANCE: &str = "<side-chat>
This is a side chat: a fork of the main session, opened beside it so the user can ask a side question. You hold the main session's history, but the main session keeps running on its own and owns its plan and its work.
- Answer the user's question in this side chat, then end your turn.
- Do not start background waits or watchers: no Bash or terminal command run in the background, no Monitor, no background subagent, no polling or sleep loop that waits on something.
- Do not continue, redo or take over the main session's plan or work, and do not edit files the main session is working on, unless the user asks for that in this side chat.
- If a background task finished and woke this side chat, only report briefly what it found and end the turn.
</side-chat>";

/// [`GUIDANCE`] in the `<session-framing>` wrapper the other seeds use, so a
/// transcript read back drops it (`conductor::strip_session_framing`).
pub fn seed() -> String {
    format!(
        "<session-framing>\nThe following are standing instructions for this whole session \
(they apply to this and every later turn; do not reply to them directly):\n\n{GUIDANCE}\n</session-framing>"
    )
}

/// `seed` with the side chat block appended last (nearest the user's words);
/// unchanged when `side_chat` is false.
pub fn join(seed: Option<String>, side_chat: bool) -> Option<String> {
    if !side_chat {
        return seed;
    }
    crate::runs::language_prompt::join_seeds(seed, Some(self::seed()))
}

/// `env` with the side chat block joined into `key`'s value (added when
/// absent); returned unchanged when `side_chat` is false.
pub fn with_seed(
    mut env: Vec<(&'static str, String)>,
    key: &'static str,
    side_chat: bool,
) -> Vec<(&'static str, String)> {
    if !side_chat {
        return env;
    }
    match env.iter().position(|(k, _)| *k == key) {
        Some(i) => {
            let current = std::mem::take(&mut env[i].1);
            env[i].1 = join(Some(current), true).unwrap_or_default();
        }
        None => env.push((key, seed())),
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::claude_prompt::{self, APPEND_ENV, SEED_STYLE_ENV};

    fn get<'a>(env: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn the_guidance_says_what_a_side_chat_must_not_do() {
        for part in [
            "side chat",
            "main session",
            "background",
            "Monitor",
            "background subagent",
            "polling",
            "main session's plan",
            "do not edit files",
            "unless the user asks",
            "woke",
            "end the turn",
        ] {
            assert!(GUIDANCE.contains(part), "guidance misses {part:?}");
        }
        let seed = seed();
        assert!(seed.starts_with("<session-framing>"));
        assert!(seed.ends_with("</session-framing>"));
        assert!(seed.contains(GUIDANCE));
    }

    #[test]
    fn a_main_session_gets_no_seed() {
        assert_eq!(join(None, false), None);
        assert_eq!(join(Some("S".into()), false).as_deref(), Some("S"));
        let env = vec![(APPEND_ENV, "APPEND".to_string()), (SEED_STYLE_ENV, "S".to_string())];
        assert_eq!(with_seed(env.clone(), SEED_STYLE_ENV, false), env);
        assert!(with_seed(Vec::new(), SEED_STYLE_ENV, false).is_empty());
    }

    #[test]
    fn the_side_seed_goes_after_style_and_language() {
        assert_eq!(join(None, true), Some(seed()));
        assert_eq!(join(Some("S".into()), true), Some(format!("S\n\n{}", seed())));
        // Appended to an existing seed; the append is left as it is.
        let env = with_seed(
            vec![(APPEND_ENV, "APPEND".to_string()), (SEED_STYLE_ENV, "S".to_string())],
            SEED_STYLE_ENV,
            true,
        );
        assert_eq!(env, vec![(APPEND_ENV, "APPEND".to_string()), (SEED_STYLE_ENV, format!("S\n\n{}", seed()))]);
        // Added when no other seed goes with this spawn.
        let env = with_seed(vec![(APPEND_ENV, "APPEND".to_string())], SEED_STYLE_ENV, true);
        assert_eq!(env, vec![(APPEND_ENV, "APPEND".to_string()), (SEED_STYLE_ENV, seed())]);
    }

    #[tokio::test]
    async fn a_side_chat_keeps_its_recorded_append() {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'claude', 'c')")
            .execute(&db)
            .await
            .unwrap();
        let recorded = || async {
            sqlx::query_scalar::<_, Option<String>>("SELECT claude_append FROM runs WHERE id = 'r1'")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        let append = claude_prompt::compose_and_record(&db, "r1", Some("ACCOUNT"), Some("FRAMING"), None).await;
        assert!(append.is_some());
        let before = recorded().await;
        assert_eq!(before, append);

        let side = with_seed(
            claude_prompt::resume_env(&db, "r1", "p1", true, Some("FRAMING"), None, None).await,
            SEED_STYLE_ENV,
            true,
        );
        assert_eq!(get(&side, APPEND_ENV), before.as_deref());
        assert_eq!(get(&side, SEED_STYLE_ENV), Some(seed().as_str()));
        assert_eq!(recorded().await, before);

        // A main session's resume of the same row: the append alone, no seed.
        let main = with_seed(
            claude_prompt::resume_env(&db, "r1", "p1", true, Some("FRAMING"), None, None).await,
            SEED_STYLE_ENV,
            false,
        );
        assert_eq!(main, vec![(APPEND_ENV, before.clone().unwrap())]);
        assert_eq!(recorded().await, before);
    }

    #[test]
    fn a_transcript_read_drops_the_seed() {
        let strip = crate::conductor::strip_session_framing;
        // The language seed's shape (`language_prompt::resume_seed`).
        let language = format!(
            "<session-framing>\nThe following are standing instructions for this whole session \
(they apply to this and every later turn; do not reply to them directly):\n\n{}\n</session-framing>",
            crate::runs::language_prompt::block("vi")
        );
        let sent = format!("{language}\n\n{}\n\nhow is it going?", seed());
        assert_eq!(strip(&sent), "how is it going?");
        let state = crate::runs::current_state::block("Tuesday, 2026-12-29", None);
        assert_eq!(strip(&format!("{state}\n\n{sent}")), "how is it going?");
        assert_eq!(strip(&format!("{}\n\nhi", seed())), "hi");
    }

    #[test]
    fn the_seed_never_changes_the_spawn() {
        let spawn_env = crate::runs::warm_idle::SPAWN_ENV;
        assert!(!spawn_env.contains(&SEED_STYLE_ENV));
        assert!(!spawn_env.contains(&"PUPPETEER_CODEX_SEED_STYLE"));
    }

    /// The resume path needs an `AppHandle` and a spawned sidecar, so its wiring
    /// is checked in the source: both engines seed every side chat spawn, keyed
    /// only on `side_chat` (read from `side_of_run_id` at each spawn), and the
    /// Claude seed is added after the warm key so it never forces a respawn.
    #[test]
    fn wiring_resume_seeds_side_chats_for_both_engines() {
        let src = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
        let at = |needle: &str| src.find(needle).unwrap_or_else(|| panic!("{needle} missing"));
        assert!(src.contains("let side_chat = row.get::<Option<String>, _>(\"side_of_run_id\").is_some();"));

        let claude = at("crate::runs::side_chat_prompt::with_seed(claude_env, crate::runs::claude_prompt::SEED_STYLE_ENV, side_chat && engine == \"claude\")");
        assert!(at("reseed:") < claude);
        assert!(claude < at("for (key, value) in claude_env"));

        let codex = at("crate::runs::side_chat_prompt::join(resume_seed, side_chat)");
        assert_eq!(src.matches("PUPPETEER_CODEX_SEED_STYLE").count(), 1);
        assert!(codex < at("PUPPETEER_CODEX_SEED_STYLE"));
        // Outside `if resume_session { … }`: a fork or a fresh thread gets it too.
        let style_join = at("crate::runs::language_prompt::join_seeds(style_seed, language_seed)");
        assert!(style_join < codex);
        assert!(src[style_join..codex].contains("} else {\n            None\n        };"));
    }
}
