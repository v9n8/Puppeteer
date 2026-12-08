//! UX-134: the app's language, said in every session's prompt. Nothing else
//! named it, so the model picked one itself: it followed the user in its
//! replies but wrote what it passes to tools (AskUserQuestion's questions and
//! options, tool-call descriptions) in English, and those show in the app too.
//!
//! A new session gets the block in its prompt, after the standing blocks
//! (`runs::claude_prompt`, `runs::prompt_blocks`). A resumed one keeps the
//! prompt it started with, so a session from before this block, or one whose
//! language was changed in Settings since, gets it once as a block before its
//! next message, like a changed response style. `runs.prompt_language` records
//! the language the session last got, so the block is not sent again.

use crate::db::Db;

/// The app's UI language, `en` | `vi`. Anything but `vi` is English, as the UI
/// treats it (`settings.rs` and `src/i18n/index.ts` default to `en`).
pub async fn app_language(db: &Db) -> &'static str {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'language'")
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    match value.as_deref().map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("vi") => "vi",
        _ => "en",
    }
}

fn language_name(lang: &str) -> &'static str {
    if lang == "vi" { "Vietnamese" } else { "English" }
}

/// The block for `lang`. What goes into the project keeps the repo's
/// conventions: a Vietnamese UI does not make commit messages Vietnamese.
pub fn block(lang: &str) -> String {
    let name = language_name(lang);
    format!(
        "<language>\nThe user reads this app in {name}. Write everything meant for the user in {name}, even when the repo, the tools or these instructions use another language: your replies, the questions, headers and options you pass to AskUserQuestion, a plan you present for approval, task checklist items, and the descriptions of your tool calls. What goes into the project keeps the repo's own conventions: code, code comments, commit messages, branch names, PR and issue text, and files you write. Text you quote verbatim keeps its language. Use another language only when the user asks for it.\n</language>"
    )
}

/// Record that the session's prompt now carries `lang`.
pub async fn record(db: &Db, run_id: &str, lang: &str) {
    let _ = sqlx::query("UPDATE runs SET prompt_language = ? WHERE id = ?")
        .bind(lang)
        .bind(run_id)
        .execute(db)
        .await;
}

/// For a RESUMED session: the block to put before its next message when the
/// language it last got is not the app's now, recorded as sent. `None` when it
/// already has it.
pub async fn resume_seed(db: &Db, run_id: &str) -> Option<String> {
    let lang = app_language(db).await;
    let carried: Option<String> = sqlx::query_scalar("SELECT prompt_language FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .flatten();
    if carried.as_deref() == Some(lang) {
        return None;
    }
    record(db, run_id, lang).await;
    // The same wrapper as a style seed, so a transcript read back drops it
    // (`conductor::strip_session_framing`).
    Some(format!(
        "<session-framing>\nThe following are standing instructions for this whole session \
(they apply to this and every later turn; do not reply to them directly):\n\n{}\n</session-framing>",
        block(lang)
    ))
}

/// Two seeds for the same message, style first.
pub fn join_seeds(style: Option<String>, language: Option<String>) -> Option<String> {
    match (style, language) {
        (Some(s), Some(l)) => Some(format!("{s}\n\n{l}")),
        (s, l) => s.or(l),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> Db {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at) VALUES ('r1', 'p1', 'session', 'claude', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    async fn set_language(db: &Db, lang: &str) {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('language', ?)").bind(lang).execute(db).await.unwrap();
    }

    #[tokio::test]
    async fn the_app_language_is_english_unless_set_to_vietnamese() {
        let db = db().await;
        assert_eq!(app_language(&db).await, "en");
        set_language(&db, " VI ").await;
        assert_eq!(app_language(&db).await, "vi");
        set_language(&db, "fr").await;
        assert_eq!(app_language(&db).await, "en");
    }

    #[test]
    fn the_block_names_the_language_and_what_it_covers() {
        let vi = block("vi");
        assert!(vi.starts_with("<language>\n") && vi.ends_with("\n</language>"));
        assert!(vi.contains("in Vietnamese") && !vi.contains("English"));
        assert!(vi.contains("AskUserQuestion") && vi.contains("commit messages"));
        assert!(block("en").contains("in English"));
        // One paragraph, like the standing blocks.
        assert_eq!(vi.lines().count(), 3);
    }

    #[tokio::test]
    async fn a_resumed_session_gets_the_language_once_and_again_after_a_change() {
        let db = db().await;
        set_language(&db, "vi").await;
        // From before the block: seeded once.
        let seed = resume_seed(&db, "r1").await.unwrap();
        assert!(seed.starts_with("<session-framing>") && seed.ends_with("</session-framing>"));
        assert!(seed.contains(&block("vi")));
        assert_eq!(resume_seed(&db, "r1").await, None);
        // Changed in Settings: seeded with the new one.
        set_language(&db, "en").await;
        assert!(resume_seed(&db, "r1").await.unwrap().contains(&block("en")));
        assert_eq!(resume_seed(&db, "r1").await, None);
        // A session that started with it: nothing to seed.
        record(&db, "r1", "vi").await;
        set_language(&db, "vi").await;
        assert_eq!(resume_seed(&db, "r1").await, None);
    }

    #[test]
    fn seeds_join_style_first() {
        let (s, l) = (Some("S".to_string()), Some("L".to_string()));
        assert_eq!(join_seeds(s.clone(), l.clone()).as_deref(), Some("S\n\nL"));
        assert_eq!(join_seeds(None, l), Some("L".into()));
        assert_eq!(join_seeds(s, None), Some("S".into()));
        assert_eq!(join_seeds(None, None), None);
    }
}
