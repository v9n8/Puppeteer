//! AU-19: what a session starts with on top of the engine's own prompt — the
//! git-account context, the framing, the standing blocks (with the app
//! language, UX-134) and the response style — composed in one place for both engines, in that order: the style
//! has the last word on voice.
//!
//! Claude gets it as its system-prompt append, recorded for its resumes
//! (`runs::claude_prompt`). Codex gets it as the `developerInstructions` of
//! thread/start, thread/resume and thread/fork, recomposed on every spawn: a
//! resumed thread takes them into its config and puts them in the model's
//! context only when codex rebuilds it, at a compact, so the per-turn prefix
//! does not move and the account named is always the current one. That is
//! also what keeps the account context after a compact.

use crate::commands::response_styles;
use crate::db::Db;
use crate::runs::server_protection::ProtectedServers;
use crate::runs::{language_prompt, standing_prompt};

/// The composed developer instructions of a Codex spawn.
pub const CODEX_INSTRUCTIONS_ENV: &str = "PUPPETEER_CODEX_INSTRUCTIONS";
/// The framing alone: only the framing marks a new thread seeded
/// (`_puppeteer_framing_seeded`), so a plain session made a conductor later
/// still gets its framing seed.
pub const CODEX_FRAMING_ENV: &str = "PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS";

/// Account context → framing → standing blocks → style; empty parts dropped,
/// `None` when nothing is left.
pub fn compose(account: Option<&str>, framing: Option<&str>, standing: &str, style: Option<&str>) -> Option<String> {
    response_styles::compose_append(&[account, framing, Some(standing), style])
}

