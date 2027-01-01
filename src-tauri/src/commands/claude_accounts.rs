use super::account_balance::{self, BalanceEngine, BalanceRecommendation};
use super::accounts_sync::{emit_changed, AccountKind};
use super::cli_login::{self, ClaudeLine, ClaudeLoginParser};
use crate::db::Db;
use crate::runs::RunRegistry;
use crate::runs::sidecar::{apply_claude_config_dir, augment_command_path};
use serde::Serialize;
use serde_json::Value;
use sqlx::Row;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tokio::process::Command;
use tokio::sync::Mutex;
use uuid::Uuid;

mod delete;
pub(crate) mod signed_out;

const STATUS_UNKNOWN: &str = "unknown";
pub(crate) const STATUS_READY: &str = "ready";
pub(crate) const STATUS_NEEDS_LOGIN: &str = "needs_login";
const STATUS_ERROR: &str = "error";

/// What an account's config dir shares with the global Claude config, so a
/// session run under the account loads the same memory, skills, agents,
/// commands, rules and settings as one run on the default login. The login
/// (`.claude.json`, `.credentials.json`) and the transcripts (`projects/`) stay
/// per account.
const SHARED_CONFIG: &[&str] = &["CLAUDE.md", "skills", "agents", "commands", "rules", "settings.json"];

#[derive(Debug, Serialize, Clone)]
pub struct ClaudeAccount {
    pub id: String,
    pub label: String,
    pub config_dir: String,
    pub email: Option<String>,
    pub auth_method: Option<String>,
    pub api_provider: Option<String>,
    pub status: String,
    pub is_default: bool,
    pub last_checked_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct ClaudeValidation {
    pub logged_in: bool,
    pub status: String,
    pub email: Option<String>,
    pub auth_method: Option<String>,
    pub api_provider: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ClaudeRuntimeAccount {
    pub id: String,
    /// Human label, kept for diagnostics/logging even though the runtime only
    /// needs `id` + `config_dir`.
    #[allow(dead_code)]
    pub label: String,
    pub config_dir: String,
}

fn row_to_account(row: &sqlx::sqlite::SqliteRow) -> ClaudeAccount {
    ClaudeAccount {
        id: row.get("id"),
        label: row.get("label"),
        config_dir: row.get("config_dir"),
        email: row.get("email"),
        auth_method: row.get("auth_method"),
        api_provider: row.get("api_provider"),
        status: row.get("status"),
        is_default: row.get::<i64, _>("is_default") != 0,
        last_checked_at: row.get("last_checked_at"),
        created_at: row.get("created_at"),
    }
}

fn clean_label(label: &str) -> Result<String, String> {
    let label = label.trim();
    if label.is_empty() {
        Err("Claude account label is required".to_string())
    } else {
        Ok(label.to_string())
    }
}

fn claude_accounts_root() -> Result<PathBuf, String> {
    crate::data_root::root_dir()
        .map(|p| p.join("claude-accounts"))
        .map_err(|e| e.to_string())
}

pub(crate) fn account_config_dir(id: &str) -> Result<PathBuf, String> {
    Ok(claude_accounts_root()?.join(id))
}

/// The config dir the CLI reads when no account is picked: `CLAUDE_CONFIG_DIR`
/// as Puppeteer itself was started, else `~/.claude`.
pub(crate) fn global_claude_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return std::path::absolute(dir).ok();
    }
    crate::home::home_dir().map(|h| h.join(".claude"))
}

/// Link the global config entries into an account's config dir. Runs on create,
/// at startup and before every spawn under the account, so an entry added to the
/// global config later is picked up. Never fails the caller: a link that can't
/// be made is logged and the account runs without it.
pub fn ensure_shared_config(config_dir: &Path) {
    link_shared_config(config_dir, global_claude_dir().as_deref());
}

