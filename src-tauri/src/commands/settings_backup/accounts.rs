//! Claude / Codex accounts in a backup import: the id a file carries names the account's home
//! folder, so it is checked before anything is created, and afterwards the report lists the
//! backup's accounts (Azure too) that still have to sign in on this machine. A module of its own
//! because `settings_backup.rs` is over the file-size cap.

use super::{free_id, id_by, Bundle, Upsert};
use crate::commands::azure_accounts::{self, azure_id_by_label, backup_label};
use crate::db::Db;
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cli {
    Claude,
    Codex,
}

impl Cli {
    fn table(self) -> &'static str {
        match self {
            Cli::Claude => "claude_accounts",
            Cli::Codex => "codex_accounts",
        }
    }

    fn dir_column(self) -> &'static str {
        match self {
            Cli::Claude => "config_dir",
            Cli::Codex => "home_dir",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Cli::Claude => "claude",
            Cli::Codex => "codex",
        }
    }

    /// The status an account has once its CLI login was checked.
    fn ready_status(self) -> &'static str {
        match self {
            Cli::Claude => crate::commands::claude_accounts::STATUS_READY,
            Cli::Codex => crate::commands::codex_accounts::STATUS_READY,
        }
    }
}

/// The hint when it is a canonical UUID (lower-case, hyphenated) — the only shape Puppeteer
/// creates — and "" otherwise, so a hand-edited id never reaches a path.
fn uuid_or_empty(hint: &str) -> &str {
    match Uuid::parse_str(hint) {
        Ok(u) if u.hyphenated().to_string() == hint => hint,
        _ => "",
    }
}

/// Like `free_server_id`: a hint that is not a canonical UUID, or is taken, gets a fresh UUID.
async fn free_account_id(db: &Db, cli: Cli, hint: &str) -> String {
    free_id(db, cli.table(), uuid_or_empty(hint)).await
}

/// True when `s` cannot leave its folder on any OS: not empty, not `.` / `..`, and no `/`, `\`,
/// `:` (drive or stream) or NUL. Judged by the string's shape rather than the host's path rules,
/// so `..\x` or `C:x` (paths on Windows only) are refused the same way everywhere. It does not
/// make a name valid on Windows: `CON`, `a.`, `a*b` pass. A caller that creates a name not
/// generated here (a UUID is) must check that too.
pub(super) fn single_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':', '\0'])
}

/// `<root>/<id>`, only when `id` is one plain name that stays directly under `root`.
pub(super) fn account_home(root: &Path, id: &str) -> Result<PathBuf, String> {
    let mut parts = Path::new(id).components();
    let one_name = matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None));
    let home = root.join(id);
    if single_name(id) && one_name && home.parent() == Some(root) {
        Ok(home)
    } else {
        Err("invalid account id".to_string())
    }
}

/// Imports one Claude / Codex account under `root` (its engine's accounts folder). An account
/// whose label exists here is left alone. The CLI keeps the login in the account's own folder,
/// which stays on the exporting machine: the account arrives logged out (status unknown) and
/// never as the default.
pub(super) async fn import_cli_account(
    db: &Db,
    cli: Cli,
    root: &Path,
    hint: &str,
    label: &str,
) -> Result<Upsert, String> {
    if id_by(db, cli.table(), "label", label).await?.is_some() {
        return Ok(Upsert::Unchanged);
    }
    let id = free_account_id(db, cli, hint).await;
    // The id is a UUID by now; this is the second line, before anything is written.
    let home = account_home(root, &id)?;
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    sqlx::query(&format!(
        "INSERT INTO {} (id, label, {}, status, is_default, created_at) VALUES (?, ?, ?, 'unknown', 0, ?)",
        cli.table(),
        cli.dir_column()
    ))
    .bind(&id)
    .bind(label)
    .bind(home.to_string_lossy().as_ref())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(Upsert::Created)
}

/// One row of the import report's "sign in on this machine" list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct AccountToSignIn {
    kind: &'static str,
    id: String,
    label: String,
}

/// The labels of the backup's Claude / Codex / Azure accounts, kept before the import consumes
/// the bundle.
#[derive(Debug, Default)]
pub(super) struct Labels {
    claude: Vec<String>,
    codex: Vec<String>,
    azure: Vec<String>,
}

impl Labels {
    pub(super) fn of(bundle: &Bundle) -> Self {
        Self {
            claude: bundle.claude_accounts.iter().map(|e| e.label.clone()).collect(),
            codex: bundle.codex_accounts.iter().map(|e| e.label.clone()).collect(),
            azure: bundle.azure_accounts.iter().map(|e| e.label.clone()).collect(),
        }
    }
}

/// The backup's accounts not signed in here: Claude, Codex, then Azure (only while the Azure
/// feature is on, as its sign-in needs it), each in backup order, one row per local account with
/// its local label. Matched by label like the import, since an account whose label exists here
/// keeps its local id. `data_root` locates the Azure account folders. A lookup that fails leaves
/// its account out and adds a line to `warnings`, so the user knows the list is incomplete.
pub(super) async fn needs_sign_in(
    db: &Db,
    labels: &Labels,
    data_root: &Path,
    warnings: &mut Vec<String>,
) -> Vec<AccountToSignIn> {
    let mut out: Vec<AccountToSignIn> = Vec::new();
    let mut push = |row: AccountToSignIn| {
        if !out.iter().any(|r| r.kind == row.kind && r.id == row.id) {
            out.push(row);
        }
    };
    // `what` names the account ("codex 'Work'") or the check that failed.
    let mut warn = |what: String, e: String| {
        tracing::warn!("backup sign-in list: {what} lookup failed: {e}");
        warnings.push(format!("Accounts to sign in: {what}: {e}"));
    };
    for (cli, list) in [(Cli::Claude, &labels.claude), (Cli::Codex, &labels.codex)] {
        for label in list {
            let row = sqlx::query_as::<_, (String, String, String)>(&format!(
                "SELECT id, label, status FROM {} WHERE label = ? LIMIT 1",
                cli.table()
            ))
            .bind(label)
            .fetch_optional(db)
            .await;
            match row {
                Ok(Some((id, label, status))) if status != cli.ready_status() => {
                    push(AccountToSignIn { kind: cli.kind(), id, label })
                }
                Ok(_) => {}
                Err(e) => warn(format!("{} '{label}'", cli.kind()), e.to_string()),
            }
        }
    }
    if labels.azure.is_empty() {
        return out;
    }
    match crate::features::try_is_on(db, azure_accounts::FEATURE).await {
        Ok(true) => {}
        Ok(false) => return out,
        Err(e) => {
            warn("azure feature".to_string(), e);
            return out;
        }
    }
    for raw in &labels.azure {
        // The import refused an empty label too.
        let Ok(label) = backup_label(raw) else { continue };
        let found = match azure_id_by_label(db, label).await {
            Ok(Some(id)) => local_azure_label(db, &id).await.map(|local| (id, local)),
            Ok(None) => continue,
            Err(e) => Err(e),
        };
        let (id, local) = match found {
            Ok(found) => found,
            Err(e) => {
                warn(format!("azure '{label}'"), e);
                continue;
            }
        };
        let Some(dir) = crate::azure_sandbox::account_dir(data_root, &id) else { continue };
        if !crate::azure_sandbox::is_logged_in(&dir) {
            push(AccountToSignIn { kind: "azure", id, label: local });
        }
    }
    out
}

/// The label Settings shows for the Azure account `id` (the backup's may differ in case).
async fn local_azure_label(db: &Db, id: &str) -> Result<String, String> {
    sqlx::query_scalar("SELECT label FROM azure_accounts WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
}
