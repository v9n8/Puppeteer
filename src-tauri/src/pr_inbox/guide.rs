//! Reading guide: a `review_pr` run that walks the user through a PR (where to
//! start reading, why, how risky) instead of reviewing it.
//!
//! A guide is marked `runs.pr_purpose = 'guide'` and never counts as the PR's
//! review: the inbox link (`link`), the re-review flag and the review history
//! (`for_project`) read review runs only. Its task file is `pr-<n>/guide.md`
//! beside the review's `pr-<n>/pr.md`, so fetching or re-fetching a guide never
//! moves the `head_sha` the review was read at.
//!
//! The FE starts it (`src/lib/prInboxGuide.ts`): `fetch_pr` with
//! `purpose: "guide"`, then the conductor in plan mode with [`guide_prompt`],
//! so it keeps the engine and account a first review would use.
//!
//! Not exposed to the phone controller: no remote action reaches
//! [`get_pr_inbox_guide_prompt`], and no remote path writes [`GUIDE_PROMPT_KEY`].

use crate::commands::github::PR_INBOX_FEATURE;
use crate::db::Db;
use crate::features;
use std::path::PathBuf;
use tauri::State;

/// `runs.pr_purpose` of a reading guide (NULL = a review).
pub const GUIDE_PURPOSE: &str = "guide";

/// The user's own guide prompt (free text; blank = [`REVIEW_GUIDE_PROMPT`]).
pub const GUIDE_PROMPT_KEY: &str = "pr_inbox.guide_prompt";

/// Sent to the agent, in English like the first-review prompt (`runs/start.rs`).
/// Paths stay in backticks as `path:line` so the run view makes them clickable.
pub const REVIEW_GUIDE_PROMPT: &str = "Write a reading guide for this pull request so a human reviewer knows where to start and what to look at closely. Do not review it, do not edit any file, and do not post anything to GitHub (no comments, reviews or approvals).

Give an ordered list of reading steps. For each step:
- the place to read as a backticked `path:line` or `path:start-end`, relative to the working directory;
- one sentence on why to read it at that point;
- a risk label: High, Medium or Low.

Start with the entry points and the core change, then the code that depends on it, then tests and configuration.

End with a section titled \"Look closely\" listing the few spots most likely to hide a bug, each with its `path:line` and the reason.";

/// Whether a run's `pr_purpose` marks a reading guide.
pub fn is_guide(purpose: Option<&str>) -> bool {
    purpose.map(str::trim) == Some(GUIDE_PURPOSE)
}

/// Whether a run's `pr_purpose` marks a review: NULL only, like the SQL
/// filters (`pr_purpose IS NULL`).
pub fn is_review(purpose: Option<&str>) -> bool {
    purpose.is_none()
}

/// Give run `to` the `pr_purpose` of run `from`, inside a fork's transaction
/// (rerun and handoff copy it in their INSERT), so a copy of a guide stays a
/// guide: it never reads as the PR's review, and its re-fetch keeps to `guide.md`.
pub async fn copy_purpose<'e, E: sqlx::SqliteExecutor<'e>>(db: E, from: &str, to: &str) -> Result<(), String> {
    sqlx::query("UPDATE runs SET pr_purpose = (SELECT pr_purpose FROM runs WHERE id = ?) WHERE id = ?")
        .bind(from)
        .bind(to)
        .execute(db)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `fetch_pr`'s `purpose`: none or blank = a review, `guide` = a reading guide;
/// anything else is refused before any GitHub call.
pub fn parse_purpose(raw: Option<&str>) -> Result<Option<&'static str>, String> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(GUIDE_PURPOSE) => Ok(Some(GUIDE_PURPOSE)),
        Some(other) => Err(format!("Unknown PR run purpose '{other}'")),
    }
}

/// The task file of a PR run: a guide's sits beside the review's file
/// (`pr-<n>/guide.md`), so it never overwrites the review's `head_sha`.
pub fn task_file(review_file: PathBuf, purpose: Option<&str>) -> PathBuf {
    if is_guide(purpose) {
        review_file.with_file_name("guide.md")
    } else {
        review_file
    }
}

/// Write `md` to the task file of a PR run of `purpose` (see [`task_file`]).
pub fn write_task_file(review_file: PathBuf, purpose: Option<&str>, md: &str) -> Result<PathBuf, String> {
    let path = task_file(review_file, purpose);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, md).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The user's prompt when it is not blank, else [`REVIEW_GUIDE_PROMPT`].
