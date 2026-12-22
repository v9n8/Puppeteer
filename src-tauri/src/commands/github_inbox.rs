use super::github::{fetch_review_requested_prs, PrInboxResult, PR_INBOX_FEATURE};
use crate::db::Db;
use std::future::Future;
use std::time::Duration;
use tauri::State;

/// Cap on one inbox refresh across every account. The HTTP client timeouts bound
/// each request, but retries and paging over several accounts can still add up.
const INBOX_TIMEOUT: Duration = Duration::from_secs(120);

const INBOX_TIMEOUT_MESSAGE: &str = "Timed out fetching review requests from GitHub";

/// List every open PR where the signed-in user is a requested reviewer
/// (see [`fetch_review_requested_prs`]), failing instead of hanging when GitHub
/// stops answering.
#[tauri::command]
pub async fn list_review_requested_prs(db: State<'_, Db>) -> Result<PrInboxResult, String> {
    crate::features::require(db.inner(), PR_INBOX_FEATURE).await?;
    with_deadline(INBOX_TIMEOUT, fetch_review_requested_prs(db.inner())).await
}

/// Latest live `review_pr` run `(id, status)` for PR `number` of one tracked repo.
/// PR numbers are only unique within a repo, so a project tracking several repos
/// must match on `repo_id` too; runs whose repo was removed (NULL) never match.
pub(crate) async fn latest_review_run(
    db: &Db,
    project_id: &str,
    repo_id: &str,
    number: i64,
) -> Result<Option<(String, String)>, String> {
    sqlx::query_as(
        "SELECT id, status FROM runs
         WHERE project_id = ? AND repo_id = ? AND type = 'review_pr' AND ref_number = ?
           AND deleted_at IS NULL
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(project_id)
    .bind(repo_id)
    .bind(number)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())
}

async fn with_deadline<T>(
    limit: Duration,
    fut: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(limit, fut)
        .await
        .unwrap_or_else(|_| Err(INBOX_TIMEOUT_MESSAGE.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // tokio's `test-util` (paused clock) is not enabled, so use a short real limit.
    #[tokio::test]
    async fn with_deadline_fails_a_fetch_that_never_finishes() {
        let result: Result<(), String> =
            with_deadline(Duration::from_millis(20), std::future::pending()).await;
        assert_eq!(result, Err(INBOX_TIMEOUT_MESSAGE.to_string()));
    }

    #[tokio::test]
    async fn with_deadline_passes_through_a_result_that_arrives_in_time() {
        let ok = with_deadline(INBOX_TIMEOUT, async { Ok::<_, String>(7) }).await;
        assert_eq!(ok, Ok(7));
        let err = with_deadline(INBOX_TIMEOUT, async { Err::<u8, _>("boom".to_string()) }).await;
        assert_eq!(err, Err("boom".to_string()));
    }

    /// Project `p` tracks repos `fe` and `be`; `runs` rows are
    /// `(id, repo_id, engine, created_at, deleted_at)` review runs for PR #44.
    async fn review_db(runs: &[(&str, Option<&str>, &str, &str, Option<&str>)]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', '/p', 'c')",
            "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
             ('fe', 'p', 'fe', '/p/fe', 'o', 'fe', 'c'), ('be', 'p', 'be', '/p/be', 'o', 'be', 'c')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        for (id, repo_id, engine, created_at, deleted_at) in runs {
            sqlx::query(
                "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, created_at, deleted_at) \
                 VALUES (?, 'p', ?, 'review_pr', 44, 'done', ?, ?, ?)",
            )
            .bind(id)
            .bind(repo_id)
            .bind(engine)
            .bind(created_at)
            .bind(deleted_at)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    async fn run_id(db: &Db, repo_id: &str) -> Option<String> {
        latest_review_run(db, "p", repo_id, 44).await.unwrap().map(|(id, _)| id)
    }

    #[tokio::test]
    async fn latest_review_run_ignores_the_same_pr_number_in_another_repo() {
        let db = review_db(&[("be-run", Some("be"), "claude", "2026-01-01", None)]).await;
        assert_eq!(run_id(&db, "fe").await, None);
    }

    #[tokio::test]
    async fn latest_review_run_links_each_repo_to_its_own_run() {
        let db = review_db(&[
            ("be-run", Some("be"), "claude", "2026-01-01", None),
            ("fe-run", Some("fe"), "codex", "2026-01-02", None),
        ])
        .await;
        assert_eq!(run_id(&db, "be").await.as_deref(), Some("be-run"));
        assert_eq!(
            latest_review_run(&db, "p", "fe", 44).await.unwrap(),
            Some(("fe-run".to_string(), "done".to_string()))
        );
    }

    #[tokio::test]
    async fn latest_review_run_returns_the_newest_run() {
        let db = review_db(&[
            ("old", Some("fe"), "claude", "2026-01-01", None),
            ("new", Some("fe"), "codex", "2026-01-02", None),
        ])
        .await;
        assert_eq!(run_id(&db, "fe").await.as_deref(), Some("new"));
    }

    #[tokio::test]
    async fn latest_review_run_skips_deleted_runs() {
        let db = review_db(&[
            ("live", Some("fe"), "claude", "2026-01-01", None),
            ("gone", Some("fe"), "codex", "2026-01-02", Some("2026-01-03")),
        ])
        .await;
        assert_eq!(run_id(&db, "fe").await.as_deref(), Some("live"));
    }

    #[tokio::test]
    async fn latest_review_run_skips_runs_without_a_repo() {
        let db = review_db(&[
            ("orphan-claude", None, "claude", "2026-01-01", None),
            ("orphan-codex", None, "codex", "2026-01-02", None),
        ])
        .await;
        assert_eq!(run_id(&db, "fe").await, None);
        assert_eq!(run_id(&db, "be").await, None);
    }
}
