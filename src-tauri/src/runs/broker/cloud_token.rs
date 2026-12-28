//! AWS and Azure credential resolvers for the broker, split out of `token.rs`
//! to keep that file under the size cap. `token.rs` re-exports the public
//! items, so callers keep their `token::` paths.

use super::git_pick::pick_cloud;
use super::token::project_default_account;
use crate::db::Db;
use crate::procs::HideConsole;
use sqlx::Row;

/// Metadata for a project's linked AWS account. Contains no secret and is safe
/// for prompts/per-run env setup.
pub struct AwsRuntimeMetadata {
    /// Puppeteer's account id (`aws_accounts.id`).
    pub id: String,
    pub account_label: String,
    pub auth_method: String,
    pub account_id: Option<String>,
    pub arn: Option<String>,
    pub region: String,
    pub profile_name: Option<String>,
}

/// Resolved AWS credential for a project. Secret fields must never be logged.
pub struct ResolvedAwsCredentials {
    pub account_label: String,
    // Account metadata the broker does not use; only the unit tests read it.
    #[allow(dead_code)]
    pub auth_method: String,
    #[allow(dead_code)]
    pub account_id: Option<String>,
    #[allow(dead_code)]
    pub arn: Option<String>,
    pub region: String,
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    pub session_token: Option<String>,
    pub profile_name: Option<String>,
}

// ============================================================================
// AWS profile/SSO credential minting.
//
// A `profile` account has no static secret in the Keychain; its credentials live
// behind the machine's AWS config (typically an SSO session with a short-lived
// cached token). Rather than delegate that token to each run — where it silently
// expires mid-session and cannot be refreshed (`aws sso login` is browser-bound
// and policy-blocked inside a run) — the broker mints fresh *temporary*
// credentials itself by shelling out to the real `aws` CLI. This runs in the
// trusted app process (exactly like reading the Keychain for `keys` accounts),
// transparently refreshes the SSO token when a refresh token exists, and the
// resulting creds still flow ONLY through the existing per-call shim response
// (never wired into SDK `credential_process`), so per-call policy gating is
// unchanged.
// ============================================================================

/// Deny-reason marker: the linked profile is SSO and its cached token is
/// expired/absent, so the broker could not mint temporary credentials. The UI
/// matches this prefix to offer an in-app `aws sso login`. Carries no secret.
pub const AWS_SSO_LOGIN_REQUIRED: &str = "aws_sso_login_required";

/// Refresh window: re-mint when within this many seconds of expiry.
pub(super) const AWS_CREDS_SKEW_SECS: i64 = 300;

/// Minted temporary credentials for one profile. Secret — never logged.
#[derive(Clone)]
pub(super) struct CachedAwsSecret {
    pub(super) access_key_id: String,
    pub(super) secret_access_key: String,
    pub(super) session_token: Option<String>,
    /// Absolute expiry (unix seconds).
    pub(super) expires_at: i64,
}

/// Process-wide cache of minted creds, keyed by profile name. Avoids spawning
/// `aws` on every single brokered call within a run.
fn aws_creds_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedAwsSecret>>
{
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CachedAwsSecret>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(super) fn get_cached_aws_secret(profile: &str, now: i64) -> Option<CachedAwsSecret> {
    let store = aws_creds_cache().lock().ok()?;
    let entry = store.get(profile)?;
    if entry.expires_at - now > AWS_CREDS_SKEW_SECS {
        Some(entry.clone())
    } else {
        None
    }
}

pub(super) fn put_cached_aws_secret(profile: &str, sec: &CachedAwsSecret) {
    if let Ok(mut store) = aws_creds_cache().lock() {
        store.insert(profile.to_string(), sec.clone());
    }
}

/// Heuristic: does this `aws` stderr mean "the SSO session needs a fresh login"?
/// Matches the CLI's varied phrasings (e.g. `Error loading SSO Token: Token for
/// <session> does not exist`, `The SSO session ... has expired`).
pub(super) fn stderr_is_sso_login_required(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    s.contains("error loading sso token")
        || s.contains("token has expired")
        || (s.contains("sso")
            && (s.contains("login") || s.contains("expired") || s.contains("does not exist")))
}

/// Parse `aws configure export-credentials --format process` output (credential
/// process JSON v1). Never logs the payload.
pub(super) fn parse_export_credentials(stdout: &[u8]) -> Result<CachedAwsSecret, String> {
    #[derive(serde::Deserialize)]
    struct Proc {
        #[serde(rename = "AccessKeyId")]
        access_key_id: String,
        #[serde(rename = "SecretAccessKey")]
        secret_access_key: String,
        #[serde(rename = "SessionToken")]
        session_token: Option<String>,
        #[serde(rename = "Expiration")]
        expiration: Option<String>,
    }
    let parsed: Proc = serde_json::from_slice(stdout)
        .map_err(|_| "aws export-credentials: unparseable output".to_string())?;
    // No `Expiration` (e.g. static profile creds) → treat as short-lived so we
    // re-resolve soon rather than caching a value we cannot age out.
    let expires_at = parsed
        .expiration
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| chrono::Utc::now().timestamp() + AWS_CREDS_SKEW_SECS * 2);
    Ok(CachedAwsSecret {
        access_key_id: parsed.access_key_id,
        secret_access_key: parsed.secret_access_key,
        session_token: parsed.session_token.filter(|s| !s.trim().is_empty()),
        expires_at,
    })
}

