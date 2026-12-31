//! What Claude's system prompt is appended with (git-account context, framing,
//! standing blocks, response style), kept the same on every turn of a session
//! (AC-06).
//!
//! Each turn is a new sidecar that resumes the session, so the append is sent
//! again every time. The prompt cache is a prefix (tools → system → messages):
//! a system prompt that moved by one byte misses the cache for the whole
//! conversation. And where the SDK records the first turn's prompt
//! (`systemPrompt.snapshot`), a different append on a later turn is ignored
//! anyway. So the first turn's append is recorded (`runs.claude_append`) and
//! every resume of that session sends it again as it is. A style picked since
//! then reaches the model as a block before the next message instead
//! ([`response_styles::style_change_seed`]), as on Codex; so does a changed
//! app language ([`language_prompt::resume_seed`]).

use crate::commands::response_styles::{self, ResolvedStyle};
use crate::db::Db;
use crate::runs::language_prompt;
use crate::runs::server_protection::ProtectedServers;

pub const APPEND_ENV: &str = "PUPPETEER_APPEND_SYSTEM_PROMPT";
pub const SEED_STYLE_ENV: &str = "PUPPETEER_SEED_STYLE";

/// The append of a new session's first turn, recorded for its resumes: the
/// standing blocks (UX-102) and the app language (UX-134) go after the framing
/// and before the style, so the style still has the last word on voice.
pub async fn compose_and_record(
    db: &Db,
    run_id: &str,
    account_context: Option<&str>,
    framing: Option<&str>,
    style_block: Option<&str>,
) -> Option<String> {
    let lang = language_prompt::app_language(db).await;
    let standing = format!("{}\n\n{}", crate::runs::standing_prompt::standing_blocks(), language_prompt::block(lang));
    let append = crate::runs::prompt_blocks::compose(account_context, framing, &standing, style_block);
    language_prompt::record(db, run_id, lang).await;
    record(db, run_id, append).await
}

/// Record `append` for the session's resumes and return it. `None`: nothing to append.
async fn record(db: &Db, run_id: &str, append: Option<String>) -> Option<String> {
    // '' records "nothing to append", so a resume does not take it for a run
    // from before the column and rebuild it.
    let _ = sqlx::query("UPDATE runs SET claude_append = ? WHERE id = ?")
        .bind(append.as_deref().unwrap_or(""))
        .bind(run_id)
        .execute(db)
        .await;
    append
}

