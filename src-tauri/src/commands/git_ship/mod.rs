//! The commit dialog (TU-05): commit the session's changes, push them with the
//! account the dialog shows, and open a GitHub PR, with an AI-drafted message.
//!
//! Every command takes only the run: its folder comes from the database
//! (`git_diff::git_dir`), so the window cannot point git elsewhere, and the
//! files it may stage are re-read here (a path not in the current change list
//! never reaches git). The commit is plain `git commit` (hooks and signing
//! apply); the push token never leaves the app (`push`, `proxy::app_push`);
//! the message and PR text pass DV-44's AI-trace check, always (`ai_trace`).
//! Desktop only: none of these is on the remote controller's allow-list.

mod ai_trace;
mod checks;
mod commit;
mod pr;
mod push;
pub(crate) mod remote;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::commands::git_diff::{blocking, blocking_for, git_dir};
use crate::db::Db;
use crate::gitx::{self, ChangedFile, DiffOpts};
use crate::runs::broker::proxy::app_push::{AppPushGrant, AppPushes};
use crate::runs::broker::proxy::ProxyHandle;
use crate::runs::broker::token::{self, GitAccount};
use crate::runs::commit_message::{self, CommitMessageState};
use commit::CommitResult;
use pr::{PrDraft, PrResult};
use push::PushResult;
use remote::{Provider, Transport};

/// A commit runs the user's hooks and may wait on signing.
const COMMIT_TIMEOUT: Duration = Duration::from_secs(300);
const PUSH_TIMEOUT: Duration = Duration::from_secs(300);
/// The push credential outlives the push's own deadline only by this slack.
const APP_PUSH_TTL: Duration = Duration::from_secs(330);
const BRANCH_TIMEOUT: Duration = Duration::from_secs(60);
/// The bound blocking git job gets past its own deadline before it is given up.
const SLACK: Duration = Duration::from_secs(10);
/// Recent commits the PR draft reads when the branch has no merge-base.
const PR_LOG_FALLBACK: &str = "20";
/// Bytes of `git log` read for a PR draft (the prompt caps it again).
const PR_LOG_BYTES: usize = 32 * 1024;

/// One dialog job per folder: a double click must not commit or push twice.
#[derive(Default)]
pub struct GitShipState {
    busy: Arc<Mutex<HashSet<PathBuf>>>,
}

struct Busy {
    set: Arc<Mutex<HashSet<PathBuf>>>,
    dir: PathBuf,
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Ok(mut s) = self.set.lock() {
            s.remove(&self.dir);
        }
    }
}

impl GitShipState {
    fn claim(&self, dir: &Path) -> Result<Busy, String> {
        let mut s = self.busy.lock().map_err(|_| "busy state poisoned".to_string())?;
        if !s.insert(dir.to_path_buf()) {
            return Err("Another commit or push is still running for this folder.".into());
        }
        Ok(Busy { set: self.busy.clone(), dir: dir.to_path_buf() })
    }
}

#[derive(Serialize, Debug)]
pub struct RemoteInfo {
    name: String,
    /// Without user or password.
    url: String,
    /// Bare host name (accounts of that host apply).
    host: String,
    provider: Provider,
    transport: Transport,
    pr_supported: bool,
}

#[derive(Serialize, Debug)]
pub struct AccountOption {
    id: String,
    label: String,
    provider: &'static str,
    host: String,
    is_default: bool,
    has_token: bool,
}

#[derive(Serialize, Debug)]
pub struct ShipInfo {
    top: String,
    branch: Option<String>,
    default_branch: Option<String>,
    is_default_branch: bool,
    upstream: Option<String>,
    files: Vec<ChangedFile>,
    remotes: Vec<RemoteInfo>,
    selected_remote: Option<String>,
    accounts: Vec<AccountOption>,
}

