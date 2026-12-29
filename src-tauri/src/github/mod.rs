use crate::db::Db;
use crate::secrets;
use anyhow::{anyhow, Result};
use octocrab::Octocrab;
use sqlx::Row;
use std::time::Duration;

// Without timeouts a connection left half-open (e.g. after the machine sleeps)
// never returns and the PR inbox spins forever.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Build an Octocrab client for a PAT with connect / read / write timeouts.
fn build_client(pat: String) -> Result<Octocrab> {
    Ok(Octocrab::builder()
        .personal_token(pat)
        .set_connect_timeout(Some(CONNECT_TIMEOUT))
        .set_read_timeout(Some(READ_TIMEOUT))
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .build()?)
}

/// Build an Octocrab client using the PAT of the GitHub account linked to this project.
pub async fn client_for_project(db: &Db, project_id: &str) -> Result<Octocrab> {
    let row = sqlx::query("SELECT github_account_id FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_one(db)
        .await?;
    let account_id: Option<String> = row.get("github_account_id");
    let account_id = account_id.ok_or_else(|| {
        anyhow!("No GitHub account linked to this project. Link one in project settings.")
    })?;

    // A shared helper: off the worker, so a future background caller cannot stall it behind a prompt.
    let pat = off_worker(move || project_pat(&account_id)).await?;
    build_client(pat)
}

fn project_pat(account_id: &str) -> Result<String> {
    secrets::get_account_pat(account_id)
        .map_err(|_| anyhow!("No PAT stored for the linked GitHub account. Re-enter it in Settings."))
}

/// Build an Octocrab client directly from a GitHub account's stored PAT. Unlike
/// `client_for_project`, this is not tied to any project — used by the PR inbox
/// which aggregates review requests across all configured accounts.
pub fn client_for_account(account_id: &str) -> Result<Octocrab> {
    let pat = secrets::get_account_pat(account_id)
        .map_err(|_| anyhow!("No PAT stored for GitHub account. Re-enter it in Settings."))?;
    build_client(pat)
}

/// The client of a GitHub account for a background round (PR inbox, My PRs), `None` when the account
/// has no PAT stored. The Keychain reads run on the blocking pool: behind a macOS prompt they wait as
/// long as the dialog stays open, and on an async worker the round's deadline could never fire while
/// its single-flight lock stays held.
pub async fn account_client(account_id: String) -> Result<Option<Octocrab>> {
    off_worker(move || account_client_now(&account_id)).await
}

fn account_client_now(account_id: &str) -> Result<Option<Octocrab>> {
    if !secrets::has_account_pat(account_id) {
        return Ok(None);
    }
    client_for_account(account_id).map(Some)
}

/// `read` on the blocking pool. A failed task (a panic) is logged and comes back as an error, never
/// as success.
async fn off_worker<T: Send + 'static>(read: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(read).await.unwrap_or_else(|e| {
        tracing::warn!(event = "github_keychain_task_failed", error = %e);
        Err(anyhow!("Reading the GitHub token did not finish"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[tokio::test]
    async fn build_client_accepts_the_timeouts() {
        // Octocrab's builder needs a Tokio runtime to spawn its client service.
        assert!(build_client("ghp_test".to_string()).is_ok());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn off_worker_lets_a_deadline_fire_while_the_keychain_waits() {
        let started = Instant::now();
        let read = off_worker(|| {
            std::thread::sleep(Duration::from_millis(200));
            Ok(())
        });
        let outcome = tokio::time::timeout(Duration::from_millis(50), read).await;
        let elapsed = started.elapsed();
        assert!(outcome.is_err(), "the deadline must fire");
        assert!(elapsed < Duration::from_millis(150), "the deadline fired late: {elapsed:?}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_keychain_task_is_an_error() {
        let e = off_worker(|| -> Result<()> { panic!("boom") }).await.unwrap_err();
        assert!(!e.to_string().contains("boom"), "{e}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_client_builds_on_the_blocking_pool() {
        assert!(off_worker(|| build_client("ghp_test".to_string())).await.is_ok());
    }

    /// The background paths whose Keychain reads were moved off the async workers: no `secrets::`
    /// call may come back into an async fn body there (only the named fn of the shared big files).
    #[test]
    fn hot_paths_read_the_keychain_off_the_worker() {
        const FILES: &[(&str, &str)] = &[
            ("pr_inbox/fetch.rs", include_str!("../pr_inbox/fetch.rs")),
            ("pr_inbox/my_prs/fetch.rs", include_str!("../pr_inbox/my_prs/fetch.rs")),
            ("github_mentions/mod.rs", include_str!("../github_mentions/mod.rs")),
            ("github_mentions/fetch.rs", include_str!("../github_mentions/fetch.rs")),
            ("runs/broker/token.rs", include_str!("../runs/broker/token.rs")),
            ("commands/mcp_secret_reads.rs", include_str!("../commands/mcp_secret_reads.rs")),
            ("commands/settings_backup/secret_reads.rs", include_str!("../commands/settings_backup/secret_reads.rs")),
        ];
        const FNS: &[(&str, &str, &str)] = &[
            // Split so this table never matches its own anchor.
            ("github/mod.rs", include_str!("mod.rs"), concat!("pub async fn ", "account_client(")),
            ("commands/mcp.rs", include_str!("../commands/mcp.rs"), "pub async fn resolve_run_mcp_servers("),
            ("commands/settings_backup.rs", include_str!("../commands/settings_backup.rs"), "async fn collect("),
        ];
        let scan = crate::remote::lock_scan::secrets_calls_in_async_fns;
        assert!(!scan("async fn f() { crate::secrets::get(); }").is_empty(), "the scan sees nothing");
        let mut bad = Vec::new();
        for (name, src) in FILES {
            bad.extend(scan(src).into_iter().map(|l| format!("{name} {l}")));
        }
        for (name, src, anchor) in FNS {
            // A Windows checkout has CRLF endings; the end anchor is written with `\n`.
            let src = src.replace("\r\n", "\n");
            let Some(start) = src.find(anchor) else {
                bad.push(format!("{name}: `{anchor}` is gone"));
                continue;
            };
            let len = src[start..].find("\n}\n").unwrap_or_else(|| panic!("{name}: end of `{anchor}` not found"));
            let body = &src[start..start + len + 2];
            assert!(body.contains("async fn "), "{name}: the slice lost its `async fn`");
            bad.extend(scan(body).into_iter().map(|l| format!("{name} `{anchor}` {l}")));
        }
        assert!(bad.is_empty(), "Keychain call on an async worker:\n{}", bad.join("\n"));
    }
}