pub fn guide_prompt(custom: &str) -> String {
    let custom = custom.trim();
    if custom.is_empty() { REVIEW_GUIDE_PROMPT.to_string() } else { custom.to_string() }
}

async fn effective_prompt(db: &Db) -> Result<String, String> {
    features::require(db, PR_INBOX_FEATURE).await?;
    let settings = crate::commands::settings::read_settings(db).await?;
    Ok(guide_prompt(&settings.pr_inbox_guide_prompt))
}

/// The prompt the next reading guide starts with, behind the PR Inbox switch.
#[tauri::command]
pub async fn get_pr_inbox_guide_prompt(db: State<'_, Db>) -> Result<String, String> {
    effective_prompt(db.inner()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings::set_setting;

    #[test]
    fn a_blank_prompt_reads_as_the_default_and_a_custom_one_is_trimmed() {
        assert_eq!(guide_prompt(""), REVIEW_GUIDE_PROMPT);
        assert_eq!(guide_prompt("  \n "), REVIEW_GUIDE_PROMPT);
        assert_eq!(guide_prompt("  Walk me through it  "), "Walk me through it");
    }

    #[test]
    fn the_default_prompt_asks_for_clickable_steps_risk_and_no_writes() {
        for needle in ["`path:line`", "`path:start-end`", "High", "Medium", "Low", "Look closely", "do not edit any file", "do not post anything to GitHub"] {
            assert!(REVIEW_GUIDE_PROMPT.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn parses_the_purpose() {
        assert_eq!(parse_purpose(None), Ok(None));
        assert_eq!(parse_purpose(Some("  ")), Ok(None));
        assert_eq!(parse_purpose(Some("guide")), Ok(Some(GUIDE_PURPOSE)));
        assert!(parse_purpose(Some("review")).is_err());
        assert!(parse_purpose(Some("x")).is_err());
    }

    #[test]
    fn tells_a_guide_from_a_review() {
        assert!(is_guide(Some(GUIDE_PURPOSE)));
        assert!(!is_guide(None));
        assert!(!is_guide(Some("")));
        assert!(!is_guide(Some("other")));
    }

    #[test]
    fn a_guide_task_file_sits_beside_the_review_one() {
        let review = PathBuf::from("tasks").join("o-r").join("pr-44").join("pr.md");
        assert_eq!(task_file(review.clone(), None), review);
        let guide = task_file(review.clone(), Some(GUIDE_PURPOSE));
        assert_eq!(guide.parent(), review.parent());
        assert_eq!(guide.file_name().and_then(|n| n.to_str()), Some("guide.md"));
    }

    /// AC-004: writing (fetch or re-fetch) a guide leaves the review's file and its `head_sha` alone.
    #[test]
    fn writing_a_guide_never_touches_the_review_file() {
        let dir = std::env::temp_dir().join(format!("puppeteer-guide-{}", uuid::Uuid::new_v4()));
        let review = dir.join("pr-44").join("pr.md");
        let review_md = "---\npr: 44\nhead_sha: 1111111\n---\n";
        assert_eq!(write_task_file(review.clone(), None, review_md).unwrap(), review);
        let guide = write_task_file(review.clone(), Some(GUIDE_PURPOSE), "---\npr: 44\nhead_sha: 2222222\n---\n").unwrap();
        assert_ne!(guide, review);
        // Twice: a re-fetch of the guide writes the same file again.
        write_task_file(review.clone(), Some(GUIDE_PURPOSE), "---\npr: 44\nhead_sha: 3333333\n---\n").unwrap();
        assert_eq!(std::fs::read_to_string(&review).unwrap(), review_md);
        assert_eq!(super::super::rereview::reviewed_head_sha(&review).as_deref(), Some("1111111"));
        assert_eq!(super::super::rereview::reviewed_head_sha(&guide).as_deref(), Some("3333333"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn the_command_reads_the_saved_prompt_behind_the_switch() {
        let db = db().await;
        assert_eq!(effective_prompt(&db).await.unwrap(), REVIEW_GUIDE_PROMPT);
        set_setting(&db, GUIDE_PROMPT_KEY, " Mine ").await.unwrap();
        assert_eq!(effective_prompt(&db).await.unwrap(), "Mine");
        set_setting(&db, "feature.code_hosting.pr_inbox", "false").await.unwrap();
        assert_eq!(effective_prompt(&db).await.unwrap_err(), format!("feature_disabled: {PR_INBOX_FEATURE}"));
    }
}

#[cfg(test)]
#[path = "guide_copy_tests.rs"]
mod copy_tests;
