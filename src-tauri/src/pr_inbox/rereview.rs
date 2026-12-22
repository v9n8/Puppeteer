//! Re-review: flag a reviewed PR whose head moved since its review, and the
//! prompt the inbox sends when the user re-reviews it in the same session.
//!
//! The flag compares GitHub's `headRefOid` (this round) with the `head_sha`
//! the review's task file was fetched at. Unknown on either side → no flag:
//! an old task file without `head_sha`, or a round whose GraphQL failed, never
//! reads as "new commits".
//!
//! The re-review itself runs in the FE (`src/lib/prInboxRereview.ts`):
//! `resume_run` → `refetch_run` → `send_user_message`, the composer's own path,
//! so it keeps the run's engine (Claude or Codex) and account. When a step
//! after the re-fetch fails, [`restore_pr_task_head_sha`] writes the old
//! `head_sha` back so the PR stays flagged.
//!
//! Not exposed to the phone controller: no remote action reaches
//! [`get_pr_inbox_rereview_prompt`] or [`restore_pr_task_head_sha`], and no
//! remote path writes either key.

use super::types::PrInboxItem;
use crate::commands::github::PR_INBOX_FEATURE;
use crate::db::Db;
use crate::features;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use tauri::State;

/// Most bytes read for a task file's header: the frontmatter is a dozen short
/// lines, while the body carries the whole diff.
const HEADER_LIMIT: u64 = 16 * 1024;

/// The user's own re-review prompt (free text; blank = the default).
pub const REREVIEW_PROMPT_KEY: &str = "pr_inbox.rereview_prompt";
/// `default` | `custom`; anything else reads as `default`.
pub const REREVIEW_PROMPT_MODE_KEY: &str = "pr_inbox.rereview_prompt_mode";

/// Sent to the agent, in English like the first-review prompt (`runs/start.rs`).
pub const DEFAULT_REREVIEW_PROMPT: &str = "The pull request has new commits since your last review. Its task file has just been re-fetched with the latest diff, comments and reviews — read it again. Check whether each of your earlier findings was addressed and flag any new issues. Use the same review process and output format as before.";

/// `key`'s value in the leading `---` block only: a body line that happens to
/// read `head_sha: …` (a quoted diff, a comment) must not count. `lines()`
/// drops the `\r` of `\r\n`, so a file whose line endings git or an editor
/// changed reads the same.
fn frontmatter_value<'a>(md: &'a str, key: &str) -> Option<&'a str> {
    let md = md.strip_prefix('\u{feff}').unwrap_or(md);
    let mut lines = md.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    for line in lines {
        let line = line.trim();
        if line == "---" {
            return None;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim() == key {
                let v = v.trim();
                return (!v.is_empty()).then_some(v);
            }
        }
    }
    None
}

/// Whether the PR moved since it was reviewed: both SHAs known and different.
pub fn needs_rereview(head: Option<&str>, reviewed: Option<&str>) -> bool {
    match (head.map(str::trim), reviewed.map(str::trim)) {
        (Some(head), Some(reviewed)) if !head.is_empty() && !reviewed.is_empty() => {
            !head.eq_ignore_ascii_case(reviewed)
        }
        _ => false,
    }
}

/// The prompt a re-review sends: the user's text in `custom` mode when it is
/// not blank, else [`DEFAULT_REREVIEW_PROMPT`].
pub fn rereview_prompt(mode: &str, custom: &str) -> String {
    let custom = custom.trim();
    if mode.trim() == "custom" && !custom.is_empty() {
        custom.to_string()
    } else {
        DEFAULT_REREVIEW_PROMPT.to_string()
    }
}

/// The leading `---` block of a task file, line by line up to its closing
/// `---` (at most [`HEADER_LIMIT`] bytes): the body is never read, so a large
/// diff costs nothing and a non-UTF-8 byte in it can't hide the header.
fn read_header(reader: impl Read) -> std::io::Result<String> {
    let mut reader = BufReader::new(reader.take(HEADER_LIMIT));
    let mut header = String::new();
    let mut line = Vec::new();
    let mut first = true;
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        header.push_str(&text);
        let delimiter = text.trim().trim_start_matches('\u{feff}') == "---";
        // The first line must open the block; any later `---` closes it.
        if first != delimiter {
            break;
        }
        first = false;
    }
    Ok(header)
}

