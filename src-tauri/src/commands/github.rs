use crate::commands::github_pr_files;
use crate::db::Db;
use crate::github;
use crate::gitlab;
use crate::secrets;

use serde::Serialize;
use std::fs;
use std::path::Path;
use tauri::State;
use uuid::Uuid;

/// The PR inbox command is refused while it is off (`features::require`).
pub const PR_INBOX_FEATURE: &str = "code_hosting.pr_inbox";

#[derive(Debug, Serialize, Clone)]
pub struct RunRecord {
    pub id: String,
    pub project_id: String,
    pub repo_id: Option<String>,
    pub run_type: String,
    pub ref_number: Option<i64>,
    pub status: String,
    pub engine: String,
    /// Model the run executes with, resolved at start/resume; `None` until it
    /// has started (a compare member keeps its picked model from creation), or
    /// when the engine used its own default.
    #[serde(default)]
    pub model: Option<String>,
    pub input_path: Option<String>,
    pub output_path: Option<String>,
    pub session_id: Option<String>,
    pub claude_account_id: Option<String>,
    /// The Codex account the run ran with, or was switched to; `None` = follow
    /// project → default, as for Claude.
    #[serde(default)]
    pub codex_account_id: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub created_at: String,
    /// Last time this session was worked on (start/resume, a turn, or a transcript
    /// touched outside Puppeteer). Drives the History order. Null when nothing has
    /// happened since creation; readers fall back to finished/started/created_at.
    #[serde(default)]
    pub last_activity_at: Option<String>,
    /// Human label for the run. Null for issue/PR runs (UI derives "Issue #N");
    /// set for standalone `session` runs from the first user message.
    pub title: Option<String>,
    /// Pinned runs sort to the top of the History list.
    #[serde(default)]
    pub pinned: bool,
    /// Protected runs are skipped by "Clear all" so an important session
    /// survives a bulk cleanup. Independent of `pinned`.
    #[serde(default)]
    pub protected: bool,
    /// `Some("conductor")` marks a session that drives worker sessions; `None`
    /// for an ordinary session or an issue/PR run.
    #[serde(default)]
    pub role: Option<String>,
    /// Id of the conductor run that spawned this session, when it is a worker.
    #[serde(default)]
    pub conductor_run_id: Option<String>,
    /// Response style the run last ran with (`runs.style`, UX-17): a built-in
    /// key or a style id. Only `list_runs` fills it; the composer's style chip
    /// shows it, since a resume keeps it.
    #[serde(default)]
    pub style: Option<String>,
    /// Reasoning effort the run last ran with (`runs.effort`, UX-19): a resume
    /// keeps it. Only `list_runs` fills it, for the composer's effort chip.
    #[serde(default)]
    pub effort: Option<String>,
    /// The session this one was forked from (`runs.forked_from_run_id`, UX-28);
    /// None when it was not, or that session was deleted since. Only `list_runs`
    /// and `fork_run` fill it; the session header links back to it.
    #[serde(default)]
    pub forked_from_run_id: Option<String>,
    /// Why the run ended when the user did not end it (`runs.end_reason`,
    /// HD-04): `"app_closed"` when the app exited mid-run. None otherwise, and
    /// again once the run runs a turn. Only `list_runs` fills it.
    #[serde(default)]
    pub end_reason: Option<String>,
    /// The session's flag (`runs.flag_id`, V3-18): a `session_flags.id`, None =
    /// no flag. Only `list_runs` fills it; a new, rerun or forked run has none.
    #[serde(default)]
    pub flag_id: Option<String>,
    /// `runs.worktree_path` (V3-23): the worker's worktree; None = Project dir.
    #[serde(default)]
    pub worktree_path: Option<String>,
    /// `runs.archived_at` (CA-08): when the session was archived; None = not
    /// archived. `list_runs` and `refetch_run` fill it; History and the Board hide it.
    #[serde(default)]
    pub archived_at: Option<String>,
    /// `runs.unread_at` (UX-106): when the turn ended unread; None = read.
    pub unread_at: Option<String>,
    /// `runs.snoozed_until` (TU-11): when a snoozed session comes back (RFC 3339
    /// UTC); None = not snoozed. Only `list_runs` fills it.
    #[serde(default)]
    pub snoozed_until: Option<String>,
    /// `runs.mirrored` (UX-174): synced in from outside the app.
    pub mirrored: bool,
    /// `runs.compare_group_id` (TU-04): the compare group this session was
    /// started in; None for any other run. Only `list_runs` fills it.
    #[serde(default)]
    pub compare_group_id: Option<String>,
}

