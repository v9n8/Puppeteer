//! A session's branch and GitHub repo, read at the end of each turn (Claude
//! and Codex both end through the drain), so a later round can look its PR up
//! by branch. `runs.git_head` has no writer, so the branch is read here. Only
//! while auto-Done is on: nothing else reads it, so no git runs otherwise.

use crate::commands::git_diff;
use crate::commands::git_ship::remote::{self, Provider, Transport};
use crate::commands::github::PR_INBOX_FEATURE;
use crate::db::Db;
use crate::gitx;

/// Record the branch of `run_id`'s folder without holding up the turn's end.
pub(crate) fn note_turn_end(db: &Db, run_id: &str) {
    let (db, run_id) = (db.clone(), run_id.to_string());
    tauri::async_runtime::spawn(async move {
        if let Err(error) = record_branch(&db, &run_id).await {
            tracing::debug!(event = "auto_done_branch_unread", run_id = %run_id, %error);
        }
    });
}

async fn record_branch(db: &Db, run_id: &str) -> Result<(), String> {
    // Ordinary sessions only: no side chat, no worker.
    let project: Option<String> = sqlx::query_scalar(
        "SELECT project_id FROM runs WHERE id = ? AND type = 'session'
           AND side_of_run_id IS NULL AND conductor_run_id IS NULL",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let Some(project) = project else { return Ok(()) };
    if !crate::features::is_on(db, PR_INBOX_FEATURE).await || !super::is_on(db).await {
        return Ok(());
    }
    let tracked: Vec<String> = crate::pr_inbox::link::load_repos(db)
        .await?
        .into_iter()
        .filter(|r| r.project_id == project)
        .map(|r| format!("{}/{}", r.github_owner, r.github_repo))
        .collect();
    if tracked.is_empty() {
        return Ok(());
    }
    let dir = git_diff::git_dir(db, run_id).await?;
    let (branch, urls) = git_diff::blocking(move || {
        let top = gitx::repo_top(&dir)?.ok_or("not a git repository")?;
        let urls: Vec<String> = crate::commands::git_ship::remote_names(&top)?
            .iter()
            .filter_map(|name| crate::commands::git_ship::push_url(&top, name).ok())
            .collect();
        Ok((gitx::current_branch(&top)?, urls))
    })
    .await?;
    let repo = match_tracked(&urls, &tracked);
    // A detached HEAD keeps the last branch; a linked PR is never moved.
    sqlx::query(
        "UPDATE runs SET git_branch = COALESCE(?, git_branch),
           pr_repo = CASE WHEN pr_number IS NULL THEN COALESCE(?, pr_repo) ELSE pr_repo END
         WHERE id = ?",
    )
    .bind(branch)
    .bind(repo)
    .bind(run_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// The tracked `owner/repo` (as stored) that one of the GitHub remote `urls`
/// points at, case-insensitively. A GitLab or other remote never matches.
pub(crate) fn match_tracked(urls: &[String], tracked: &[String]) -> Option<String> {
    urls.iter()
        .map(|url| remote::parse_remote(url))
        .filter(|r| r.transport != Transport::Other && remote::provider(&r.host, &[]) == Provider::Github)
        .filter(|r| !r.owner.is_empty() && !r.repo.is_empty())
        .find_map(|r| {
            let full = format!("{}/{}", r.owner, r.repo);
            tracked.iter().find(|t| t.eq_ignore_ascii_case(&full)).cloned()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_github_remote_of_a_tracked_repo_matches_in_any_case() {
        let tracked = s(&["Octo/Shop", "octo/other"]);
        for url in ["git@github.com:octo/shop.git", "https://github.com/OCTO/shop", "ssh://git@github.com/octo/shop.git"] {
            assert_eq!(match_tracked(&s(&[url]), &tracked).as_deref(), Some("Octo/Shop"), "{url}");
        }
        let both = s(&["https://github.com/someone/fork.git", "git@github.com:octo/other.git"]);
        assert_eq!(match_tracked(&both, &tracked).as_deref(), Some("octo/other"));
    }

    #[test]
    fn gitlab_local_and_untracked_remotes_never_match() {
        let tracked = s(&["octo/shop"]);
        for url in ["git@gitlab.com:octo/shop.git", "https://gitlab.example.com/octo/shop", "/srv/git/octo/shop", "https://github.com/octo/elsewhere"] {
            assert_eq!(match_tracked(&s(&[url]), &tracked), None, "{url}");
        }
        assert_eq!(match_tracked(&[], &tracked), None);
    }
}