/// The `head_sha` a task file was fetched at; None when the file is gone,
/// unreadable or older than the key.
pub(super) fn reviewed_head_sha(path: &Path) -> Option<String> {
    match std::fs::File::open(path).and_then(read_header) {
        Ok(md) => frontmatter_value(&md, "head_sha").map(str::to_string),
        Err(error) => {
            tracing::debug!(event = "pr_inbox_task_file_unreadable", path = %path.display(), %error);
            None
        }
    }
}

/// Set `reviewed_head_sha` and `needs_rereview` from what each task file said.
fn apply_flags(items: &mut [PrInboxItem], reviewed: Vec<(usize, Option<String>)>) {
    for (index, sha) in reviewed {
        let Some(item) = items.get_mut(index) else { continue };
        item.needs_rereview = needs_rereview(item.head_sha.as_deref(), sha.as_deref());
        item.reviewed_head_sha = sha;
    }
}

/// Read the task files of the linked review runs (`files`: item index → path)
/// off the async runtime and flag the PRs with new commits. Never fails the
/// round: an unreadable file only leaves its PR unflagged.
pub(super) async fn flag_new_commits(items: &mut [PrInboxItem], files: Vec<(usize, PathBuf)>) {
    if files.is_empty() {
        return;
    }
    let read = tokio::task::spawn_blocking(move || {
        files.into_iter().map(|(index, path)| (index, reviewed_head_sha(&path))).collect::<Vec<_>>()
    })
    .await;
    match read {
        Ok(reviewed) => apply_flags(items, reviewed),
        Err(error) => tracing::warn!(event = "pr_inbox_task_files_read_failed", %error),
    }
}

async fn effective_prompt(db: &Db) -> Result<String, String> {
    features::require(db, PR_INBOX_FEATURE).await?;
    let settings = crate::commands::settings::read_settings(db).await?;
    Ok(rereview_prompt(&settings.pr_inbox_rereview_prompt_mode, &settings.pr_inbox_rereview_prompt))
}

/// The prompt the next re-review sends, behind the PR Inbox switch.
#[tauri::command]
pub async fn get_pr_inbox_rereview_prompt(db: State<'_, Db>) -> Result<String, String> {
    effective_prompt(db.inner()).await
}

/// `md` with the header's `key` set to `value`, line endings kept; None when
/// the header has no such key.
fn with_frontmatter_value(md: &str, key: &str, value: &str) -> Option<String> {
    let mut out = String::with_capacity(md.len());
    let mut lines = md.split_inclusive('\n');
    let opening = lines.next()?;
    if opening.trim().trim_start_matches('\u{feff}') != "---" {
        return None;
    }
    out.push_str(opening);
    let mut replaced = false;
    for line in lines.by_ref() {
        let body = line.trim_end_matches(['\r', '\n']);
        if body.trim() == "---" {
            out.push_str(line);
            break;
        }
        match body.split_once(':') {
            Some((k, _)) if !replaced && k.trim() == key => {
                out.push_str(&format!("{key}: {value}"));
                out.push_str(&line[body.len()..]);
                replaced = true;
            }
            _ => out.push_str(line),
        }
    }
    if !replaced {
        return None;
    }
    out.extend(lines);
    Some(out)
}

