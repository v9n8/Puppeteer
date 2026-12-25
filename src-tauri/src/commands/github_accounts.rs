use super::accounts_sync::{emit_changed, AccountKind};
use super::infra_delete::{self, Target};
use crate::db::Db;
use crate::impact::{self, Origin};
use crate::runs::RunRegistry;
use crate::secrets;
use serde::Serialize;
use sqlx::Row;
use tauri::{AppHandle, State};
use uuid::Uuid;

#[derive(Debug, Serialize, Clone)]
pub struct GithubAccount {
    pub id: String,
    pub label: String,
    pub username: Option<String>,
    pub scopes: Vec<String>,
    pub has_pat: bool,
    pub created_at: String,
}

/// Classic PATs answer with an `X-OAuth-Scopes` header; fine-grained PATs (and
/// GitHub App tokens) send none, as their permissions are set per repository.
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    Classic,
    FineGrained,
}

#[derive(Debug, Serialize)]
pub struct PatValidation {
    pub username: String,
    pub scopes: Vec<String>,
    /// `false` only for a classic token lacking `repo`/`public_repo`: a
    /// fine-grained token has no scope gate, so older readers stop warning.
    pub has_repo_scope: bool,
    pub token_kind: TokenKind,
    /// Classic token with repo access but no org-read scope: GitHub then refuses
    /// team reviewer names in the PR Inbox queries.
    pub missing_read_org: bool,
}

/// What the `X-OAuth-Scopes` header says about a token.
#[derive(Debug, PartialEq, Eq)]
struct ScopeRead {
    token_kind: TokenKind,
    scopes: Vec<String>,
    has_repo_scope: bool,
    missing_read_org: bool,
}

/// The header's presence, not its content, tells the kind: an empty header is a
/// classic token with no scopes.
fn read_scopes(header: Option<&str>) -> ScopeRead {
    let Some(header) = header else {
        return ScopeRead {
            token_kind: TokenKind::FineGrained,
            scopes: Vec::new(),
            has_repo_scope: true,
            missing_read_org: false,
        };
    };
    let scopes: Vec<String> = header
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let has = |names: &[&str]| scopes.iter().any(|s| names.contains(&s.as_str()));
    let has_repo_scope = has(&["repo", "public_repo"]);
    let missing_read_org = has_repo_scope && !crate::pr_inbox::gql_scopes::can_read_team_slugs(&scopes);
    ScopeRead {
        token_kind: TokenKind::Classic,
        scopes,
        has_repo_scope,
        missing_read_org,
    }
}

fn row_to_account(row: &sqlx::sqlite::SqliteRow) -> GithubAccount {
    let id: String = row.get("id");
    let scopes_str: Option<String> = row.get("scopes");
    let scopes = scopes_str
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let has_pat = secrets::has_account_pat(&id);
    GithubAccount {
        label: row.get("label"),
        username: row.get("username"),
        scopes,
        has_pat,
        created_at: row.get("created_at"),
        id,
    }
}

/// Validate a raw PAT against the GitHub API, returning the login + token scopes.
async fn validate_token(pat: &str) -> Result<PatValidation, String> {
    // Bounded so a stalled connection fails the check instead of hanging it.
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get("https://api.github.com/user")
        .header("Authorization", format!("Bearer {}", pat))
        .header("User-Agent", "puppeteer/0.1")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API error: {}", resp.status()));
    }

    let read = read_scopes(
        resp.headers()
            .get("x-oauth-scopes")
            .and_then(|v| v.to_str().ok()),
    );

    let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let username = json["login"].as_str().unwrap_or("unknown").to_string();

    Ok(PatValidation {
        username,
        scopes: read.scopes,
        has_repo_scope: read.has_repo_scope,
        token_kind: read.token_kind,
        missing_read_org: read.missing_read_org,
    })
}