/// The run's git folder and project.
async fn run_ctx(db: &Db, run_id: &str) -> Result<(PathBuf, String), String> {
    let dir = git_dir(db, run_id).await?;
    let project: Option<Option<String>> = sqlx::query_scalar("SELECT project_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let project = project.flatten().ok_or_else(|| "Session not found".to_string())?;
    Ok((dir, project))
}

fn top_of(dir: &Path) -> Result<PathBuf, String> {
    gitx::repo_top(dir)?.ok_or_else(|| "This folder is not in a git repository.".to_string())
}

/// The commit base: `HEAD`, or the empty tree before the first commit.
fn base_of(top: &Path) -> Result<String, String> {
    match gitx::head(top)? {
        Some(h) => Ok(h),
        None => gitx::empty_tree(top),
    }
}

/// What is not committed (untracked included), staged into a scratch copy of
/// the index; `specs` limits the patch.
fn work_diff(top: &Path, specs: &[String]) -> Result<gitx::Diff, String> {
    let base = base_of(top)?;
    let index = gitx::ScratchIndex::new(top)?;
    index.stage_all(top)?;
    let mut range: Vec<&str> = vec!["--cached", base.as_str()];
    if !specs.is_empty() {
        range.push("--");
        range.extend(specs.iter().map(String::as_str));
    }
    gitx::diff(top, Some(index.path()), &range, DiffOpts { renames: true })
}

/// `origin/main` → `main`, the branch `default_base` names.
fn default_branch(top: &Path) -> Result<Option<String>, String> {
    Ok(gitx::default_base(top)?.map(|b| pr::base_name(&b, "origin")))
}

fn upstream_of(top: &Path) -> Option<String> {
    let out = gitx::run(top, None, ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).ok()?;
    Some(out.trim().to_string()).filter(|s| !s.is_empty())
}

pub(crate) fn remote_names(top: &Path) -> Result<Vec<String>, String> {
    Ok(gitx::run(top, None, ["remote"])?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// The one push URL of `name` (git's rewrites applied). Several push URLs
/// would push to all of them: refused.
pub(crate) fn push_url(top: &Path, name: &str) -> Result<String, String> {
    if name.is_empty() || name.starts_with('-') {
        return Err(format!("Not a remote: {name}"));
    }
    let out = gitx::run(top, None, ["remote", "get-url", "--push", "--all", name])?;
    let urls: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match urls.as_slice() {
        [one] => Ok(one.to_string()),
        [] => Err(format!("Remote {name} has no URL.")),
        _ => Err(format!("Remote {name} pushes to several URLs; push it from a terminal.")),
    }
}

/// Bare hosts of the project's GitLab accounts.
fn gitlab_hosts(accounts: &[GitAccount]) -> Vec<String> {
    accounts.iter().filter(|a| a.provider == "gitlab").map(|a| remote::bare_host(&a.host)).collect()
}

/// The project's enabled GitHub and GitLab accounts.
async fn project_accounts(db: &Db, project: &str) -> Result<Vec<GitAccount>, String> {
    let mut all = token::github_accounts_for(db, project, None).await?;
    all.extend(token::gitlab_accounts_for(db, project).await?);
    Ok(all)
}

fn has_token(a: &GitAccount) -> bool {
    if a.provider == "github" {
        crate::secrets::has_account_pat(&a.id)
    } else {
        crate::secrets::has_gitlab_account_pat(&a.id)
    }
}

/// The account the dialog showed, re-checked: enabled for the project, of the
/// remote's provider, with a stored token. Never another account.
async fn chosen_account(db: &Db, project: &str, provider: Provider, account_id: &str) -> Result<GitAccount, String> {
    chosen_account_with(db, project, provider, account_id, has_token).await
}

/// [`chosen_account`] with the token lookup passed in (tests).
async fn chosen_account_with(
    db: &Db,
    project: &str,
    provider: Provider,
    account_id: &str,
    has_token: impl Fn(&GitAccount) -> bool,
) -> Result<GitAccount, String> {
    checks::pick_chosen(project_accounts(db, project).await?, provider, account_id, has_token)
}

struct GitPart {
    top: PathBuf,
    branch: Option<String>,
    default_branch: Option<String>,
    upstream: Option<String>,
    files: Vec<ChangedFile>,
    remotes: Vec<(String, String)>,
    selected: Option<String>,
}

fn git_part(dir: &Path) -> Result<Option<GitPart>, String> {
    let Some(top) = gitx::repo_top(dir)? else { return Ok(None) };
    let branch = gitx::current_branch(&top)?;
    let mut remotes = Vec::new();
    for name in remote_names(&top)? {
        // A remote whose URL cannot be read is left out of the list.
        if let Ok(url) = push_url(&top, &name) {
            remotes.push((name, url));
        }
    }
    let tracked = branch.as_ref().and_then(|b| {
        let key = format!("branch.{b}.remote");
        gitx::run(&top, None, ["config", "--get", key.as_str()]).ok()
    });
    let tracked = tracked.map(|r| r.trim().to_string());
    let selected = tracked
        .filter(|r| remotes.iter().any(|(n, _)| n == r))
        .or_else(|| remotes.iter().find(|(n, _)| n == "origin").map(|(n, _)| n.clone()))
        .or_else(|| remotes.first().map(|(n, _)| n.clone()));
    Ok(Some(GitPart {
        default_branch: default_branch(&top)?,
        upstream: upstream_of(&top),
        files: work_diff(&top, &[])?.files,
        top,
        branch,
        remotes,
        selected,
    }))
}

fn remote_info(name: String, url: &str, gitlab: &[String]) -> RemoteInfo {
    let r = remote::parse_remote(url);
    let provider = if r.transport == Transport::Other { Provider::Other } else { remote::provider(&r.host, gitlab) };
    let pr_supported = provider == Provider::Github && !r.owner.is_empty() && !r.repo.is_empty();
    RemoteInfo { name, url: remote::display_url(url), host: r.host, provider, transport: r.transport, pr_supported }
}

/// What the dialog shows; `None` when the run's folder is not in a git work
/// tree (the dialog is then not offered).
#[tauri::command]
pub async fn git_ship_info(db: State<'_, Db>, run_id: String) -> Result<Option<ShipInfo>, String> {
    let (dir, project) = run_ctx(db.inner(), &run_id).await?;
    let Some(g) = blocking(move || git_part(&dir)).await? else { return Ok(None) };
    let accounts = project_accounts(db.inner(), &project).await?;
    let gitlab = gitlab_hosts(&accounts);
    let defaults: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT github_account_id, gitlab_account_id FROM projects WHERE id = ?")
            .bind(&project)
            .fetch_optional(db.inner())
            .await
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
    let options = accounts
        .iter()
        .map(|a| {
            let default = if a.provider == "github" { &defaults.0 } else { &defaults.1 };
            AccountOption {
                id: a.id.clone(),
                label: a.display(),
                provider: a.provider,
                host: remote::bare_host(&a.host),
                is_default: default.as_deref() == Some(a.id.as_str()),
                has_token: has_token(a),
            }
        })
        .collect();
    let is_default_branch = g.branch.is_some() && g.branch == g.default_branch;
    Ok(Some(ShipInfo {
        top: g.top.to_string_lossy().into_owned(),
        is_default_branch,
        branch: g.branch,
        default_branch: g.default_branch,
        upstream: g.upstream,
        files: g.files,
        remotes: g.remotes.into_iter().map(|(n, u)| remote_info(n, &u, &gitlab)).collect(),
        selected_remote: g.selected,
        accounts: options,
    }))
}

/// A draft commit message for the checked files, in the style of the recent
/// subjects, without AI-trace lines. `Err` when the side task fails or times
/// out: the field stays as it is.
#[tauri::command]
pub async fn git_ship_draft_message(
    app: AppHandle,
    db: State<'_, Db>,
    drafts: State<'_, CommitMessageState>,
    run_id: String,
    paths: Vec<String>,
) -> Result<String, String> {
    let (dir, _) = run_ctx(db.inner(), &run_id).await?;
    let (subjects, patch, truncated) = blocking(move || {
        let top = top_of(&dir)?;
        let files = work_diff(&top, &[])?.files;
        let specs = commit::draft_specs(&files, &paths).ok_or("No file is selected.")?;
        let diff = work_diff(&top, &specs)?;
        let subjects: Vec<String> = gitx::log(&top, commit_message::SUBJECTS)?.into_iter().map(|c| c.subject).collect();
        Ok((subjects, diff.patch, diff.truncated))
    })
    .await?;
    let prompt = commit_message::commit_prompt(&subjects, &patch, truncated);
    let answer = commit_message::ask(&app, db.inner(), drafts.inner(), prompt).await?;
    let message = commit_message::clean_message(&answer).ok_or("The AI engine gave no message.")?;
    let stripped = ai_trace::strip(&app, db.inner(), &message).await?;
    if stripped.subject_trace.is_some() {
        return Err("The drafted subject is an AI trace; write the message yourself.".into());
    }
    Ok(stripped.text.trim().to_string())
}

/// Stage exactly the checked files and commit them with `message`.
#[tauri::command]
pub async fn git_ship_commit(
    app: AppHandle,
    db: State<'_, Db>,
    ship: State<'_, GitShipState>,
    run_id: String,
    paths: Vec<String>,
    message: String,
) -> Result<CommitResult, String> {
    if message.trim().is_empty() {
        return Err("Write a commit message first.".into());
    }
    let hits = ai_trace::find(&app, db.inner(), &[("message", message.as_str())]).await?;
    if !hits.is_empty() {
        return Ok(CommitResult::AiTrace { hits });
    }
    let (dir, _) = run_ctx(db.inner(), &run_id).await?;
    let _busy = ship.claim(&dir)?;
    blocking_for(COMMIT_TIMEOUT + SLACK, move || {
        let deadline = Instant::now() + COMMIT_TIMEOUT;
        let top = top_of(&dir)?;
        let files = work_diff(&top, &[])?.files;
        commit::commit(&top, &files, &paths, &message, deadline)
    })
    .await
}

/// Create branch `name` from `HEAD` and switch to it (the default-branch warning).
#[tauri::command]
pub async fn git_ship_create_branch(db: State<'_, Db>, ship: State<'_, GitShipState>, run_id: String, name: String) -> Result<(), String> {
    let (dir, _) = run_ctx(db.inner(), &run_id).await?;
    let _busy = ship.claim(&dir)?;
    blocking_for(BRANCH_TIMEOUT + SLACK, move || push::create_branch(&top_of(&dir)?, name.trim(), BRANCH_TIMEOUT)).await
}

struct PushTarget {
    top: PathBuf,
    branch: String,
    url: String,
    has_upstream: bool,
    is_default: bool,
}

fn push_target(dir: &Path, remote: &str) -> Result<PushTarget, String> {
    let top = top_of(dir)?;
    let branch = gitx::current_branch(&top)?.ok_or("No branch is checked out (detached HEAD): create a branch first.")?;
    if !remote_names(&top)?.iter().any(|n| n == remote) {
        return Err(format!("Not a remote: {remote}"));
    }
    let url = push_url(&top, remote)?;
    let is_default = default_branch(&top)?.as_deref() == Some(branch.as_str());
    Ok(PushTarget { has_upstream: upstream_of(&top).is_some(), top, branch, url, is_default })
}

/// Push the current branch to `remote` as the chosen account (HTTPS) or with
/// the user's SSH agent. Refused before any network call when the account,
/// its token or the host does not fit.
#[tauri::command]
pub async fn git_ship_push(
    app: AppHandle,
    db: State<'_, Db>,
    ship: State<'_, GitShipState>,
    run_id: String,
    remote: String,
    account_id: Option<String>,
    allow_default_branch: bool,
) -> Result<PushResult, String> {
    let (dir, project) = run_ctx(db.inner(), &run_id).await?;
    let _busy = ship.claim(&dir)?;
    let name = remote.clone();
    let t = blocking(move || push_target(&dir, &name)).await?;
    if t.is_default && !allow_default_branch {
        return Err(format!("{} is the default branch: confirm the push or create a branch.", t.branch));
    }
    let args = push::push_args(&remote, &t.branch, !t.has_upstream)?;
    let parsed = remote::parse_remote(&t.url);
    // The grant lives until the push returns: dropping it revokes the credential.
    let (env, _grant) = match parsed.transport {
        Transport::Https => {
            let accounts = project_accounts(db.inner(), &project).await?;
            let provider = remote::provider(&parsed.host, &gitlab_hosts(&accounts));
            checks::https_preflight(&parsed, provider)?;
            let acct = checks::pick_chosen(accounts, provider, account_id.as_deref().unwrap_or_default(), has_token)?;
            checks::account_preflight(&parsed, &acct)?;
            let proxy_url = app.try_state::<ProxyHandle>().map(|h| h.base_url()).ok_or("The git proxy is not running.")?;
            let helper = crate::commands::runs::resolve_shim_dir(&app)?.join("git-credential-puppeteer");
            let pushes = app.try_state::<AppPushes>().ok_or("The git proxy is not running.")?;
            let (guard, credential) = pushes.register(AppPushGrant {
                session_run_id: run_id.clone(),
                project_id: project.clone(),
                account_id: acct.id.clone(),
                refs: [format!("refs/heads/{}", t.branch)].into_iter().collect(),
                ttl: APP_PUSH_TTL,
            });
            let (upper, lower) = (std::env::var("NO_PROXY").ok(), std::env::var("no_proxy").ok());
            let env = push::push_env(&push::ProxyPush {
                helper: &helper,
                proxy_url: &proxy_url,
                credential: &credential,
                account: &acct,
                base: crate::commands::runs::start_wiring::inherited_git_config_count(|n| std::env::var_os(n)),
                no_proxy: (upper.as_deref(), lower.as_deref()),
                path: crate::runs::sidecar::augmented_path(),
                windows: cfg!(windows),
            });
            (env, Some(guard))
        }
        Transport::Ssh => (Vec::new(), None),
        Transport::Other => return Err("Pushing supports HTTPS and SSH remotes only.".into()),
    };
    let (top, branch) = (t.top, t.branch);
    blocking_for(PUSH_TIMEOUT + SLACK, move || push::push(&top, args, &env, PUSH_TIMEOUT, &remote, &branch)).await
}

/// The GitHub `owner/repo` of `remote`, or why no PR can be made there.
fn github_repo(top: &Path, remote: &str) -> Result<remote::Remote, String> {
    let r = remote::parse_remote(&push_url(top, remote)?);
    let github = r.transport != Transport::Other && remote::provider(&r.host, &[]) == Provider::Github;
    if !github || r.owner.is_empty() || r.repo.is_empty() {
        return Err("PR creation is supported for GitHub remotes only.".into());
    }
    Ok(r)
}

/// The commit messages the branch adds over the base (the last few when
/// there is no common commit).
fn branch_log(top: &Path, remote: &str, base: &str) -> Result<String, String> {
    let head = gitx::head(top)?.ok_or("This repository has no commit yet.")?;
    let base_sha =
        gitx::resolve_commit(top, &format!("{remote}/{base}")).or_else(|_| gitx::resolve_commit(top, base)).ok();
    let merge_base = base_sha.and_then(|b| gitx::run(top, None, ["merge-base", b.as_str(), head.as_str()]).ok());
    let range: Vec<String> = match merge_base.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
        Some(m) => vec![format!("{m}..{head}")],
        None => vec!["-n".into(), PR_LOG_FALLBACK.into(), head],
    };
    let mut args: Vec<String> =
        ["log", "--no-color", "--no-show-signature", "--format=%s%n%n%b%n"].iter().map(|s| s.to_string()).collect();
    args.extend(range);
    args.push("--".into());
    Ok(gitx::run_capped(top, None, args, PR_LOG_BYTES)?.0)
}

/// A draft PR title and body from the branch's commits (and the repository's
/// PR template), and the base branch.
#[tauri::command]
pub async fn git_ship_draft_pr(
    app: AppHandle,
    db: State<'_, Db>,
    drafts: State<'_, CommitMessageState>,
    run_id: String,
    remote: String,
) -> Result<PrDraft, String> {
    let (dir, _) = run_ctx(db.inner(), &run_id).await?;
    let (commits, template, base) = blocking(move || {
        let top = top_of(&dir)?;
        github_repo(&top, &remote)?;
        let base = default_branch(&top)?.unwrap_or_else(|| "main".to_string());
        Ok((branch_log(&top, &remote, &base)?, pr::find_template(&top), base))
    })
    .await?;
    let prompt = commit_message::pr_prompt(&commits, template.as_deref());
    let answer = commit_message::ask(&app, db.inner(), drafts.inner(), prompt).await?;
    let (title, body) = commit_message::split_pr(&answer).ok_or("The AI engine gave no title.")?;
    let body = ai_trace::strip(&app, db.inner(), &body).await?.text.trim().to_string();
    Ok(PrDraft { title, body, base, template_used: template.is_some() })
}

/// Create the GitHub PR for the current branch as the chosen account.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn git_ship_create_pr(
    app: AppHandle,
    db: State<'_, Db>,
    ship: State<'_, GitShipState>,
    run_id: String,
    remote: String,
    account_id: String,
    title: String,
    body: String,
    base: String,
) -> Result<PrResult, String> {
    if title.trim().is_empty() {
        return Err("Write a PR title first.".into());
    }
    let hits = ai_trace::find(&app, db.inner(), &[("title", title.as_str()), ("body", body.as_str())]).await?;
    if !hits.is_empty() {
        return Ok(PrResult::AiTrace { hits });
    }
    let (dir, project) = run_ctx(db.inner(), &run_id).await?;
    let _busy = ship.claim(&dir)?;
    let (repo, branch) = blocking(move || {
        let top = top_of(&dir)?;
        let branch = gitx::current_branch(&top)?.ok_or("No branch is checked out.")?;
        Ok((github_repo(&top, &remote)?, branch))
    })
    .await?;
    let acct = chosen_account(db.inner(), &project, Provider::Github, &account_id).await?;
    let created = pr::create(&acct.id, &repo.owner, &repo.repo, &branch, &base, title.trim(), &body).await;
    if let PrResult::Created { url, number } = &created {
        let full = format!("{}/{}", repo.owner, repo.repo);
        crate::pr_inbox::auto_done::link_created_pr(db.inner(), &run_id, &full, *number, url, &branch).await;
    }
    Ok(created)
}