/// Mint fresh temporary credentials for a profile via the real `aws` CLI. This
/// transparently refreshes an SSO token when possible; when the SSO session
/// itself is expired/absent it returns `Err(AWS_SSO_LOGIN_REQUIRED)`.
async fn export_aws_credentials(profile: &str, region: &str) -> Result<CachedAwsSecret, String> {
    let mut cmd = tokio::process::Command::new("aws");
    cmd.hide_console();
    cmd.arg("configure")
        .arg("export-credentials")
        .arg("--profile")
        .arg(profile)
        .arg("--format")
        .arg("process")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // GUI launches (Finder/Dock) don't inherit the login-shell PATH, so `aws`
    // isn't found by name; recover it like the STS/ssh commands. The login PATH
    // never contains the per-run shim dir, so this resolves the real binary.
    crate::runs::sidecar::augment_command_path(&mut cmd);
    // Read the user's real AWS config; never let an inherited profile shadow
    // `--profile`. The broker (app process) env holds the real config paths;
    // per-run overrides are applied only to child run commands, not here.
    cmd.env_remove("AWS_PROFILE");
    cmd.env_remove("AWS_DEFAULT_PROFILE");
    // An app-owned home: a `~/.aws/cli/alias` could shadow this very command.
    // It pins the user's real ~/.aws config and credentials (an inherited
    // per-run override never shadows the linked profile) and links the SSO cache.
    let aws_home = super::exec::aws_home::for_export()?;
    aws_home.apply(&mut cmd);
    cmd.env("AWS_REGION", region);
    cmd.env("AWS_DEFAULT_REGION", region);

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("aws spawn failed: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr_is_sso_login_required(&stderr) {
            return Err(AWS_SSO_LOGIN_REQUIRED.to_string());
        }
        // Never surface stdout (may hold creds); keep the message generic.
        return Err("aws export-credentials failed".to_string());
    }
    parse_export_credentials(&output.stdout)
}

/// Build the wire-level resolved credentials from account metadata + minted
/// secret. `profile_name` is intentionally `None`: the creds are injected
/// directly, so the `aws` shim uses its access-key branch (no profile hand-off).
fn resolved_from_minted(meta: &AwsRuntimeMetadata, sec: CachedAwsSecret) -> ResolvedAwsCredentials {
    ResolvedAwsCredentials {
        account_label: meta.account_label.clone(),
        auth_method: meta.auth_method.clone(),
        account_id: meta.account_id.clone(),
        arn: meta.arn.clone(),
        region: meta.region.clone(),
        access_key_id: Some(sec.access_key_id),
        secret_access_key: Some(sec.secret_access_key),
        session_token: sec.session_token,
        profile_name: None,
    }
}

/// Resolve AWS credentials for a project. `selector` names one of the
/// project's enabled accounts ([`AWS_ACCOUNT_ENV`] or `--profile`); `None` → the
/// default. Fail-closed: returns `Ok(None)` when no account is linked, metadata
/// is incomplete, or a keys account is missing its Keychain secret; `Err`
/// prefixed [`UNKNOWN_CLOUD_ACCOUNT`] when the selector matches no enabled
/// account.
pub async fn resolve_aws_credentials_for_project(
    db: &Db,
    project_id: &str,
    selector: Option<&str>,
) -> Result<Option<ResolvedAwsCredentials>, String> {
    let Some(meta) = pick_aws_account(db, project_id, selector).await? else {
        return Ok(None);
    };

    // Only profile-based accounts are supported. The broker mints fresh temporary
    // credentials from the linked CLI profile (refreshing the SSO token when
    // possible) and serves them through the shim's access-key path.
    if meta.auth_method != "profile" {
        return Ok(None);
    }
    let profile_name = match meta.profile_name.clone().filter(|s| !s.trim().is_empty()) {
        Some(v) => v,
        None => return Ok(None),
    };
    // Serve fresh-enough cached creds without spawning `aws`.
    let now = chrono::Utc::now().timestamp();
    if let Some(sec) = get_cached_aws_secret(&profile_name, now) {
        return Ok(Some(resolved_from_minted(&meta, sec)));
    }
    // Miss/stale → mint fresh temporary credentials (also refreshes the SSO token
    // when possible). Propagates AWS_SSO_LOGIN_REQUIRED so the socket layer can
    // render an actionable deny reason.
    let sec = export_aws_credentials(&profile_name, &meta.region).await?;
    put_cached_aws_secret(&profile_name, &sec);
    Ok(Some(resolved_from_minted(&meta, sec)))
}