#[tauri::command]
pub async fn list_github_accounts(db: State<'_, Db>) -> Result<Vec<GithubAccount>, String> {
    let rows = sqlx::query(
        "SELECT id, label, username, scopes, created_at FROM github_accounts ORDER BY label",
    )
    .fetch_all(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    Ok(rows.iter().map(row_to_account).collect())
}

#[tauri::command]
pub async fn create_github_account(
    app: AppHandle,
    db: State<'_, Db>,
    label: String,
    pat: String,
) -> Result<GithubAccount, String> {
    // Validate first so we can store the login + scopes alongside the account.
    let validation = validate_token(&pat).await?;

    let id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let scopes_str = validation.scopes.join(", ");

    sqlx::query(
        "INSERT INTO github_accounts (id, label, username, scopes, created_at) VALUES (?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&label)
    .bind(&validation.username)
    .bind(&scopes_str)
    .bind(&now)
    .execute(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    secrets::set_account_pat(&id, &pat).map_err(|e| e.to_string())?;
    emit_changed(&app, AccountKind::Github);

    Ok(GithubAccount {
        id,
        label,
        username: Some(validation.username),
        scopes: validation.scopes,
        has_pat: true,
        created_at: now,
    })
}

#[tauri::command]
pub async fn update_github_account(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    label: String,
    pat: Option<String>,
) -> Result<GithubAccount, String> {
    // If a new PAT is supplied, re-validate and refresh username/scopes.
    if let Some(pat) = pat.as_ref().filter(|p| !p.trim().is_empty()) {
        let validation = validate_token(pat).await?;
        let scopes_str = validation.scopes.join(", ");
        sqlx::query("UPDATE github_accounts SET label = ?, username = ?, scopes = ? WHERE id = ?")
            .bind(&label)
            .bind(&validation.username)
            .bind(&scopes_str)
            .bind(&id)
            .execute(db.inner())
            .await
            .map_err(|e| e.to_string())?;
        secrets::set_account_pat(&id, pat).map_err(|e| e.to_string())?;
        crate::pr_inbox::gql_scopes::forget_account(&id);
    } else {
        sqlx::query("UPDATE github_accounts SET label = ? WHERE id = ?")
            .bind(&label)
            .bind(&id)
            .execute(db.inner())
            .await
            .map_err(|e| e.to_string())?;
    }

    let row = sqlx::query(
        "SELECT id, label, username, scopes, created_at FROM github_accounts WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(db.inner())
    .await
    .map_err(|e| e.to_string())?;
    emit_changed(&app, AccountKind::Github);

    Ok(row_to_account(&row))
}

/// Deletes the account and its project links in one transaction (see
/// `infra_delete`); the PAT goes after the commit, so a failed delete keeps it.
#[tauri::command]
pub async fn delete_github_account(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
    expected_fingerprint: Option<String>,
) -> Result<(), String> {
    let live = infra_delete::live_run_ids(registry.inner()).await;
    let done =
        infra_delete::apply_delete(db.inner(), Target::Github, &id, &live, expected_fingerprint.as_deref()).await?;
    if let Err(error) = secrets::delete_account_pat(&id) {
        tracing::warn!(event = "git_pat_delete_failed", account_id = %id, %error);
    }
    crate::pr_inbox::gql_scopes::forget_account(&id);
    emit_changed(&app, AccountKind::Github);
    impact::notify_applied(&app, Origin::Desktop, &done.plan);
    Ok(())
}

#[tauri::command]
pub async fn validate_github_account(
    db: State<'_, Db>,
    id: String,
) -> Result<PatValidation, String> {
    let pat = secrets::get_account_pat(&id).map_err(|e| format!("No PAT stored: {}", e))?;
    let validation = validate_token(&pat).await?;

    // Refresh cached username/scopes from the live check.
    let scopes_str = validation.scopes.join(", ");
    let _ = sqlx::query("UPDATE github_accounts SET username = ?, scopes = ? WHERE id = ?")
        .bind(&validation.username)
        .bind(&scopes_str)
        .bind(&id)
        .execute(db.inner())
        .await;
    // The scopes may have been edited on github.com: PR Inbox tries team fields
    // again. After the UPDATE, so a round between them cannot re-mark the
    // account from the old scopes.
    crate::pr_inbox::gql_scopes::forget_account(&id);

    Ok(validation)
}

/// Make `account_id` the project's default GitHub account (enabling it), or
/// clear the default with `None`.
#[tauri::command]
pub async fn set_project_github_account(
    db: State<'_, Db>,
    project_id: String,
    account_id: Option<String>,
) -> Result<(), String> {
    super::project_git_accounts::set_default(
        db.inner(),
        super::project_git_accounts::GITHUB,
        &project_id,
        account_id.as_deref(),
    )
    .await
}

/// Which GitHub accounts a session uses: the default (the run's pin, else the
/// project's default) and every account it may pick. Ids only — lets the session
/// view badge the account a pinned run actually runs as.
#[tauri::command]
pub async fn get_run_github_accounts(
    db: State<'_, Db>,
    project_id: String,
    run_id: Option<String>,
) -> Result<crate::runs::broker::token::GithubRunAccounts, String> {
    crate::runs::broker::token::resolve_github_run_accounts(
        db.inner(),
        &project_id,
        run_id.as_deref(),
    )
    .await
}

#[cfg(test)]
#[path = "github_accounts_tests.rs"]
mod tests;