fn link_shared_config(config_dir: &Path, global: Option<&Path>) {
    use crate::commands::{
        link_fallback,
        project_links::{create_symlink, remove_link},
    };
    if !config_dir.is_dir() {
        return;
    }
    let Some(global) = global.filter(|g| *g != config_dir) else {
        return;
    };
    for name in SHARED_CONFIG {
        let target = global.join(name);
        if !target.exists() {
            continue;
        }
        let dest = config_dir.join(name);
        match std::fs::symlink_metadata(&dest) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if std::fs::read_link(&dest).is_ok_and(|current| current == target) {
                    continue;
                }
                // The account dir is Puppeteer's, so a link pointing elsewhere is ours to repoint.
                if let Err(e) = remove_link(&dest) {
                    tracing::warn!(event = "claude_account_link_failed", dir = %config_dir.display(), entry = name, error = %e);
                    continue;
                }
            }
            // A hard link or copy made on Windows without Developer Mode: already current.
            Ok(_) if link_fallback::is_current_copy(&dest, &target) => continue,
            Ok(_) => {
                tracing::warn!(event = "claude_account_link_kept_own", dir = %config_dir.display(), entry = name);
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(event = "claude_account_link_failed", dir = %config_dir.display(), entry = name, error = %e);
                continue;
            }
        }
        if let Err(e) = create_symlink(&target, &dest) {
            tracing::warn!(event = "claude_account_link_failed", dir = %config_dir.display(), entry = name, error = %e);
        }
    }
}

/// Startup pass over the accounts that already exist.
pub async fn ensure_shared_config_all(db: &Db) {
    for dir in account_config_dirs(db).await {
        ensure_shared_config(Path::new(&dir));
    }
}

fn setting_from_rows(rows: &[sqlx::sqlite::SqliteRow], name: &str) -> Option<String> {
    rows.iter()
        .find_map(|row| {
            let key: String = row.get("key");
            if key == name {
                let value: String = row.get("value");
                Some(value)
            } else {
                None
            }
        })
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The `claude_path` and `sidecar_path` settings: the CLI to run, and where the
/// bundled CLI is looked up when that is plain `claude` and none is installed.
async fn load_cli_settings(db: &Db) -> Result<(String, String), String> {
    let rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    let claude_path = setting_from_rows(&rows, "claude_path").unwrap_or_else(|| "claude".to_string());
    Ok((claude_path, setting_from_rows(&rows, "sidecar_path").unwrap_or_default()))
}

/// A `claude` command: the setting looked up on the augmented PATH (PATHEXT on
/// Windows, so an npm `claude.cmd` is found too), then `~/.local/bin`, then the
/// CLI bundled with the sidecar; that PATH set for an npm CLI's
/// `#!/usr/bin/env node` shebang, and no console window on Windows.
async fn claude_command(db: &Db) -> Result<Command, String> {
    let (setting, sidecar_override) = load_cli_settings(db).await?;
    let mut cmd = Command::new(crate::runs::claude_bin::resolve_cli(&setting, &sidecar_override)?);
    augment_command_path(&mut cmd);
    crate::procs::HideConsole::hide_console(&mut cmd);
    Ok(cmd)
}

async fn fetch_account(db: &Db, id: &str) -> Result<ClaudeAccount, String> {
    let row = sqlx::query(
        "SELECT id, label, config_dir, email, auth_method, api_provider, status, \
                is_default, last_checked_at, created_at \
         FROM claude_accounts WHERE id = ?",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .map_err(|_| "Claude account not found".to_string())?;
    Ok(row_to_account(&row))
}

#[tauri::command]
pub async fn list_claude_accounts(db: State<'_, Db>) -> Result<Vec<ClaudeAccount>, String> {
    list_accounts(db.inner()).await
}

/// By name, not default first: auto-balance moves the default, and the rows
/// must not jump under the user's pointer when it does.
async fn list_accounts(db: &Db) -> Result<Vec<ClaudeAccount>, String> {
    let rows = sqlx::query(
        "SELECT id, label, config_dir, email, auth_method, api_provider, status, \
                is_default, last_checked_at, created_at \
         FROM claude_accounts ORDER BY label COLLATE NOCASE ASC, created_at ASC",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows.iter().map(row_to_account).collect())
}

#[tauri::command]
pub async fn create_claude_account(
    app: AppHandle,
    db: State<'_, Db>,
    label: String,
) -> Result<ClaudeAccount, String> {
    let label = clean_label(&label)?;
    let id = Uuid::new_v4().to_string();
    let config_dir = account_config_dir(&id)?;
    std::fs::create_dir_all(&config_dir).map_err(|e| e.to_string())?;
    ensure_shared_config(&config_dir);

    let now = chrono::Utc::now().to_rfc3339();
    let existing: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM claude_accounts")
        .fetch_one(db.inner())
        .await
        .map_err(|e| e.to_string())?;
    let is_default = existing == 0;

    sqlx::query(
        "INSERT INTO claude_accounts \
         (id, label, config_dir, status, is_default, created_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&label)
    .bind(config_dir.to_string_lossy().as_ref())
    .bind(STATUS_UNKNOWN)
    .bind(if is_default { 1 } else { 0 })
    .bind(&now)
    .execute(db.inner())
    .await
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            format!("A Claude account labelled '{label}' already exists.")
        } else {
            e.to_string()
        }
    })?;
    emit_changed(&app, AccountKind::Claude);

    fetch_account(db.inner(), &id).await
}