/// Repo identity loaded from the `repos` row, used to branch fetch by provider
/// (FR-005/BR-001) and to build the `repo_slug` task directory (BR-008).
struct RepoIdentity {
    id: String,
    provider: String,
    github_owner: Option<String>,
    github_repo: Option<String>,
    gitlab_project_path: Option<String>,
    gitlab_project_id: Option<i64>,
}

impl RepoIdentity {
    /// `<owner_or_namespace>`/`<repo>` pair used to build the repo_slug.
    /// For GitHub uses owner/repo; for GitLab splits `namespace/project` from
    /// the stored path (last segment = repo, the rest = namespace).
    fn slug_owner_repo(&self) -> (String, String) {
        match self.provider.as_str() {
            "gitlab" => {
                let path = self.gitlab_project_path.clone().unwrap_or_default();
                match path.rsplit_once('/') {
                    Some((ns, proj)) => (ns.to_string(), proj.to_string()),
                    None => (String::new(), path),
                }
            }
            _ => (
                self.github_owner.clone().unwrap_or_default(),
                self.github_repo.clone().unwrap_or_default(),
            ),
        }
    }

    fn slug(&self) -> String {
        let (owner, repo) = self.slug_owner_repo();
        gitlab::repo_slug(&self.provider, &owner, &repo, &self.id)
    }
}

/// Load a repo's provider identity from the DB.
async fn load_repo_identity(db: &Db, repo_id: &str) -> Result<RepoIdentity, String> {
    use sqlx::Row;
    let row = sqlx::query(
        "SELECT id, provider, github_owner, github_repo, gitlab_project_path, gitlab_project_id FROM repos WHERE id = ?",
    )
    .bind(repo_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(RepoIdentity {
        id: row.get("id"),
        // Older rows may predate the column; treat NULL/empty as github (BR-001).
        provider: row
            .get::<Option<String>, _>("provider")
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "github".to_string()),
        github_owner: row.get("github_owner"),
        github_repo: row.get("github_repo"),
        gitlab_project_path: row.get("gitlab_project_path"),
        gitlab_project_id: row.get("gitlab_project_id"),
    })
}

/// Build a GitLab REST client for a project's linked GitLab account (SEC-001/002).
/// Resolves host from the account and the PAT from the Keychain at call time.
async fn gitlab_client_for(
    db: &Db,
    project_id: &str,
    repo: &RepoIdentity,
) -> Result<gitlab::GitlabClient, String> {
    use sqlx::Row;
    let row = sqlx::query("SELECT gitlab_account_id FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let account_id: Option<String> = row.get("gitlab_account_id");
    let account_id = account_id
        .filter(|s| !s.is_empty())
        .ok_or("gitlab_account_missing: No GitLab account is linked to this project. Link one in the project settings.")?;

    let acc_row = sqlx::query("SELECT host FROM gitlab_accounts WHERE id = ?")
        .bind(&account_id)
        .fetch_one(db)
        .await
        .map_err(|_| "gitlab_account_not_found: The linked GitLab account was not found.".to_string())?;
    let host: Option<String> = acc_row.get("host");

    let pat = secrets::get_gitlab_account_pat(&account_id)
        .map_err(|_| "gitlab_pat_missing: The GitLab account has no access token. Enter it again in Settings.".to_string())?;

    gitlab::GitlabClient::new(
        host.as_deref(),
        repo.gitlab_project_id,
        repo.gitlab_project_path.as_deref(),
        pat,
    )
}

/// Returns true if a GitHub user account should be treated as a bot and
/// therefore excluded from fetched comments. Catches:
/// - accounts GitHub itself marks with `type == "Bot"` (GitHub Apps)
/// - login suffix `[bot]` (e.g. `dependabot[bot]`, `coderabbitai[bot]`)
/// - well-known review bots that post via PAT under a normal user account
pub(crate) fn is_bot_user(login: &str, user_type: &str) -> bool {
    if user_type.eq_ignore_ascii_case("Bot") {
        return true;
    }
    let lower = login.to_ascii_lowercase();
    if lower.ends_with("[bot]") {
        return true;
    }
    matches!(
        lower.as_str(),
        "coderabbitai"
            | "claude"
            | "claude-bot"
            | "github-actions"
            | "dependabot"
            | "renovate"
            | "codecov"
            | "sonarcloud"
            | "greptileai"
            | "sweep-ai"
    )
}

/// Human-readable label for a PR review's state.
fn review_state_label(state: Option<octocrab::models::pulls::ReviewState>) -> &'static str {
    use octocrab::models::pulls::ReviewState::*;
    match state {
        Some(Approved) => "approved these changes",
        Some(ChangesRequested) => "requested changes",
        Some(Commented) => "commented",
        Some(Dismissed) => "dismissed their review",
        Some(Pending) => "pending review",
        Some(Open) => "review",
        None => "review",
        _ => "review",
    }
}