/// The sidecar env of a Claude resume for its system prompt: the session's
/// recorded append ([`APPEND_ENV`]) and, when the style or the app language
/// changed since the session last got it, the block(s) to put before the next
/// message ([`SEED_STYLE_ENV`]).
/// `resume_session` is false when the resume starts a new session (transcript
/// gone, rewound to the start, a fork that cannot follow): that one gets a new
/// append, with the current style in it.
pub async fn resume_env(
    db: &Db,
    run_id: &str,
    project_id: &str,
    resume_session: bool,
    framing: Option<&str>,
    previous_style: Option<&str>,
    style: Option<&ResolvedStyle>,
) -> Vec<(&'static str, String)> {
    let account_context =
        crate::runs::broker::token::build_account_context(db, project_id, Some(run_id), ProtectedServers::Include).await;
    let append = if !resume_session {
        let block = response_styles::resolved_block(style);
        compose_and_record(db, run_id, account_context.as_deref(), framing, block.as_deref()).await
    } else {
        let recorded: Option<String> = sqlx::query_scalar("SELECT claude_append FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
            .flatten();
        match recorded {
            Some(recorded) => {
                // Accepted (the session keeps what it started with), but worth a
                // line when someone wonders why the agent names the old account.
                let changed = [account_context.as_deref(), framing]
                    .into_iter()
                    .flatten()
                    .map(str::trim)
                    .any(|part| !part.is_empty() && !recorded.contains(part));
                if changed {
                    tracing::info!(
                        event = "claude_append_kept",
                        run_id = %run_id,
                        "account context or framing changed since the session started; resuming with the recorded system prompt"
                    );
                }
                Some(recorded).filter(|a| !a.is_empty())
            }
            // A session from before the column: rebuilt as its turns had it, with
            // the style they had so far (a new one is seeded below) and without
            // the standing blocks, which came later; then recorded.
            None => {
                let previous = match previous_style {
                    Some(key) => response_styles::lookup(db, project_id, key).await,
                    None => None,
                };
                let block = response_styles::resolved_block(previous.as_ref());
                let append = response_styles::compose_append(&[account_context.as_deref(), framing, block.as_deref()]);
                record(db, run_id, append).await
            }
        }
    };
    let mut env = Vec::new();
    if let Some(append) = append {
        env.push((APPEND_ENV, append));
    }
    if resume_session {
        let style_seed = response_styles::style_change_seed(previous_style, style);
        if let Some(seed) = language_prompt::join_seeds(style_seed, language_prompt::resume_seed(db, run_id).await) {
            env.push((SEED_STYLE_ENV, seed));
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::standing_prompt::standing_blocks;

    /// The standing blocks and the app language (English: none set here).
    fn standing() -> String {
        format!("{}\n\n{}", standing_blocks(), language_prompt::block("en"))
    }

    /// The session already has the app's language, so only the style is seeded.
    async fn set_carried(db: &Db) {
        language_prompt::record(db, "r1", "en").await;
    }

    async fn db() -> Db {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'claude', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn recorded(db: &Db) -> Option<String> {
        sqlx::query_scalar("SELECT claude_append FROM runs WHERE id = 'r1'").fetch_one(db).await.unwrap()
    }

    async fn set_recorded(db: &Db, append: Option<&str>) {
        sqlx::query("UPDATE runs SET claude_append = ? WHERE id = 'r1'").bind(append).execute(db).await.unwrap();
    }

    fn style(key: &str, body: Option<&str>) -> ResolvedStyle {
        ResolvedStyle { key: key.into(), body: body.map(str::to_string) }
    }

    fn get<'a>(env: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    #[tokio::test]
    async fn the_first_turn_records_its_append() {
        let db = db().await;
        let block = response_styles::style_block("Be short.");
        let standing = standing();
        let append = compose_and_record(&db, "r1", Some("ACCOUNT"), Some("FRAMING"), Some(&block)).await;
        assert_eq!(append.as_deref(), Some(format!("ACCOUNT\n\nFRAMING\n\n{standing}\n\n{block}").as_str()));
        assert_eq!(recorded(&db).await, append);
        // No account, framing or style: the standing blocks alone.
        assert_eq!(compose_and_record(&db, "r1", None, Some(" "), None).await, Some(standing.clone()));
        assert_eq!(recorded(&db).await, Some(standing));
    }

    // UX-102: account → framing → standing blocks → style, so the style still
    // has the last word on voice.
    #[tokio::test]
    async fn the_standing_blocks_sit_between_the_framing_and_the_style() {
        let db = db().await;
        let block = response_styles::style_block("Be short.");
        let append = compose_and_record(&db, "r1", Some("ACCOUNT"), Some("FRAMING"), Some(&block)).await.unwrap();
        let at = |part: &str| append.find(part).unwrap_or_else(|| panic!("{part} missing"));
        let order = [
            at("ACCOUNT"),
            at("FRAMING"),
            at("<output-surface>"),
            at("<final-message>"),
            at("<diagrams>"),
            at("<verification>"),
            at("<evidence>"),
            at("<task-checklist>"),
            at("<subagents>"),
            at("<language>"),
            at("<response-style>"),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "out of order: {order:?}");
        assert!(append.ends_with(&block));
    }

    #[tokio::test]
    async fn every_resume_sends_the_recorded_append_as_it_is() {
        let db = db().await;
        set_carried(&db).await;
        set_recorded(&db, Some("ACCOUNT\n\nFRAMING")).await;
        let concise = style("concise", Some("Be short."));
        // Other framing now, same style: the recorded text, no seed.
        for _ in 0..2 {
            let env = resume_env(&db, "r1", "p1", true, Some("OTHER"), Some("concise"), Some(&concise)).await;
            assert_eq!(env, vec![(APPEND_ENV, "ACCOUNT\n\nFRAMING".to_string())]);
        }
        assert_eq!(recorded(&db).await.as_deref(), Some("ACCOUNT\n\nFRAMING"));
        // Recorded as nothing to append: still nothing, not a rebuild.
        set_recorded(&db, Some("")).await;
        assert!(resume_env(&db, "r1", "p1", true, Some("FRAMING"), None, None).await.is_empty());
        assert_eq!(recorded(&db).await.as_deref(), Some(""));
    }

    #[tokio::test]
    async fn a_changed_style_is_seeded_and_the_append_stays() {
        let db = db().await;
        set_carried(&db).await;
        let block = response_styles::style_block("Be short.");
        set_recorded(&db, Some(&format!("FRAMING\n\n{block}"))).await;
        let review = style("code_review", Some("Review it."));
        let env = resume_env(&db, "r1", "p1", true, Some("FRAMING"), Some("concise"), Some(&review)).await;
        assert_eq!(get(&env, APPEND_ENV), Some(format!("FRAMING\n\n{block}").as_str()));
        let seed = get(&env, SEED_STYLE_ENV).unwrap();
        assert!(seed.starts_with("<session-framing>") && seed.contains("Review it."));
        assert_eq!(Some(seed), response_styles::style_change_seed(Some("concise"), Some(&review)).as_deref());
    }

    #[tokio::test]
    async fn a_run_from_before_the_column_is_rebuilt_with_its_old_style_and_recorded() {
        let db = db().await;
        assert_eq!(recorded(&db).await, None);
        let review = style("code_review", Some("Review it."));
        let env = resume_env(&db, "r1", "p1", true, Some("FRAMING"), Some("concise"), Some(&review)).await;
        let concise_block = response_styles::style_block(response_styles::builtin("concise").unwrap().body);
        // As it was then: a session that never had the standing blocks gets none.
        let rebuilt = format!("FRAMING\n\n{concise_block}");
        assert_eq!(get(&env, APPEND_ENV), Some(rebuilt.as_str()));
        assert!(get(&env, SEED_STYLE_ENV).unwrap().contains("Review it."));
        assert_eq!(recorded(&db).await.as_deref(), Some(rebuilt.as_str()));
    }

    // Byte snapshot of the whole append, standing text included: a refactor of
    // how it is composed must not move a byte of what Claude gets (the prompt
    // cache is a prefix). CRLF-normalised for an autocrlf checkout.
    #[tokio::test]
    async fn the_append_matches_the_snapshot() {
        let golden = include_str!("claude_append_snapshot.txt").replace("\r\n", "\n");
        let db = db().await;
        let block = response_styles::style_block("Be short.");
        let append = compose_and_record(&db, "r1", Some("ACCOUNT"), Some("FRAMING"), Some(&block)).await;
        assert_eq!(append.as_deref(), Some(golden.as_str()));
        assert_eq!(recorded(&db).await.as_deref(), Some(golden.as_str()));
        // A new session on resume: the same text, without an account (none linked here).
        let concise = style("concise", Some("Be short."));
        let env = resume_env(&db, "r1", "p1", false, Some("FRAMING"), None, Some(&concise)).await;
        assert_eq!(get(&env, APPEND_ENV), golden.strip_prefix("ACCOUNT\n\n"));
    }

    #[tokio::test]
    async fn a_new_session_on_resume_gets_a_new_append_with_the_current_style() {
        let db = db().await;
        set_recorded(&db, Some("OLD")).await;
        let review = style("code_review", Some("Review it."));
        let env = resume_env(&db, "r1", "p1", false, Some("FRAMING"), Some("concise"), Some(&review)).await;
        let expected = format!("FRAMING\n\n{}\n\n{}", standing(), response_styles::style_block("Review it."));
        assert_eq!(env, vec![(APPEND_ENV, expected.clone())]);
        assert_eq!(recorded(&db).await.as_deref(), Some(expected.as_str()));
    }

    // UX-134: a session from before the language block, or whose language
    // changed since, gets it once before its next message, after a style seed;
    // the append it resumes with does not move.
    #[tokio::test]
    async fn a_missing_or_changed_language_is_seeded_once_after_the_style() {
        let db = db().await;
        set_recorded(&db, Some("FRAMING")).await;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('language', 'vi')").execute(&db).await.unwrap();
        let review = style("code_review", Some("Review it."));
        let env = resume_env(&db, "r1", "p1", true, Some("FRAMING"), Some("concise"), Some(&review)).await;
        assert_eq!(get(&env, APPEND_ENV), Some("FRAMING"));
        let seed = get(&env, SEED_STYLE_ENV).unwrap();
        let style_seed = response_styles::style_change_seed(Some("concise"), Some(&review)).unwrap();
        assert!(seed.starts_with(&format!("{style_seed}\n\n<session-framing>")), "{seed}");
        assert!(seed.contains(&language_prompt::block("vi")));
        // Sent: the next resume has nothing to seed.
        let env = resume_env(&db, "r1", "p1", true, Some("FRAMING"), Some("code_review"), Some(&review)).await;
        assert_eq!(env, vec![(APPEND_ENV, "FRAMING".to_string())]);
        // A new session on resume has it in its append instead.
        sqlx::query("UPDATE settings SET value = 'en' WHERE key = 'language'").execute(&db).await.unwrap();
        let env = resume_env(&db, "r1", "p1", false, Some("FRAMING"), None, None).await;
        assert_eq!(get(&env, APPEND_ENV), Some(format!("FRAMING\n\n{}", standing()).as_str()));
        assert_eq!(get(&env, SEED_STYLE_ENV), None);
        let env = resume_env(&db, "r1", "p1", true, Some("FRAMING"), None, None).await;
        assert_eq!(get(&env, SEED_STYLE_ENV), None);
    }
}
