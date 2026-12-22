//! The changed-files part of a PR's `pr.md`: every page of GitHub's file list,
//! rendered with an explicit warning when the list or a diff is incomplete, so a
//! reviewing agent never judges a PR from a silently truncated view.

use octocrab::models::repos::DiffEntry;
use octocrab::Page;

/// Largest page GitHub serves for `GET /pulls/{n}/files` (the default is 30).
pub(crate) const PER_PAGE: u32 = 100;
/// GitHub's hard cap for `GET /pulls/{n}/files`.
pub(crate) const MAX_FILES: usize = 3000;

/// Calls `fetch_page(1), fetch_page(2), …` until a page is empty, reports no
/// next page, or `MAX_FILES` is reached. An error keeps what was already
/// fetched (unlike octocrab's `all_pages`, which drops it) and is returned
/// alongside.
pub(crate) async fn collect_pages<T, F, Fut>(mut fetch_page: F) -> (Vec<T>, Option<String>)
where
    F: FnMut(u32) -> Fut,
    Fut: std::future::Future<Output = Result<(Vec<T>, bool), String>>,
{
    let mut out = Vec::new();
    let mut page = 1;
    loop {
        match fetch_page(page).await {
            Ok((items, has_next)) => {
                if items.is_empty() {
                    break;
                }
                out.extend(items);
                if !has_next || out.len() >= MAX_FILES {
                    break;
                }
                page += 1;
            }
            Err(e) => return (out, Some(e)),
        }
    }
    out.truncate(MAX_FILES);
    (out, None)
}

/// Every changed file of the PR, in GitHub's order, plus the error that stopped
/// paging early (if any).
pub(crate) async fn fetch_pr_files(
    client: &octocrab::Octocrab,
    owner: &str,
    repo: &str,
    pr_number: u64,
) -> (Vec<DiffEntry>, Option<String>) {
    // Same route as octocrab's `list_files`, which takes no `per_page`/`page`.
    let route = format!("/repos/{owner}/{repo}/pulls/{pr_number}/files");
    let route = &route;
    collect_pages(move |page| async move {
        client
            .get::<Page<DiffEntry>, _, _>(route, Some(&[("per_page", PER_PAGE), ("page", page)]))
            .await
            .map(|p| (p.items, p.next.is_some()))
            .map_err(|e| e.to_string())
    })
    .await
}

/// The `changed_files` frontmatter value: GitHub's own count, or `unknown`.
pub(crate) fn changed_files_value(changed_files: Option<u64>) -> String {
    changed_files.map(|n| n.to_string()).unwrap_or_else(|| "unknown".to_string())
}