/// Fetch an issue + its human comments from GitHub and render the task markdown.
/// Shared by `fetch_issue` (new run) and `refetch_run` (overwrite in place).
async fn build_issue_markdown(
    client: &octocrab::Octocrab,
    owner: &str,
    repo: &str,
    issue_number: u64,
) -> Result<String, String> {
    // Fetch issue
    let issue = client
        .issues(owner, repo)
        .get(issue_number)
        .await
        .map_err(|e| e.to_string())?;

    // Fetch comments
    let comments = client
        .issues(owner, repo)
        .list_comments(issue_number)
        .per_page(100)
        .send()
        .await
        .map_err(|e| e.to_string())?;

    // Build markdown content
    let mut md = format!(
        "---\nissue: {}\ntitle: {}\nauthor: {}\ncreated: {}\nlabels: {}\nfetched_at: {}\n---\n\n# {}\n\n{}\n\n",
        issue_number,
        issue.title.as_str(),
        issue.user.login.as_str(),
        issue.created_at.to_string(),
        issue.labels.iter().map(|l| l.name.clone()).collect::<Vec<_>>().join(", "),
        chrono::Utc::now().to_rfc3339(),
        issue.title.as_str(),
        issue.body.as_deref().unwrap_or(""),
    );

    for comment in &comments.items {
        if is_bot_user(comment.user.login.as_str(), comment.user.r#type.as_str()) {
            continue;
        }
        md.push_str(&format!(
            "---\n\n**Comment by {}** ({})\n\n{}\n\n",
            comment.user.login.as_str(),
            comment.created_at.to_string(),
            comment.body.as_deref().unwrap_or(""),
        ));
    }

    Ok(md)
}

#[tauri::command]
pub async fn fetch_issue(
    db: State<'_, Db>,
    project_id: String,
    repo_id: String,
    issue_number: u64,
) -> Result<RunRecord, String> {
    use sqlx::Row;

    let project_row = sqlx::query("SELECT path FROM projects WHERE id = ?")
        .bind(&project_id)
        .fetch_one(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    let project_path: String = project_row.get("path");

    let repo = load_repo_identity(db.inner(), &repo_id).await?;
    let repo_slug = repo.slug();

    // Branch by provider (FR-005/BR-001). Both branches namespace the task dir
    // by repo_slug (BR-008/AC-10) so distinct repos never collide.
    let md = match repo.provider.as_str() {
        "gitlab" => {
            let client = gitlab_client_for(db.inner(), &project_id, &repo).await?;
            client.build_issue_markdown(issue_number).await?
        }
        _ => {
            let owner = repo
                .github_owner
                .clone()
                .ok_or("Repo has no GitHub owner configured")?;
            let gh_repo = repo
                .github_repo
                .clone()
                .ok_or("Repo has no GitHub repo configured")?;
            let client = github::client_for_project(db.inner(), &project_id)
                .await
                .map_err(|e| e.to_string())?;
            build_issue_markdown(&client, &owner, &gh_repo, issue_number).await?
        }
    };

    let file_path = gitlab::TaskLocation {
        project_path: &project_path,
        repo_slug: &repo_slug,
        provider: &repo.provider,
    }
    .file("analyze_issue", issue_number);
    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&file_path, &md).map_err(|e| e.to_string())?;

    // The project's default engine, else the global one (UX-19).
    let engine = crate::commands::session_defaults::default_engine(db.inner(), &project_id).await;

    // Insert run record
    let run_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let file_path_str = file_path.to_string_lossy().to_string();
    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, input_path, output_path, created_at) VALUES (?, ?, ?, 'analyze_issue', ?, 'fetched', ?, ?, ?, ?)"
    )
    .bind(&run_id)
    .bind(&project_id)
    .bind(&repo_id)
    .bind(issue_number as i64)
    .bind(&engine)
    .bind(&file_path_str)
    .bind(&file_path_str)
    .bind(&now)
    .execute(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    Ok(RunRecord {
        id: run_id,
        project_id,
        repo_id: Some(repo_id),
        run_type: "analyze_issue".to_string(),
        ref_number: Some(issue_number as i64),
        status: "fetched".to_string(),
        engine,
        model: None,
        input_path: Some(file_path_str.clone()),
        output_path: Some(file_path_str),
        session_id: None,
        claude_account_id: None,
        codex_account_id: None,
        started_at: None,
        finished_at: None,
        created_at: now,
        last_activity_at: None,
        title: None,
        pinned: false,
        protected: false,
        role: None,
        conductor_run_id: None,
        style: None,
        effort: None,
        forked_from_run_id: None,
        end_reason: None,
        flag_id: None, worktree_path: None, archived_at: None, unread_at: None, mirrored: false, compare_group_id: None,
        snoozed_until: None,
    })
}