#[tauri::command]
pub async fn rename_claude_account(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    label: String,
) -> Result<ClaudeAccount, String> {
    let label = clean_label(&label)?;
    sqlx::query("UPDATE claude_accounts SET label = ? WHERE id = ?")
        .bind(&label)
        .bind(&id)
        .execute(db.inner())
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                format!("A Claude account labelled '{label}' already exists.")
            } else {
                e.to_string()
            }
        })?;
    emit_changed(&app, AccountKind::Claude);
    fetch_account(db.inner(), &id).await
}

#[tauri::command]
pub async fn delete_claude_account(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    id: String,
    expected_fingerprint: Option<String>,
) -> Result<(), String> {
    let root = claude_accounts_root()?;
    // A failed delete keeps the account and its cached models. It is still
    // announced: a refusal after the logout leaves the account signed out.
    let deleted = match delete::delete_inner(db.inner(), registry.inner(), &root, &id, expected_fingerprint.as_deref()).await {
        Ok(deleted) => deleted,
        Err(e) => {
            emit_changed(&app, AccountKind::Claude);
            return Err(e);
        }
    };
    super::models::invalidate(db.inner(), "claude", &id).await?;
    // The account is gone either way: `get_model_caches` skips ids without an account row.
    if let Err(e) = super::models::forget(db.inner(), "claude", &id).await {
        tracing::warn!(event = "claude_account_known_models_forget_failed", account = %id, error = %e);
    }
    emit_changed(&app, AccountKind::Claude);
    if let Some(change) = &deleted.change {
        super::account_default::emit_default_changed(&app, change);
    }
    // Only the desktop UI reaches this command, after showing the plan.
    crate::impact::notify_applied(&app, crate::impact::Origin::Desktop, &deleted.plan);
    crate::config_health::request_scan(&app, "account_deleted");
    Ok(())
}

#[tauri::command]
pub async fn set_default_claude_account(app: AppHandle, db: State<'_, Db>, id: String) -> Result<(), String> {
    set_default_claude_account_inner(db.inner(), &id).await?;
    emit_changed(&app, AccountKind::Claude);
    Ok(())
}

