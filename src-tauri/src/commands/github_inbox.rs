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
}