/// Non-secret metadata of the project's DEFAULT AWS account, for per-run env
/// setup (sandbox region). Returns `Ok(None)` when no AWS account is linked or
/// the linked row is gone.
pub async fn resolve_aws_runtime_metadata(
    db: &Db,
    project_id: &str,
) -> Result<Option<AwsRuntimeMetadata>, String> {
    pick_aws_account(db, project_id, None).await
}

/// The project's enabled AWS accounts plus its default. Ordered by label.
pub async fn aws_accounts_for(db: &Db, project_id: &str) -> Result<Vec<AwsRuntimeMetadata>, String> {
    let rows = sqlx::query(
        "SELECT a.id, a.label, a.auth_method, a.account_id, a.arn, a.region, a.profile_name \
         FROM aws_accounts a \
         WHERE a.id IN (SELECT account_id FROM project_aws_accounts WHERE project_id = ?1) \
            OR a.id = (SELECT aws_account_id FROM projects WHERE id = ?1) \
         ORDER BY a.label COLLATE NOCASE, a.id",
    )
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|row| AwsRuntimeMetadata {
            id: row.get("id"),
            account_label: row.get("label"),
            auth_method: row.get("auth_method"),
            account_id: row.get("account_id"),
            arn: row.get("arn"),
            region: row.get("region"),
            profile_name: row.get("profile_name"),
        })
        .collect())
}

/// The AWS account one call uses: the one `selector` names (id, label, 12-digit
/// account id or profile name, case-insensitive) — which must be enabled — else
/// the project's default, else the only enabled account (several → `Err`).
pub async fn pick_aws_account(
    db: &Db,
    project_id: &str,
    selector: Option<&str>,
) -> Result<Option<AwsRuntimeMetadata>, String> {
    let default = project_default_account(db, project_id, "aws_account_id").await?;
    let accounts = aws_accounts_for(db, project_id).await?;
    let idx = pick_cloud(
        "AWS",
        AWS_ACCOUNT_ENV,
        &accounts,
        |a| &a.id,
        |a| {
            [Some(a.account_label.as_str()), a.account_id.as_deref(), a.profile_name.as_deref()]
                .into_iter()
                .flatten()
                .collect()
        },
        aws_display,
        default.as_deref(),
        selector,
    )?;
    Ok(idx.map(|i| accounts.into_iter().nth(i).expect("index in range")))
}

/// `"label" (123456789012)` for prompts and deny reasons.
pub fn aws_display(a: &AwsRuntimeMetadata) -> String {
    match a.account_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(id) => format!("\"{}\" ({id})", a.account_label),
        None => format!("\"{}\"", a.account_label),
    }
}

/// Deny-reason marker: the command named an AWS / Azure account
/// ([`AWS_ACCOUNT_ENV`] / [`AZURE_ACCOUNT_ENV`] / `aws --profile`) that is not
/// enabled for the project. The reason lists the enabled accounts (labels and
/// ids only, never a secret).
pub const UNKNOWN_CLOUD_ACCOUNT: &str = "unknown_cloud_account";

/// Env var a command sets to pick one of the project's enabled AWS accounts
/// (`PUPPETEER_AWS_ACCOUNT=prod aws s3 ls`). Read by the aws / terraform shims.
pub const AWS_ACCOUNT_ENV: &str = "PUPPETEER_AWS_ACCOUNT";

/// Env var a command sets to pick one of the project's enabled Azure accounts
/// (`PUPPETEER_AZURE_ACCOUNT=prod az group list`). Read by the az / terraform shims.
pub const AZURE_ACCOUNT_ENV: &str = "PUPPETEER_AZURE_ACCOUNT";

// ============================================================================
// Azure: isolated per-account AZURE_CONFIG_DIR.
//
// An Azure account is an Azure CLI config dir managed by Puppeteer (see
// `azure_sandbox`). There is no secret to mint here: the broker hands the shim
// the dir path plus tenant/subscription ids, gated per call by the policy engine
// exactly like the AWS path. HONEST LIMITATION: the dir holds az's plaintext
// MSAL token cache (refresh tokens), readable by any process of the same OS
// user that learns the path — the same exposure as AWS profile mode's ~/.aws
// SSO cache. Per-call gating protects the `az` path, not the files.
// ============================================================================