/// Point `is_default` at `id` in a single transaction (resets the flag on every
/// other account first). Shared by the manual Settings action and the
/// auto-balancer, so both go through the exact same atomic swap.
pub async fn set_default_claude_account_inner(db: &Db, id: &str) -> Result<(), String> {
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM claude_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        return Err("Claude account not found".to_string());
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("UPDATE claude_accounts SET is_default = 0")
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("UPDATE claude_accounts SET is_default = 1 WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn set_project_claude_account(
    db: State<'_, Db>,
    project_id: String,
    account_id: Option<String>,
) -> Result<(), String> {
    set_project_account(db.inner(), &project_id, account_id.as_deref()).await
}

/// Link `project_id` to one managed account, or back to the default with
/// `None` / a blank id.
pub async fn set_project_account(
    db: &Db,
    project_id: &str,
    account_id: Option<&str>,
) -> Result<(), String> {
    let account_id = account_id.map(str::trim).filter(|v| !v.is_empty());
    sqlx::query("UPDATE projects SET claude_account_id = ? WHERE id = ?")
        .bind(account_id)
        .bind(project_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// How long a background `claude auth login` may wait for the browser flow.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// A `claude auth login` in flight for one account. The CLI waits for the
/// browser's localhost callback and also accepts, on stdin, the code shown by
/// its manual sign-in page: the way to sign in from another machine, whose
/// browser can't reach this machine's localhost.
struct LoginSession {
    stdin: Mutex<Option<tokio::process::ChildStdin>>,
    cancel: tokio::sync::Notify,
}

fn login_sessions() -> &'static std::sync::Mutex<HashMap<String, Arc<LoginSession>>> {
    static SESSIONS: OnceLock<std::sync::Mutex<HashMap<String, Arc<LoginSession>>>> =
        OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

fn login_session(id: &str) -> Option<Arc<LoginSession>> {
    login_sessions().lock().ok()?.get(id).cloned()
}

/// True while a `claude auth login` runs for this account.
pub(crate) fn login_in_progress(id: &str) -> bool {
    login_session(id).is_some()
}

/// Removes the account's session when the login ends, however it ends.
struct LoginSessionGuard(String);

impl Drop for LoginSessionGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = login_sessions().lock() {
            map.remove(&self.0);
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeLoginUrlEvent {
    account_id: String,
    url: String,
}

/// A message the CLI wrote to stderr while waiting (e.g. a pasted code it
/// can't read), sign-in codes hidden.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeLoginOutputEvent {
    account_id: String,
    text: String,
}

/// Forward one CLI stream: emit the manual sign-in URL once seen, keep the
/// text for error details. `live` (stderr, where the CLI writes problems) also
/// sends each text line to the panel as it comes.
fn pump_login_output<R>(
    reader: R,
    app: AppHandle,
    account_id: String,
    live: bool,
) -> tokio::task::JoinHandle<String>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt;
        let mut lines = tokio::io::BufReader::new(reader).lines();
        let mut parser = ClaudeLoginParser::default();
        let mut text = String::new();
        while let Ok(Some(line)) = lines.next_line().await {
            match parser.line(&line) {
                Some(ClaudeLine::Url(url)) => {
                    let _ = app.emit(
                        "claude_login_url",
                        ClaudeLoginUrlEvent {
                            account_id: account_id.clone(),
                            url,
                        },
                    );
                }
                Some(ClaudeLine::Text(line)) => {
                    text.push_str(&line);
                    text.push('\n');
                    if live {
                        let _ = app.emit(
                            "claude_login_output",
                            ClaudeLoginOutputEvent {
                                account_id: account_id.clone(),
                                text: line,
                            },
                        );
                    }
                }
                None => {}
            }
        }
        text
    })
}