/// Query GitHub's GraphQL API for issues linked to a PR via the "Development"
/// section (`closingIssuesReferences`). This covers both keyword-based links
/// (Fixes/Closes/Resolves) and issues linked manually through the PR sidebar.
/// Returns the lowest-numbered linked issue, or `None` if there are none / the
/// query fails.
async fn detect_linked_issue(
    client: &octocrab::Octocrab,
    owner: &str,
    repo: &str,
    pr_number: u64,
) -> Option<u64> {
    let payload = serde_json::json!({
        "query": "query($owner:String!,$repo:String!,$number:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$number){closingIssuesReferences(first:10){nodes{number}}}}}",
        "variables": { "owner": owner, "repo": repo, "number": pr_number as i64 }
    });
    let resp: serde_json::Value = client.graphql(&payload).await.ok()?;
    let nodes = resp.pointer("/data/repository/pullRequest/closingIssuesReferences/nodes")?
        .as_array()?;
    nodes.iter()
        .filter_map(|n| n.get("number").and_then(|v| v.as_u64()))
        .min()
}

/// Fetch a PR (metadata, diffs, comments, reviews, inline comments) from GitHub
/// and render the task markdown. Also materializes the linked issue's own task
/// file so the `linked_issue_file` reference resolves. Shared by `fetch_pr`
/// (new run) and `refetch_run` (overwrite).
async fn build_pr_markdown(
    client: &octocrab::Octocrab,
    owner: &str,
    repo: &str,
    pr_number: u64,
    linked_issue: Option<u64>,
    allow_missing_issue: bool,
    loc: gitlab::TaskLocation<'_>,
) -> Result<String, String> {
    // Fetch PR
    let pr = client
        .pulls(owner, repo)
        .get(pr_number)
        .await
        .map_err(|e| e.to_string())?;

    // Resolve linked issue: explicit param > GitHub "Development" linkage (GraphQL).
    // When no issue can be resolved, block with NO_LINKED_ISSUE unless the caller
    // explicitly allows reviewing a PR without a linked issue.
    let linked_issue_number = match linked_issue {
        Some(n) => Some(n),
        None => match detect_linked_issue(client, owner, repo, pr_number).await {
            Some(n) => Some(n),
            None if allow_missing_issue => None,
            None => return Err("NO_LINKED_ISSUE".to_string()),
        },
    };

    // Grouping by issue now lives in the frontmatter instead of the folder
    // layout, so materialize the linked issue's own task file (once) and
    // reference it. Fail-soft: if the issue can't be fetched the reference is
    // simply omitted rather than left dangling.
    let linked_file = match linked_issue_number {
        Some(n) => {
            let path = loc.file("analyze_issue", n);
            if !path.exists() {
                if let Ok(issue_md) = build_issue_markdown(client, owner, repo, n).await {
                    if let Some(parent) = path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&path, issue_md);
                }
            }
            loc.linked_issue_reference(n)
        }
        None => None,
    };

    // Build markdown
    let mut md = format!(
        "---\npr: {}\nlinked_issue: {}\nlinked_issue_file: {}\ntitle: {}\nauthor: {}\nbase: {}\nhead: {}\nhead_sha: {}\ncreated: {}\nfetched_at: {}\nchanged_files: {}\n---\n\n# {}\n\n{}\n\n",
        pr_number,
        linked_issue_number.map(|n| n.to_string()).unwrap_or_else(|| "none".to_string()),
        linked_file.as_deref().unwrap_or("none"),
        pr.title.as_deref().unwrap_or(""),
        pr.user.as_ref().map(|u| u.login.as_str()).unwrap_or("unknown"),
        pr.base.ref_field,
        pr.head.ref_field,
        pr.head.sha,
        pr.created_at.map(|d| d.to_string()).unwrap_or_default(),
        chrono::Utc::now().to_rfc3339(),
        github_pr_files::changed_files_value(pr.changed_files),
        pr.title.as_deref().unwrap_or(""),
        pr.body.as_deref().unwrap_or(""),
    );

    // Fetch files changed — every page (GitHub caps at 3000); gaps are flagged in the output.
    let (files, files_error) = github_pr_files::fetch_pr_files(client, owner, repo, pr_number).await;
    md.push_str(&github_pr_files::render_files_sections(&files, pr.changed_files, files_error.as_deref()));

    // Fetch issue (general / conversation) comments — paginated.
    match client
        .issues(owner, repo)
        .list_comments(pr_number)
        .per_page(100)
        .send()
        .await
    {
        Ok(first_page) => {
            let all = match client.all_pages(first_page).await {
                Ok(items) => items,
                Err(_) => Vec::new(),
            };
            let human_comments: Vec<_> = all
                .iter()
                .filter(|c| !is_bot_user(c.user.login.as_str(), c.user.r#type.as_str()))
                .collect();
            if !human_comments.is_empty() {
                md.push_str("## Comments\n\n");
                for comment in human_comments {
                    md.push_str(&format!(
                        "**{}** ({}): {}\n\n",
                        comment.user.login.as_str(),
                        comment.created_at.to_string(),
                        comment.body.as_deref().unwrap_or(""),
                    ));
                }
            }
        }
        Err(_) => {}
    }

    // Fetch PR reviews (the "pullrequestreview-*" entries: summary body +
    // APPROVE / REQUEST_CHANGES state) — paginated.
    if let Ok(first_page) = client.pulls(owner, repo).list_reviews(pr_number).per_page(100).send().await {
        let reviews = client.all_pages(first_page).await.unwrap_or_default();
        let mut rendered = String::new();
        for review in &reviews {
            // user is Option<Author>; skip bots and accounts we can't resolve.
            let Some(user) = review.user.as_ref() else { continue };
            if is_bot_user(user.login.as_str(), user.r#type.as_str()) {
                continue;
            }
            let body = review.body.as_deref().unwrap_or("").trim();
            let is_decision = matches!(
                review.state,
                Some(octocrab::models::pulls::ReviewState::Approved)
                    | Some(octocrab::models::pulls::ReviewState::ChangesRequested)
                    | Some(octocrab::models::pulls::ReviewState::Dismissed)
            );
            // Skip empty "commented"/"pending" reviews — those are just
            // containers for inline comments, which we render separately below.
            if body.is_empty() && !is_decision {
                continue;
            }
            let when = review
                .submitted_at
                .map(|d| d.to_string())
                .unwrap_or_default();
            rendered.push_str(&format!(
                "**{}** {} ({})\n\n",
                user.login.as_str(),
                review_state_label(review.state),
                when,
            ));
            if !body.is_empty() {
                rendered.push_str(body);
                rendered.push_str("\n\n");
            }
        }
        if !rendered.is_empty() {
            md.push_str("## Reviews\n\n");
            md.push_str(&rendered);
        }
    }

    // Fetch inline review comments (comments anchored to specific lines of the
    // diff) — paginated.
    if let Ok(first_page) = client.pulls(owner, repo).list_comments(Some(pr_number)).per_page(100).send().await {
        let comments = client.all_pages(first_page).await.unwrap_or_default();
        let mut rendered = String::new();
        for comment in &comments {
            let login = comment.user.as_ref().map(|u| u.login.as_str()).unwrap_or("unknown");
            let user_type = comment.user.as_ref().map(|u| u.r#type.as_str()).unwrap_or("");
            if is_bot_user(login, user_type) {
                continue;
            }
            let line = comment.line.or(comment.original_line);
            let location = match line {
                Some(n) => format!("`{}:{}`", comment.path, n),
                None => format!("`{}`", comment.path),
            };
            rendered.push_str(&format!(
                "**{}** on {} ({}):\n\n{}\n\n",
                login,
                location,
                comment.created_at.to_string(),
                comment.body.trim(),
            ));
        }
        if !rendered.is_empty() {
            md.push_str("## Inline Review Comments\n\n");
            md.push_str(&rendered);
        }
    }

    Ok(md)
}

#[tauri::command]
pub async fn fetch_pr(
    db: State<'_, Db>,
    project_id: String,
    repo_id: String,
    pr_number: u64,
    linked_issue: Option<u64>,
    allow_missing_issue: Option<bool>,
    title: Option<String>,
    github_account_id: Option<String>,
) -> Result<RunRecord, String> {
    use sqlx::Row;

    // Optional GitHub account to pin this review run to (the PR inbox passes the
    // account that was asked to review). Must be a configured account; blank =
    // no pin, so the run resolves the project's default account.
    let github_account_id = github_account_id
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    if let Some(account_id) = &github_account_id {
        let exists = sqlx::query("SELECT 1 FROM github_accounts WHERE id = ?")
            .bind(account_id)
            .fetch_optional(db.inner())
            .await
            .map_err(|e| e.to_string())?;
        if exists.is_none() {
            return Err("GitHub account not found".to_string());
        }
    }

    let project_row = sqlx::query("SELECT path FROM projects WHERE id = ?")
        .bind(&project_id)
        .fetch_one(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    let project_path: String = project_row.get("path");

    let repo = load_repo_identity(db.inner(), &repo_id).await?;
    let repo_slug = repo.slug();

    let allow_missing_issue = allow_missing_issue.unwrap_or(false);
    // Optional initial title (e.g. the PR inbox labels a review with its author);
    // blank means "no title", letting the UI fall back to "PR #N".
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

    let loc = gitlab::TaskLocation {
        project_path: &project_path,
        repo_slug: &repo_slug,
        provider: &repo.provider,
    };

    // Branch by provider (FR-005/BR-001).
    let md = match repo.provider.as_str() {
        "gitlab" => {
            let client = gitlab_client_for(db.inner(), &project_id, &repo).await?;
            client
                .build_mr_markdown(pr_number, linked_issue, allow_missing_issue, loc)
                .await?
        }
        _ => {
            let owner = repo
                .github_owner
                .clone()
                .ok_or("Repo has no GitHub owner configured")?;
            let gh_repo = repo
                .github_repo
                .clone()
                .ok_or("Repo has no GitHub repo configured")?;
            let client = match &github_account_id {
                Some(account_id) => github::client_for_account(account_id),
                None => github::client_for_project(db.inner(), &project_id).await,
            }
            .map_err(|e| e.to_string())?;
            build_pr_markdown(
                &client,
                &owner,
                &gh_repo,
                pr_number,
                linked_issue,
                allow_missing_issue,
                loc,
            )
            .await?
        }
    };

    let file_path = loc.file("review_pr", pr_number);
    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&file_path, &md).map_err(|e| e.to_string())?;

    let engine = crate::commands::session_defaults::default_engine(db.inner(), &project_id).await;

    let run_id = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let file_path_str = file_path.to_string_lossy().to_string();
    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, input_path, output_path, created_at, title, github_account_id) VALUES (?, ?, ?, 'review_pr', ?, 'fetched', ?, ?, ?, ?, ?, ?)"
    )
    .bind(&run_id)
    .bind(&project_id)
    .bind(&repo_id)
    .bind(pr_number as i64)
    .bind(&engine)
    .bind(&file_path_str)
    .bind(&file_path_str)
    .bind(&now)
    .bind(&title)
    .bind(&github_account_id)
    .execute(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    Ok(RunRecord {
        id: run_id,
        project_id,
        repo_id: Some(repo_id),
        run_type: "review_pr".to_string(),
        ref_number: Some(pr_number as i64),
        status: "fetched".to_string(),
        engine,
        model: None,
        input_path: Some(file_path_str.clone()),
        output_path: Some(file_path_str),
        session_id: None,
        claude_account_id: None,
        codex_account_id: None,
        started_at: None,
        finished_at: None,
        created_at: now,
        last_activity_at: None,
        title,
        pinned: false,
        protected: false,
        role: None,
        conductor_run_id: None,
        style: None,
        effort: None,
        forked_from_run_id: None,
        end_reason: None,
        flag_id: None, worktree_path: None, archived_at: None, unread_at: None, mirrored: false, compare_group_id: None,
        snoozed_until: None,
    })
}

/// Re-fetch fresh PR/issue content from GitHub for an EXISTING run and overwrite
/// its input markdown file in place. The run record, its AI output, and session
/// are left untouched — so the user keeps the existing result and can continue
/// working with the refreshed context. Returns the run record, whose
/// `input_path` may have moved if the run still used the pre-canonical layout.
#[tauri::command]
pub async fn refetch_run(db: State<'_, Db>, run_id: String) -> Result<RunRecord, String> {
    use sqlx::Row;

    let row = sqlx::query(
        "SELECT id, project_id, repo_id, type, ref_number, status, engine, model, input_path, output_path, session_id, claude_account_id, codex_account_id, started_at, finished_at, created_at, last_activity_at, title, pinned, protected, archived_at FROM runs WHERE id = ?",
    )
    .bind(&run_id)
    .fetch_one(db.inner())
    .await
    .map_err(|e| e.to_string())?;

    let project_id: String = row.get("project_id");
    let repo_id: Option<String> = row.get("repo_id");
    let run_type: String = row.get("type");
    let ref_number: Option<i64> = row.get("ref_number");
    let input_path: Option<String> = row.get("input_path");

    let repo_id_val = repo_id.clone().ok_or("Run has no repository configured")?;
    let ref_num = ref_number.ok_or("Run has no issue/PR number")? as u64;
    let input_path_val = input_path.clone().ok_or("Run has no input file to refresh")?;

    if !matches!(run_type.as_str(), "analyze_issue" | "review_pr") {
        return Err(format!("Cannot re-fetch a run of type '{}'", run_type));
    }

    let project_row = sqlx::query("SELECT path FROM projects WHERE id = ?")
        .bind(&project_id)
        .fetch_one(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    let project_path: String = project_row.get("path");

    let repo = load_repo_identity(db.inner(), &repo_id_val).await?;
    let repo_slug = repo.slug();

    // Lazy migration off the old `issue-<linked>/pr-<n>.md` layout: move the file
    // to its canonical identity-derived path and repoint every run that referenced
    // it. Runs that are never re-fetched simply stay where they are.
    let loc = gitlab::TaskLocation {
        project_path: &project_path,
        repo_slug: &repo_slug,
        provider: &repo.provider,
    };
    let canonical = loc.file(&run_type, ref_num);
    let canonical_str = canonical.to_string_lossy().to_string();
    if Path::new(&input_path_val) != canonical.as_path() {
        if let Some(parent) = canonical.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let _ = fs::rename(&input_path_val, &canonical);
        let _ = sqlx::query("UPDATE runs SET input_path = ? WHERE input_path = ?")
            .bind(&canonical_str)
            .bind(&input_path_val)
            .execute(db.inner())
            .await;
        // Only 'fetched' runs still point output_path at the markdown; once a run
        // has executed it points at its log, which must not be rewritten.
        let _ = sqlx::query("UPDATE runs SET output_path = ? WHERE output_path = ?")
            .bind(&canonical_str)
            .bind(&input_path_val)
            .execute(db.inner())
            .await;
        // The old `issue-<n>/` folder may now be empty; drop it if so.
        if let Some(parent) = Path::new(&input_path_val).parent() {
            let _ = fs::remove_dir(parent);
        }
    }

    // Reuse the linked issue from the existing frontmatter so the refresh never
    // re-derives the linkage or hits NO_LINKED_ISSUE.
    let existing = fs::read_to_string(&canonical).unwrap_or_default();
    let linked = parse_frontmatter_u64(&existing, "linked_issue");

    // Provider derived from the run's repo (BR-007). Refetch overwrites the
    // canonical file in place; run record/output/session stay untouched.
    let md = match repo.provider.as_str() {
        "gitlab" => {
            let client = gitlab_client_for(db.inner(), &project_id, &repo).await?;
            match run_type.as_str() {
                "analyze_issue" => client.build_issue_markdown(ref_num).await?,
                _ => client.build_mr_markdown(ref_num, linked, true, loc).await?,
            }
        }
        _ => {
            let owner = repo
                .github_owner
                .clone()
                .ok_or("Repo has no GitHub owner configured")?;
            let gh_repo = repo
                .github_repo
                .clone()
                .ok_or("Repo has no GitHub repo configured")?;
            let client = github::client_for_project(db.inner(), &project_id)
                .await
                .map_err(|e| e.to_string())?;
            match run_type.as_str() {
                "analyze_issue" => build_issue_markdown(&client, &owner, &gh_repo, ref_num).await?,
                _ => {
                    build_pr_markdown(&client, &owner, &gh_repo, ref_num, linked, true, loc).await?
                }
            }
        }
    };

    fs::write(&canonical, &md).map_err(|e| e.to_string())?;

    // `output_path` still points at the markdown only while the run is 'fetched';
    // after a run it points at the log, which the migration above left alone.
    let stored_output: Option<String> = row.get("output_path");
    let output_path = match stored_output {
        Some(p) if p == input_path_val => Some(canonical_str.clone()),
        other => other,
    };

    Ok(RunRecord {
        id: row.get("id"),
        project_id,
        repo_id,
        run_type,
        ref_number,
        status: row.get("status"),
        engine: row.get("engine"),
        model: row.get("model"),
        input_path: Some(canonical_str),
        output_path,
        session_id: row.get("session_id"),
        claude_account_id: row.get("claude_account_id"),
        codex_account_id: row.get("codex_account_id"),
        started_at: row.get("started_at"),
        finished_at: row.get("finished_at"),
        created_at: row.get("created_at"),
        last_activity_at: row.get("last_activity_at"),
        title: row.get("title"),
        pinned: row.get::<i64, _>("pinned") != 0,
        protected: row.get::<i64, _>("protected") != 0,
        role: None,
        conductor_run_id: None,
        style: None,
        effort: None,
        forked_from_run_id: None,
        end_reason: None,
        flag_id: None, worktree_path: None, archived_at: row.get("archived_at"), unread_at: None, mirrored: false, compare_group_id: None,
        snoozed_until: None,
    })
}

/// Parse a numeric `key: value` field from a leading YAML-ish frontmatter block.
fn parse_frontmatter_u64(content: &str, key: &str) -> Option<u64> {
    let prefix = format!("{}:", key);
    content
        .lines()
        .find_map(|line| line.trim().strip_prefix(&prefix))
        .and_then(|v| v.trim().parse::<u64>().ok())
}

#[tauri::command]
pub async fn list_runs(
    db: State<'_, Db>,
    project_id: String,
) -> Result<Vec<RunRecord>, String> {
    list_runs_inner(db.inner(), &project_id).await
}

/// The History list of a project: runs in the trash are left out.
pub(crate) async fn list_runs_inner(db: &Db, project_id: &str) -> Result<Vec<RunRecord>, String> {
    use sqlx::Row;
    // Ordered by last activity, not creation: a session resumed today belongs at
    // the top even if its row is months old. The COALESCE is also what the row
    // reports as `last_activity_at`, so the list and the timestamp the UI prints
    // can never disagree. No row cap: the list pages itself (UX-62), and a cap
    // would hide a project's oldest sessions without a word.
    let rows = sqlx::query(
        "SELECT id, project_id, repo_id, type, ref_number, status, engine, model, input_path, output_path, session_id, claude_account_id, codex_account_id, started_at, finished_at, created_at, title, pinned, protected, role, conductor_run_id, style, effort, forked_from_run_id, end_reason, flag_id, worktree_path, archived_at, unread_at, mirrored, compare_group_id,
                snoozed_until,
                COALESCE(last_activity_at, finished_at, started_at, created_at) AS last_activity_at
         FROM runs WHERE project_id = ? AND deleted_at IS NULL AND side_of_run_id IS NULL
         ORDER BY pinned DESC, COALESCE(last_activity_at, finished_at, started_at, created_at) DESC"
    )
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(rows.iter().map(|row| RunRecord {
        id: row.get("id"),
        project_id: row.get("project_id"),
        repo_id: row.get("repo_id"),
        run_type: row.get("type"),
        ref_number: row.get("ref_number"),
        status: row.get("status"),
        engine: row.get("engine"),
        model: row.get("model"),
        input_path: row.get("input_path"),
        output_path: row.get("output_path"),
        session_id: row.get("session_id"),
        claude_account_id: row.get("claude_account_id"),
        codex_account_id: row.get("codex_account_id"),
        started_at: row.get("started_at"),
        finished_at: row.get("finished_at"),
        created_at: row.get("created_at"),
        last_activity_at: row.get("last_activity_at"),
        title: row.get("title"),
        pinned: row.get::<i64, _>("pinned") != 0,
        protected: row.get::<i64, _>("protected") != 0,
        role: row.get("role"),
        conductor_run_id: row.get("conductor_run_id"),
        style: row.get("style"),
        effort: row.get("effort"),
        forked_from_run_id: row.get("forked_from_run_id"),
        end_reason: row.get("end_reason"),
        flag_id: row.get("flag_id"),
        worktree_path: row.get("worktree_path"),
        archived_at: row.get("archived_at"),
        unread_at: row.get("unread_at"),
        snoozed_until: row.get("snoozed_until"),
        mirrored: row.get::<i64, _>("mirrored") != 0,
        compare_group_id: row.get("compare_group_id"),
    }).collect())
}

#[cfg(test)]
mod tests {
    /// The composer's style / effort chips (UX-26, UX-19) read what a run last ran with from History.
    #[tokio::test]
    async fn list_runs_reports_each_run_style() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
            "INSERT INTO runs (id, project_id, type, created_at, style, effort) VALUES \
             ('r1', 'p1', 'session', '2026-01-01', 'concise', 'high'), ('r2', 'p1', 'session', '2026-01-02', NULL, NULL)",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        let runs = super::list_runs_inner(&db, "p1").await.unwrap();
        let got: Vec<(&str, Option<&str>, Option<&str>)> =
            runs.iter().map(|r| (r.id.as_str(), r.style.as_deref(), r.effort.as_deref())).collect();
        assert_eq!(got, [("r2", None, None), ("r1", Some("concise"), Some("high"))]);
    }

    /// History lists every session of a project, however many (it used to stop at 500).
    #[tokio::test]
    async fn list_runs_has_no_row_cap() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')")
            .execute(&db)
            .await
            .unwrap();
        for i in 0..520 {
            sqlx::query("INSERT INTO runs (id, project_id, type, created_at) VALUES (?, 'p1', 'session', ?)")
                .bind(format!("r{i}"))
                .bind(format!("2026-01-01T00:{:02}:{:02}", i / 60, i % 60))
                .execute(&db)
                .await
                .unwrap();
        }
        let runs = super::list_runs_inner(&db, "p1").await.unwrap();
        assert_eq!(runs.len(), 520);
        assert_eq!(runs[0].id, "r519");
    }
}