/// The `## Files Changed` and `## Diffs` sections of `pr.md`.
pub(crate) fn render_files_sections(
    files: &[DiffEntry],
    changed_files: Option<u64>,
    error: Option<&str>,
) -> String {
    if files.is_empty() {
        if let Some(e) = error {
            return format!("## Files Changed\n\n(Error fetching files: {})\n\n", e);
        }
    }

    let mut md = String::from("## Files Changed\n\n");
    let fetched = files.len();
    let count_differs = changed_files.is_some_and(|m| m != fetched as u64);
    let fetched_more = changed_files.is_some_and(|m| fetched as u64 > m);
    if error.is_none() && fetched_more {
        // More files than the PR header counted means a push landed between the
        // two requests, not that files are missing.
        md.push_str(&format!(
            "> **Warning: file count differs from the PR header** — fetched {} / {} files; the PR may have changed while fetching.\n\n",
            fetched,
            changed_files_value(changed_files),
        ));
    } else if error.is_some() || count_differs {
        let reason = match error {
            Some(e) => format!("; paging stopped on an error: {e}"),
            None if fetched >= MAX_FILES => {
                format!("; GitHub lists at most {MAX_FILES} files per pull request")
            }
            None => String::new(),
        };
        md.push_str(&format!(
            "> **Warning: incomplete file list** — fetched {} / {} files{}. Read the missing files with `gh pr diff` or git before judging the PR.\n\n",
            fetched,
            changed_files_value(changed_files),
            reason,
        ));
    }
    for file in files {
        md.push_str(&format!(
            "- `{}` (+{} -{}) [{:?}]\n",
            file.filename, file.additions, file.deletions, file.status,
        ));
    }
    md.push('\n');

    md.push_str("## Diffs\n\n");
    for file in files {
        match &file.patch {
            Some(patch) => {
                md.push_str(&format!("### `{}`\n\n```diff\n{}\n```\n\n", file.filename, patch));
            }
            None => md.push_str(&format!(
                "### `{}`\n\n_GitHub returned no diff for this file (too large, binary, or a pure rename); read it with `gh pr diff` or git._\n\n",
                file.filename,
            )),
        }
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn entry(name: &str, patch: Option<&str>) -> DiffEntry {
        serde_json::from_value(serde_json::json!({
            "sha": null,
            "filename": name,
            "status": "modified",
            "additions": 1,
            "deletions": 0,
            "changes": 1,
            "blob_url": null,
            "raw_url": null,
            "contents_url": "https://api.github.com/repos/o/r/contents/x",
            "patch": patch,
        }))
        .unwrap()
    }

    fn entries(prefix: &str, n: usize) -> Vec<DiffEntry> {
        (0..n).map(|i| entry(&format!("{prefix}{i:04}"), Some("@@ -1 +1 @@"))).collect()
    }

    fn list_lines(md: &str) -> Vec<&str> {
        md.lines().filter(|l| l.starts_with("- `")).collect()
    }

    /// Fake fetcher: serves `pages[page - 1]` and records every page asked for.
    async fn run(
        pages: Vec<Result<(Vec<DiffEntry>, bool), String>>,
    ) -> (Vec<DiffEntry>, Option<String>, Vec<u32>) {
        let calls = RefCell::new(Vec::new());
        let pages = RefCell::new(pages.into_iter());
        let (files, error) = collect_pages(|page| {
            calls.borrow_mut().push(page);
            std::future::ready(pages.borrow_mut().next().expect("asked past the last page"))
        })
        .await;
        (files, error, calls.into_inner())
    }

    #[tokio::test]
    async fn one_page_of_75_has_no_warning() {
        let (files, error, calls) = run(vec![Ok((entries("f", 75), false))]).await;
        assert_eq!(calls, [1]);
        assert!(error.is_none());
        let md = render_files_sections(&files, Some(75), None);
        assert_eq!(list_lines(&md).len(), 75);
        assert!(!md.contains("Warning"));
        assert!(md.contains("- `f0000` (+1 -0) [Modified]\n"));
    }

    #[tokio::test]
    async fn three_pages_keep_github_order() {
        let (files, error, calls) = run(vec![
            Ok((entries("a", 100), true)),
            Ok((entries("b", 100), true)),
            Ok((entries("c", 30), false)),
        ])
        .await;
        assert_eq!(calls, [1, 2, 3]);
        assert!(error.is_none());
        let expected: Vec<String> = ["a", "b", "c"]
            .iter()
            .zip([100, 100, 30])
            .flat_map(|(p, n)| (0..n).map(move |i| format!("{p}{i:04}")))
            .collect();
        let got: Vec<&str> = files.iter().map(|f| f.filename.as_str()).collect();
        assert_eq!(got, expected);
        let md = render_files_sections(&files, Some(230), None);
        let rendered: Vec<String> = expected.iter().map(|n| format!("- `{n}` (+1 -0) [Modified]")).collect();
        assert_eq!(list_lines(&md), rendered);
        assert!(!md.contains("Warning"));
    }

    #[tokio::test]
    async fn stops_at_github_cap() {
        let calls = RefCell::new(0u32);
        let (files, error) = collect_pages(|_| {
            *calls.borrow_mut() += 1;
            std::future::ready(Ok::<_, String>((entries("x", 100), true)))
        })
        .await;
        assert_eq!(files.len(), MAX_FILES);
        assert_eq!(calls.into_inner(), 30);
        assert!(error.is_none());
    }

    #[test]
    fn cap_reached_warns_with_counts() {
        let md = render_files_sections(&entries("x", 3000), Some(3500), None);
        assert!(md.contains("fetched 3000 / 3500 files"));
        assert!(md.contains("at most 3000"));
    }

    #[test]
    fn more_files_than_header_is_not_called_missing() {
        let md = render_files_sections(&entries("x", 31), Some(30), None);
        assert!(md.contains("fetched 31 / 30 files; the PR may have changed while fetching"));
        assert!(!md.contains("incomplete"));
        assert!(!md.contains("missing"));
    }

    #[test]
    fn file_without_patch_gets_a_note() {
        let files = [entry("a.rs", Some("@@ -1 +1 @@")), entry("logo.png", None)];
        let md = render_files_sections(&files, Some(2), None);
        assert!(md.contains("### `a.rs`\n\n```diff\n@@ -1 +1 @@\n```\n\n"));
        assert!(md.contains("### `logo.png`\n\n_GitHub returned no diff"));
        assert!(!md.contains("Warning"));
    }

    #[tokio::test]
    async fn error_on_page_two_keeps_page_one() {
        let (files, error, calls) =
            run(vec![Ok((entries("a", 100), true)), Err("boom".to_string())]).await;
        assert_eq!(calls, [1, 2]);
        assert_eq!(files.len(), 100);
        assert_eq!(error.as_deref(), Some("boom"));
        let md = render_files_sections(&files, Some(230), error.as_deref());
        assert_eq!(list_lines(&md).len(), 100);
        assert!(md.contains("fetched 100 / 230 files; paging stopped on an error: boom"));
    }

    #[tokio::test]
    async fn error_on_first_page_keeps_old_text() {
        let (files, error, _) = run(vec![Err("x".to_string())]).await;
        assert!(files.is_empty());
        let md = render_files_sections(&files, Some(5), error.as_deref());
        assert_eq!(md, "## Files Changed\n\n(Error fetching files: x)\n\n");
    }

    #[tokio::test]
    async fn empty_page_stops() {
        let (files, error, calls) = run(vec![Ok((Vec::new(), true))]).await;
        assert!(files.is_empty());
        assert!(error.is_none());
        assert_eq!(calls, [1]);
    }

    #[test]
    fn changed_files_value_formats() {
        assert_eq!(changed_files_value(Some(230)), "230");
        assert_eq!(changed_files_value(None), "unknown");
    }
}