/// Deny-reason marker: the linked Azure account dir has no signed-in session.
/// The UI matches this prefix to offer an in-app `az login`. Carries no secret.
pub const AZURE_LOGIN_REQUIRED: &str = "azure_login_required";

/// Non-secret metadata for a project's linked Azure account.
pub struct AzureRuntimeMetadata {
    pub account_id: String,
    pub account_label: String,
    pub tenant_id: Option<String>,
    pub subscription_id: Option<String>,
    pub subscription_name: Option<String>,
}

/// What the shim needs to run `az` / azurerm as the linked account.
pub struct ResolvedAzureAccount {
    pub config_dir: String,
    pub tenant_id: Option<String>,
    pub subscription_id: Option<String>,
}

/// The project's enabled Azure accounts plus its default. Ordered by label.
pub async fn azure_accounts_for(
    db: &Db,
    project_id: &str,
) -> Result<Vec<AzureRuntimeMetadata>, String> {
    let rows = sqlx::query(
        "SELECT a.id, a.label, a.tenant_id, a.subscription_id, a.subscription_name \
         FROM azure_accounts a \
         WHERE a.id IN (SELECT account_id FROM project_azure_accounts WHERE project_id = ?1) \
            OR a.id = (SELECT azure_account_id FROM projects WHERE id = ?1) \
         ORDER BY a.label COLLATE NOCASE, a.id",
    )
    .bind(project_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let non_empty = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    Ok(rows
        .iter()
        .map(|row| AzureRuntimeMetadata {
            account_id: row.get("id"),
            account_label: row.get("label"),
            tenant_id: non_empty(row.get("tenant_id")),
            subscription_id: non_empty(row.get("subscription_id")),
            subscription_name: non_empty(row.get("subscription_name")),
        })
        .collect())
}

/// The Azure account one call uses: the one `selector` names (id, label,
/// subscription name or id, case-insensitive) — which must be enabled — else
/// the project's default, else the only enabled account (several → `Err`).
pub async fn pick_azure_account(
    db: &Db,
    project_id: &str,
    selector: Option<&str>,
) -> Result<Option<AzureRuntimeMetadata>, String> {
    let default = project_default_account(db, project_id, "azure_account_id").await?;
    let accounts = azure_accounts_for(db, project_id).await?;
    let idx = pick_cloud(
        "Azure",
        AZURE_ACCOUNT_ENV,
        &accounts,
        |a| &a.account_id,
        |a| {
            [Some(a.account_label.as_str()), a.subscription_name.as_deref(), a.subscription_id.as_deref()]
                .into_iter()
                .flatten()
                .collect()
        },
        azure_display,
        default.as_deref(),
        selector,
    )?;
    Ok(idx.map(|i| accounts.into_iter().nth(i).expect("index in range")))
}

/// `"label" (subscription name)` for prompts and deny reasons.
pub fn azure_display(a: &AzureRuntimeMetadata) -> String {
    match a.subscription_name.as_deref().or(a.subscription_id.as_deref()) {
        Some(sub) => format!("\"{}\" ({sub})", a.account_label),
        None => format!("\"{}\"", a.account_label),
    }
}

/// Resolve the Azure account a call uses (`selector`, else the default).
/// `Ok(None)` when none is linked; `Err(AZURE_LOGIN_REQUIRED)` when the account
/// dir holds no signed-in session (never created, or wiped); `Err` prefixed
/// [`UNKNOWN_CLOUD_ACCOUNT`] for a selector that matches no enabled account;
/// `Err(_)` (generic) on other failures.
pub async fn resolve_azure_for_project(
    db: &Db,
    project_id: &str,
    selector: Option<&str>,
) -> Result<Option<ResolvedAzureAccount>, String> {
    let Some(meta) = pick_azure_account(db, project_id, selector).await? else {
        return Ok(None);
    };
    let root = crate::azure_sandbox::registered_accounts_root()
        .ok_or_else(|| "Azure account root not initialized".to_string())?;
    let dir = crate::azure_sandbox::account_dir_in(root, &meta.account_id)
        .ok_or_else(|| "invalid Azure account id".to_string())?;
    if !crate::azure_sandbox::is_logged_in(&dir) {
        return Err(AZURE_LOGIN_REQUIRED.to_string());
    }
    Ok(Some(ResolvedAzureAccount {
        config_dir: dir.to_string_lossy().into_owned(),
        tenant_id: meta.tenant_id,
        subscription_id: meta.subscription_id,
    }))
}