/// Sign an account in by running `claude auth login` in the background (no
/// terminal), like `aws sso login` / `az login`. The CLI opens the browser and
/// finishes on its own via the localhost callback; from another machine the
/// user opens the manual URL (`claude_login_url`) there and pastes the code it
/// shows (`submit_claude_login_code`). Resolves once the CLI exits, with the
/// account re-validated.
#[tauri::command]
pub async fn login_claude_account(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> Result<ClaudeValidation, String> {
    let account = fetch_account(db.inner(), &id).await?;
    std::fs::create_dir_all(&account.config_dir).map_err(|e| e.to_string())?;
    let mut cmd = claude_command(db.inner()).await?;

    let session = Arc::new(LoginSession {
        stdin: Mutex::new(None),
        cancel: tokio::sync::Notify::new(),
    });
    {
        let mut map = login_sessions().lock().map_err(|e| e.to_string())?;
        if map.contains_key(&id) {
            return Err("A Claude login is already in progress for this account.".to_string());
        }
        map.insert(id.clone(), session.clone());
    }
    let _guard = LoginSessionGuard(id.clone());

    cmd.arg("auth")
        .arg("login")
        .arg("--claudeai")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(home) = crate::home::home_dir() {
        cmd.current_dir(home);
    }
    crate::runs::host_session_env::scrub(&mut cmd);
    apply_claude_config_dir(&mut cmd, Some(&account.config_dir));

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to run Claude login: {e}"))?;
    let mut tree = cli_login::TreeGuard::adopt(child.id());
    *session.stdin.lock().await = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .map(|r| pump_login_output(r, app.clone(), id.clone(), false));
    let stderr = child
        .stderr
        .take()
        .map(|r| pump_login_output(r, app.clone(), id.clone(), true));

    let status = tokio::select! {
        res = tokio::time::timeout(LOGIN_TIMEOUT, child.wait()) => match res {
            Ok(Ok(status)) => {
                tree.exited();
                status
            }
            Ok(Err(e)) => return Err(format!("Claude login failed: {e}")),
            Err(_) => {
                return Err(format!(
                    "Claude login timed out after {} minutes",
                    LOGIN_TIMEOUT.as_secs() / 60
                ))
            }
        },
        _ = session.cancel.notified() => {
            let _ = child.kill().await;
            return Err("Claude login cancelled".to_string());
        }
    };

    if !status.success() {
        let mut texts = Vec::new();
        for task in [stderr, stdout] {
            texts.push(match task {
                Some(task) => task.await.unwrap_or_default(),
                None => String::new(),
            });
        }
        let detail = cli_login::failure_detail(&texts[0], &texts[1]);
        return Err(if detail.is_empty() {
            "Claude login failed.".to_string()
        } else {
            format!("Claude login failed: {detail}")
        });
    }

    super::models::invalidate(db.inner(), "claude", &id).await?;
    let validation = validate_claude_account_inner(db.inner(), &id).await;
    emit_changed(&app, AccountKind::Claude);
    validation
}

/// Fallback when the browser can't reach the CLI's localhost callback: pass the
/// code shown by the manual-login page to the waiting `claude auth login`.
#[tauri::command]
pub async fn submit_claude_login_code(id: String, code: String) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let code = code.trim();
    if code.is_empty() {
        return Err("Code is required".to_string());
    }
    let session = login_session(&id).ok_or_else(|| "No Claude login in progress".to_string())?;
    let mut stdin = session.stdin.lock().await;
    let pipe = stdin
        .as_mut()
        .ok_or_else(|| "Claude login is not accepting a code".to_string())?;
    pipe.write_all(format!("{code}\n").as_bytes())
        .await
        .map_err(|e| format!("Failed to send code to Claude login: {e}"))?;
    pipe.flush().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cancel_claude_account_login(id: String) -> Result<(), String> {
    if let Some(session) = login_session(&id) {
        session.cancel.notify_one();
    }
    Ok(())
}

#[tauri::command]
pub async fn validate_claude_account(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> Result<ClaudeValidation, String> {
    let validation = validate_claude_account_inner(db.inner(), &id).await?;
    if !validation.logged_in {
        super::models::invalidate(db.inner(), "claude", &id).await?;
    }
    emit_changed(&app, AccountKind::Claude);
    Ok(validation)
}

pub(super) async fn auth_status(db: &Db, config_dir: Option<&str>) -> Result<(bool, bool, Value), String> {
    let mut cmd = claude_command(db).await?;
    cmd.arg("auth")
        .arg("status")
        .arg("--json")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::runs::host_session_env::scrub(&mut cmd);
    apply_claude_config_dir(&mut cmd, config_dir);

    let output = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .map_err(|_| "Claude auth status timed out".to_string())?
        .map_err(|e| format!("Failed to run Claude auth status: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed = serde_json::from_str::<Value>(&stdout)
        .map_err(|_| "Claude auth status did not return JSON".to_string())?;
    let logged_in = parsed
        .get("loggedIn")
        .or_else(|| parsed.get("logged_in"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Ok((logged_in, output.status.success(), parsed))
}

pub async fn validate_claude_account_inner(
    db: &Db,
    id: &str,
) -> Result<ClaudeValidation, String> {
    let account = fetch_account(db, id).await?;
    std::fs::create_dir_all(&account.config_dir).map_err(|e| e.to_string())?;
    let (logged_in, success, parsed) = auth_status(db, Some(&account.config_dir)).await?;
    let auth_method = parsed
        .get("authMethod")
        .or_else(|| parsed.get("auth_method"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let api_provider = parsed
        .get("apiProvider")
        .or_else(|| parsed.get("api_provider"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let email = parsed
        .get("email")
        .or_else(|| parsed.get("accountEmail"))
        .or_else(|| parsed.get("userEmail"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let status = if logged_in {
        STATUS_READY
    } else {
        STATUS_NEEDS_LOGIN
    }
    .to_string();
    let checked_at = chrono::Utc::now().to_rfc3339();

    sqlx::query(
        "UPDATE claude_accounts \
         SET email = ?, auth_method = ?, api_provider = ?, status = ?, last_checked_at = ? \
         WHERE id = ?",
    )
    .bind(&email)
    .bind(&auth_method)
    .bind(&api_provider)
    .bind(&status)
    .bind(&checked_at)
    .bind(id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    if !success && logged_in {
        sqlx::query("UPDATE claude_accounts SET status = ? WHERE id = ?")
            .bind(STATUS_ERROR)
            .bind(id)
            .execute(db)
            .await
            .ok();
    }

    Ok(ClaudeValidation {
        logged_in,
        status,
        email,
        auth_method,
        api_provider,
    })
}

/// Resolve the Claude account that should be used for a runtime operation.
///
/// Priority:
/// 1. explicit account id (used by resume);
/// 2. project-linked account (a link to a missing account counts as none);
/// 3. default Claude account;
/// 4. None, preserving the legacy global `~/.claude` profile behavior.
pub async fn resolve_runtime_account(
    db: &Db,
    project_id: Option<&str>,
    explicit_account_id: Option<&str>,
) -> Result<Option<ClaudeRuntimeAccount>, String> {
    let explicit = explicit_account_id.and_then(|v| {
        let v = v.trim();
        (!v.is_empty()).then_some(v.to_string())
    });

    let account_id = if let Some(id) = explicit {
        Some(id)
    } else if let Some(project_id) = project_id.filter(|v| !v.trim().is_empty()) {
        crate::commands::account_pin::live_project_pin(db, "claude", project_id).await?
    } else {
        None
    };

    let account_id = match account_id {
        Some(id) if !id.trim().is_empty() => Some(id),
        _ => sqlx::query_scalar::<_, String>(
            "SELECT id FROM claude_accounts WHERE is_default = 1 ORDER BY created_at LIMIT 1",
        )
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?,
    };

    let Some(account_id) = account_id else {
        return Ok(None);
    };

    let row = sqlx::query("SELECT id, label, config_dir FROM claude_accounts WHERE id = ?")
        .bind(&account_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let Some(row) = row else {
        return if explicit_account_id.is_some() {
            Err("session_account_missing: The 'claude' account saved on this run no longer exists.".to_string())
        } else {
            Ok(None)
        };
    };

    let config_dir: String = row.get("config_dir");
    if config_dir.trim().is_empty() {
        return Err("Claude account has no config directory".to_string());
    }
    std::fs::create_dir_all(Path::new(&config_dir)).map_err(|e| e.to_string())?;

    Ok(Some(ClaudeRuntimeAccount {
        id: row.get("id"),
        label: row.get("label"),
        config_dir,
    }))
}

/// Id of the current default Claude account, if any. Lightweight (no filesystem
/// side effects) — used by the read-only budget/usage badge paths to pick which
/// per-account plan-usage snapshot to display.
pub async fn default_account_id(db: &Db) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT id FROM claude_accounts WHERE is_default = 1 ORDER BY created_at LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}

/// The Claude account id snapshotted on a run (`None` for legacy/global runs).
pub async fn run_account_id(db: &Db, run_id: &str) -> Option<String> {
    sqlx::query_scalar::<_, Option<String>>("SELECT claude_account_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .flatten()
}

/// The Claude account id linked to a project (`None` when unlinked or when the
/// linked account no longer exists: a run then follows the default).
pub async fn project_account_id(db: &Db, project_id: &str) -> Option<String> {
    match crate::commands::account_pin::project_pin(db, "claude", project_id).await {
        Ok(crate::commands::account_pin::ProjectPin::Live(id)) => Some(id),
        _ => None,
    }
}

// Auto-balance lives in `account_balance` (shared with Codex); these keep the
// Claude command and the drain's call as they were.

/// Read-only balance verdict for the Settings UI (works regardless of the
/// toggle, so the panel can show the current spread and suggestion).
#[tauri::command]
pub async fn get_claude_balance(db: State<'_, Db>) -> Result<BalanceRecommendation, String> {
    account_balance::compute_recommendation(db.inner(), BalanceEngine::Claude).await
}

/// Debounced Claude evaluation; call on every Claude plan-usage update.
pub fn request_balance_eval(app: &AppHandle) {
    account_balance::request_eval(app, BalanceEngine::Claude);
}

/// Absolute config dirs of every Puppeteer-managed Claude account. Used by session
/// mirroring and storage cleanup to scan transcripts across account profiles in
/// addition to the global `~/.claude` store. Best-effort: returns empty on error.
pub async fn account_config_dirs(db: &Db) -> Vec<String> {
    sqlx::query_scalar::<_, String>("SELECT config_dir FROM claude_accounts")
        .fetch_all(db)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|d| !d.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod shared_config_tests {
    use super::*;
    use crate::commands::project_links::{create_symlink, symlinks_or_skip};

    fn scratch(name: &str) -> PathBuf {
        // Spaces, quotes, `$` and non-ASCII, as a HOME might have.
        let dir = std::env::temp_dir().join(format!("puppeteer claude's $acct ü-{}-{name}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn global_with_everything(root: &Path) -> PathBuf {
        let global = root.join(".claude");
        for d in ["skills", "agents", "commands", "rules", "projects", "backups"] {
            std::fs::create_dir_all(global.join(d)).unwrap();
        }
        for f in ["CLAUDE.md", "settings.json", ".claude.json", ".credentials.json"] {
            std::fs::write(global.join(f), f).unwrap();
        }
        global
    }

    #[test]
    fn links_the_shared_entries_only() {
        if !symlinks_or_skip("links_the_shared_entries_only") { return; }
        let root = scratch("links");
        let global = global_with_everything(&root);
        let acct = root.join("acct");
        std::fs::create_dir_all(&acct).unwrap();

        link_shared_config(&acct, Some(&global));
        for name in SHARED_CONFIG {
            assert_eq!(std::fs::read_link(acct.join(name)).unwrap(), global.join(name), "{name}");
        }
        for own in ["projects", "backups", ".claude.json", ".credentials.json"] {
            assert!(std::fs::symlink_metadata(acct.join(own)).is_err(), "{own}");
        }
        // Through the link the CLI reads the global file.
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), "CLAUDE.md");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_source_is_skipped_until_it_appears() {
        if !symlinks_or_skip("missing_source_is_skipped_until_it_appears") { return; }
        let root = scratch("missing");
        let global = root.join(".claude");
        std::fs::create_dir_all(&global).unwrap();
        let acct = root.join("acct");
        std::fs::create_dir_all(&acct).unwrap();

        link_shared_config(&acct, Some(&global));
        assert_eq!(std::fs::read_dir(&acct).unwrap().count(), 0);

        std::fs::create_dir_all(global.join("skills")).unwrap();
        link_shared_config(&acct, Some(&global));
        assert_eq!(std::fs::read_link(acct.join("skills")).unwrap(), global.join("skills"));
        assert!(std::fs::symlink_metadata(acct.join("agents")).is_err());

        // No global config at all, or a missing account dir: nothing happens.
        link_shared_config(&acct, None);
        link_shared_config(&root.join("gone"), Some(&global));
        assert!(!root.join("gone").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn own_file_is_kept() {
        if !symlinks_or_skip("own_file_is_kept") { return; }
        let root = scratch("own");
        let global = global_with_everything(&root);
        let acct = root.join("acct");
        std::fs::create_dir_all(acct.join("skills")).unwrap();
        std::fs::write(acct.join("skills/mine.md"), "mine").unwrap();
        std::fs::write(acct.join("CLAUDE.md"), "mine").unwrap();

        link_shared_config(&acct, Some(&global));
        assert_eq!(std::fs::read_to_string(acct.join("CLAUDE.md")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(acct.join("skills/mine.md")).unwrap(), "mine");
        assert!(!crate::commands::project_links::is_symlink(&acct.join("skills")));
        assert_eq!(std::fs::read_link(acct.join("agents")).unwrap(), global.join("agents"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wrong_or_dangling_link_is_repointed() {
        if !symlinks_or_skip("wrong_or_dangling_link_is_repointed") { return; }
        let root = scratch("repoint");
        let global = global_with_everything(&root);
        let acct = root.join("acct");
        std::fs::create_dir_all(&acct).unwrap();
        let elsewhere = root.join("old-skills");
        std::fs::create_dir_all(&elsewhere).unwrap();
        create_symlink(&elsewhere, &acct.join("skills")).unwrap();
        create_symlink(&root.join("gone.md"), &acct.join("CLAUDE.md")).unwrap();

        link_shared_config(&acct, Some(&global));
        assert_eq!(std::fs::read_link(acct.join("skills")).unwrap(), global.join("skills"));
        assert_eq!(std::fs::read_link(acct.join("CLAUDE.md")).unwrap(), global.join("CLAUDE.md"));
        assert!(elsewhere.is_dir(), "only the link is replaced");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn running_twice_changes_nothing() {
        if !symlinks_or_skip("running_twice_changes_nothing") { return; }
        let root = scratch("twice");
        let global = global_with_everything(&root);
        let acct = root.join("acct");
        std::fs::create_dir_all(&acct).unwrap();

        link_shared_config(&acct, Some(&global));
        link_shared_config(&acct, Some(&global));
        for name in SHARED_CONFIG {
            assert_eq!(std::fs::read_link(acct.join(name)).unwrap(), global.join(name), "{name}");
        }
        assert_eq!(std::fs::read_dir(&acct).unwrap().count(), SHARED_CONFIG.len());
        // The global dir itself is never linked into itself.
        link_shared_config(&global, Some(&global));
        assert!(!crate::commands::project_links::is_symlink(&global.join("skills")));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod list_order_tests {
    use super::*;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    async fn insert(db: &Db, id: &str, label: &str, is_default: bool, created_at: &str) {
        sqlx::query(
            "INSERT INTO claude_accounts (id, label, config_dir, status, is_default, created_at) \
             VALUES (?, ?, ?, 'unknown', ?, ?)",
        )
        .bind(id)
        .bind(label)
        .bind(format!("/acct/{id}"))
        .bind(is_default)
        .bind(created_at)
        .execute(db)
        .await
        .unwrap();
    }

    async fn labels(db: &Db) -> Vec<String> {
        list_accounts(db).await.unwrap().into_iter().map(|a| a.label).collect()
    }

    #[tokio::test]
    async fn list_order_ignores_the_default() {
        let db = db().await;
        insert(&db, "z", "Zed", true, "2026-01-01T00:00:00Z").await;
        insert(&db, "a", "alpha", false, "2026-01-02T00:00:00Z").await;
        assert_eq!(labels(&db).await, ["alpha", "Zed"]);

        sqlx::query("UPDATE claude_accounts SET is_default = (id = 'a')").execute(&db).await.unwrap();
        assert_eq!(labels(&db).await, ["alpha", "Zed"], "a default switch keeps the order");
    }

    #[tokio::test]
    async fn same_label_up_to_case_keeps_creation_order() {
        let db = db().await;
        insert(&db, "upper", "Work", false, "2026-01-02T00:00:00Z").await;
        insert(&db, "lower", "work", true, "2026-01-01T00:00:00Z").await;
        let ids: Vec<String> = list_accounts(&db).await.unwrap().into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["lower", "upper"]);
    }
}