/// A git object id as `refetch_run` writes it.
fn is_commit_sha(sha: &str) -> bool {
    (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn restore_head_sha(db: &Db, run_id: &str, head_sha: &str) -> Result<(), String> {
    features::require(db, PR_INBOX_FEATURE).await?;
    if !is_commit_sha(head_sha) {
        return Err("not a commit SHA".to_string());
    }
    let input_path: Option<String> =
        sqlx::query_scalar("SELECT input_path FROM runs WHERE id = ? AND type = 'review_pr' AND deleted_at IS NULL")
            .bind(run_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            .flatten();
    let path = PathBuf::from(input_path.filter(|p| !p.is_empty()).ok_or("the review run has no task file")?);
    let head_sha = head_sha.to_string();
    tokio::task::spawn_blocking(move || {
        let md = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let restored = with_frontmatter_value(&md, "head_sha", &head_sha).ok_or("the task file has no head_sha")?;
        std::fs::write(&path, restored).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A re-review failed after `refetch_run` rewrote the task file: put back the
/// `head_sha` it was reviewed at, so the next round still flags the PR.
#[tauri::command]
pub async fn restore_pr_task_head_sha(db: State<'_, Db>, run_id: String, head_sha: String) -> Result<(), String> {
    restore_head_sha(db.inner(), &run_id, &head_sha).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings::set_setting;
    use crate::pr_inbox::seen::tests::pr;

    const SHA_A: &str = "1111111111111111111111111111111111111111";
    const SHA_B: &str = "2222222222222222222222222222222222222222";

    fn task_file(head_sha: &str, eol: &str) -> String {
        ["---", "pr: 44", &format!("head_sha: {head_sha}"), "fetched_at: x", "---", "", "# Title", ""].join(eol)
    }

    #[test]
    fn reads_head_sha_the_same_with_lf_and_crlf() {
        assert_eq!(frontmatter_value(&task_file(SHA_A, "\n"), "head_sha"), Some(SHA_A));
        assert_eq!(frontmatter_value(&task_file(SHA_A, "\r\n"), "head_sha"), Some(SHA_A));
    }

    #[test]
    fn reads_past_a_byte_order_mark() {
        let md = format!("\u{feff}{}", task_file(SHA_A, "\r\n"));
        assert_eq!(frontmatter_value(&md, "head_sha"), Some(SHA_A));
    }

    #[test]
    fn reads_the_header_only() {
        let md = "---\npr: 1\n---\n\nhead_sha: nope\n";
        assert_eq!(frontmatter_value(md, "head_sha"), None);
        assert_eq!(frontmatter_value("# No header\nhead_sha: nope\n", "head_sha"), None);
        assert_eq!(frontmatter_value("---\nhead_sha:\n---\n", "head_sha"), None);
        assert_eq!(frontmatter_value("", "head_sha"), None);
    }

    /// Fails the test if the reader is asked for anything past the header.
    struct NoBody;
    impl Read for NoBody {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("read past the header"))
        }
    }

    #[test]
    fn reads_the_header_and_stops_at_its_end() {
        let header = task_file(SHA_A, "\r\n");
        let header = &header[..header.find("---\r\n\r\n# Title").unwrap() + 5];
        let md = read_header(std::io::Cursor::new(header.as_bytes().to_vec()).chain(NoBody)).unwrap();
        assert_eq!(frontmatter_value(&md, "head_sha"), Some(SHA_A));
        // No header: stops after the first line.
        let md = read_header(std::io::Cursor::new(b"# Title\n".to_vec()).chain(NoBody)).unwrap();
        assert_eq!(md, "# Title\n");
        // A header that never closes stops at the byte cap.
        let endless = std::io::Cursor::new(b"---\n".to_vec()).chain(std::io::repeat(b'a'));
        assert_eq!(read_header(endless).unwrap().len() as u64, HEADER_LIMIT);
    }

    #[test]
    fn a_non_utf8_body_keeps_the_head_sha() {
        let mut bytes = task_file(SHA_A, "\n").into_bytes();
        bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
        let md = read_header(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(frontmatter_value(&md, "head_sha"), Some(SHA_A));
    }

    #[test]
    fn rewrites_only_the_header_head_sha_keeping_line_endings() {
        let md = format!("{}head_sha: {SHA_B}\r\n", task_file(SHA_B, "\r\n"));
        let restored = with_frontmatter_value(&md, "head_sha", SHA_A).unwrap();
        assert_eq!(frontmatter_value(&restored, "head_sha"), Some(SHA_A));
        assert_eq!(restored, md.replacen(SHA_B, SHA_A, 1), "body line and CRLF untouched");
        assert_eq!(with_frontmatter_value("---\npr: 1\n---\n", "head_sha", SHA_A), None);
        assert_eq!(with_frontmatter_value("# Title\n", "head_sha", SHA_A), None);
    }

    #[test]
    fn restores_only_a_commit_sha() {
        assert!(is_commit_sha(SHA_A));
        assert!(is_commit_sha("abc1234"));
        assert!(!is_commit_sha("abc12"));
        assert!(!is_commit_sha("abc1234\nevil: 1"));
        assert!(!is_commit_sha("../../etc"));
    }

    #[tokio::test]
    async fn restore_puts_the_reviewed_sha_back_in_the_runs_task_file() {
        let db = db().await;
        let dir = temp_dir();
        let path = dir.join("pr-44.md");
        std::fs::write(&path, task_file(SHA_B, "\r\n")).unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', '/p', 'c')").execute(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, ref_number, status, input_path, created_at) \
             VALUES ('r', 'p', 'review_pr', 44, 'done', ?, 'c'), ('x', 'p', 'adhoc', 1, 'done', ?, 'c')",
        )
        .bind(path.to_string_lossy().to_string())
        .bind(path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
        assert!(restore_head_sha(&db, "x", SHA_A).await.is_err(), "only review runs");
        assert!(restore_head_sha(&db, "r", "nope").await.is_err());
        restore_head_sha(&db, "r", SHA_A).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), task_file(SHA_A, "\r\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flags_only_two_known_different_shas() {
        assert!(!needs_rereview(Some(SHA_A), Some(SHA_A)));
        assert!(needs_rereview(Some(SHA_A), Some(SHA_B)));
        assert!(!needs_rereview(None, Some(SHA_B)));
        assert!(!needs_rereview(Some(SHA_A), None));
        assert!(!needs_rereview(Some(""), Some(SHA_B)));
        assert!(!needs_rereview(Some(SHA_A), Some("  ")));
        assert!(!needs_rereview(Some(&SHA_A.to_uppercase()), Some(SHA_A)));
    }

    #[test]
    fn default_prompt_is_the_briefed_text() {
        assert_eq!(
            DEFAULT_REREVIEW_PROMPT,
            "The pull request has new commits since your last review. Its task file has just been re-fetched with the latest diff, comments and reviews — read it again. Check whether each of your earlier findings was addressed and flag any new issues. Use the same review process and output format as before."
        );
    }

    #[test]
    fn custom_prompt_only_when_chosen_and_not_blank() {
        assert_eq!(rereview_prompt("custom", "  Look again  "), "Look again");
        assert_eq!(rereview_prompt("custom", "  \n "), DEFAULT_REREVIEW_PROMPT);
        assert_eq!(rereview_prompt("default", "Look again"), DEFAULT_REREVIEW_PROMPT);
        assert_eq!(rereview_prompt("", "Look again"), DEFAULT_REREVIEW_PROMPT);
        assert_eq!(rereview_prompt("weird", "Look again"), DEFAULT_REREVIEW_PROMPT);
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-rereview-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// #1: CRLF file at an older SHA → flagged; #2: same SHA → not; #3: file
    /// gone → not; #4: old file without `head_sha` → not; #5: no `headRefOid`.
    #[tokio::test]
    async fn flags_from_the_task_files() {
        let dir = temp_dir();
        let write = |name: &str, body: String| {
            let path = dir.join(name);
            std::fs::write(&path, body).unwrap();
            path
        };
        let moved = write("pr-1.md", task_file(SHA_A, "\r\n"));
        let same = write("pr-2.md", task_file(SHA_B, "\n"));
        let old = write("pr-4.md", "---\npr: 4\n---\n".to_string());
        let no_head = write("pr-5.md", task_file(SHA_A, "\n"));
        let mut items: Vec<PrInboxItem> = (1..=5).map(|n| pr("o", "r", n, &["A"])).collect();
        for item in &mut items[..4] {
            item.head_sha = Some(SHA_B.to_string());
        }
        let files = vec![(0, moved), (1, same), (2, dir.join("gone.md")), (3, old), (4, no_head)];
        flag_new_commits(&mut items, files).await;
        let flags: Vec<bool> = items.iter().map(|i| i.needs_rereview).collect();
        assert_eq!(flags, vec![true, false, false, false, false]);
        assert_eq!(items[0].reviewed_head_sha.as_deref(), Some(SHA_A));
        assert_eq!(items[2].reviewed_head_sha, None);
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
    async fn the_command_reads_the_saved_choice_behind_the_switch() {
        let db = db().await;
        assert_eq!(effective_prompt(&db).await.unwrap(), DEFAULT_REREVIEW_PROMPT);
        set_setting(&db, REREVIEW_PROMPT_KEY, "Mine").await.unwrap();
        assert_eq!(effective_prompt(&db).await.unwrap(), DEFAULT_REREVIEW_PROMPT);
        set_setting(&db, REREVIEW_PROMPT_MODE_KEY, "custom").await.unwrap();
        assert_eq!(effective_prompt(&db).await.unwrap(), "Mine");
        set_setting(&db, "feature.code_hosting.pr_inbox", "false").await.unwrap();
        assert_eq!(effective_prompt(&db).await.unwrap_err(), format!("feature_disabled: {PR_INBOX_FEATURE}"));
    }
}