/// The env of a Codex spawn, start and resume alike: the composed developer
/// instructions, plus the framing on its own. `new_thread`: the thread starts
/// with these instructions, so it has the app language; a resumed one gets it
/// as a seed instead ([`language_prompt::resume_seed`]).
pub async fn codex_env(
    db: &Db,
    project_id: &str,
    run_id: &str,
    new_thread: bool,
    framing: Option<&str>,
    style: Option<&str>,
) -> Vec<(&'static str, String)> {
    let account = crate::runs::broker::token::build_account_context(db, project_id, Some(run_id), ProtectedServers::Exclude).await;
    let lang = language_prompt::app_language(db).await;
    let standing = format!("{}\n\n{}", standing_prompt::codex_standing_blocks(), language_prompt::block(lang));
    if new_thread {
        language_prompt::record(db, run_id, lang).await;
    }
    let mut env = Vec::new();
    if let Some(text) = compose(account.as_deref(), framing, &standing, style) {
        env.push((CODEX_INSTRUCTIONS_ENV, text));
    }
    if let Some(framing) = framing {
        env.push((CODEX_FRAMING_ENV, framing.to_string()));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::standing_prompt::{codex_standing_blocks, standing_blocks};

    fn get<'a>(env: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn compose_puts_the_account_first_and_the_style_last() {
        let style = response_styles::style_block("Be short.");
        let text = compose(Some("ACCOUNT"), Some("FRAMING"), &standing_blocks(), Some(&style)).unwrap();
        let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part} missing"));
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
            at("<response-style>"),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "out of order: {order:?}");
        assert!(text.ends_with(&style));
        assert_eq!(compose(None, Some(" "), "", None), None);
    }

    // The task tools that block names (TaskCreate, ToolSearch…) are Claude's;
    // Codex keeps its checklist with `update_plan`.
    #[test]
    fn codex_gets_every_standing_block_but_the_task_checklist() {
        let all = standing_blocks();
        let start = all.find("<task-checklist>").unwrap();
        let end = all.find("</task-checklist>").unwrap() + "</task-checklist>\n\n".len();
        assert_eq!(codex_standing_blocks(), format!("{}{}", &all[..start], &all[end..]));
    }

    #[tokio::test]
    async fn the_codex_env_carries_the_account_and_the_standing_blocks() {
        let db = response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO github_accounts (id, label, username, email, created_at) VALUES ('gh1', 'main', 'author', 'author@x.io', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE projects SET github_account_id = 'gh1' WHERE id = 'p1'").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'codex', 'c')")
            .execute(&db)
            .await
            .unwrap();
        let style = response_styles::style_block("Be short.");
        let env = codex_env(&db, "p1", "r1", true, Some("FRAMING"), Some(&style)).await;
        let text = get(&env, CODEX_INSTRUCTIONS_ENV).unwrap();
        assert!(text.contains("- GitHub: account \"main\" (@author) on github.com"), "{text}");
        assert!(text.contains("<output-surface>") && !text.contains("<task-checklist>"), "{text}");
        let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part} missing"));
        assert!(at("- GitHub:") < at("FRAMING") && at("FRAMING") < at("<output-surface>"));
        assert!(at("</subagents>") < at("<language>") && at("</language>") < at("<response-style>"));
        assert!(text.ends_with(&style));
        assert_eq!(get(&env, CODEX_FRAMING_ENV), Some("FRAMING"));
        // No framing: no framing env, so the new thread is not marked seeded.
        let env = codex_env(&db, "p1", "r1", true, None, None).await;
        assert_eq!(get(&env, CODEX_FRAMING_ENV), None);
        assert!(get(&env, CODEX_INSTRUCTIONS_ENV).unwrap().ends_with(&language_prompt::block("en")));
        // No account linked (p2): the standing blocks still go.
        let env = codex_env(&db, "p2", "r1", true, None, None).await;
        let standing = format!("{}\n\n{}", codex_standing_blocks(), language_prompt::block("en"));
        assert_eq!(env, vec![(CODEX_INSTRUCTIONS_ENV, standing)]);
    }

    // UX-134: a new thread starts with the app language; a resumed one keeps
    // what it had until a compact, so it is left for the resume seed.
    #[tokio::test]
    async fn only_a_new_codex_thread_records_the_app_language() {
        let db = response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'codex', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO settings (key, value) VALUES ('language', 'vi')").execute(&db).await.unwrap();
        let env = codex_env(&db, "p1", "r1", false, None, None).await;
        assert!(get(&env, CODEX_INSTRUCTIONS_ENV).unwrap().ends_with(&language_prompt::block("vi")));
        assert!(language_prompt::resume_seed(&db, "r1").await.is_some());
        sqlx::query("UPDATE runs SET prompt_language = NULL WHERE id = 'r1'").execute(&db).await.unwrap();
        codex_env(&db, "p1", "r1", true, None, None).await;
        assert_eq!(language_prompt::resume_seed(&db, "r1").await, None);
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap_or_else(|| panic!("{from} missing"))..];
        &body[..body.find(to).unwrap_or_else(|| panic!("{to} missing"))]
    }

    /// Spawns need an `AppHandle`, so the wiring is checked in the source (as
    /// `runs::current_state`): start and resume each build the Codex env here,
    /// on their Codex path, and the one-off first-prompt account prefix and the
    /// separate style env are gone.
    #[test]
    fn codex_start_and_resume_take_their_env_from_here() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let call = "crate::runs::prompt_blocks::codex_env(";
        let start = section(&src, "pub(crate) async fn start_run_inner(", "#[tauri::command]");
        let resume = section(&src, "pub(crate) async fn resume_run_with(", "\n}\n");
        for (name, body, codex) in [
            ("start", start, &start[start.find("// ---- Codex: drive the").unwrap()..]),
            ("resume", resume, section(resume, "if let Some(codex) = &codex {", "apply_claude_fallback_model(&mut cmd,")),
        ] {
            assert_eq!(body.matches(call).count(), 1, "{name}");
            assert!(codex.contains(call), "{name}: not on the Codex path");
            assert!(!body.contains("PUPPETEER_CODEX_STYLE_INSTRUCTIONS"), "{name}");
            assert!(!body.contains("User request:"), "{name}");
        }
    }
}
