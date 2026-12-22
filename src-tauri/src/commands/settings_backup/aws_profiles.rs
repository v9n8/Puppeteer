//! The AWS SSO profile definitions a backup carries: collected at export from `~/.aws/config`,
//! previewed in the import dialog and appended to that file only when the user confirms them
//! with their own button. `import_settings_backup` never writes `~/.aws/config`.
//!
//! Desktop only: these commands write outside the app folder, so the phone never reaches them.
//! Behind the existing `infra_access.aws` switch; no setting of their own.

use super::auto::auto_fs::Io;
use super::auto::auto_plan::os_of;
use super::{read_bundle, AwsEntry};
use crate::commands::aws_profile_import::{export_defs, plan_append, start_url, Row};
use crate::commands::{aws_accounts, aws_sso};
use crate::db::Db;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::State;

pub(super) use crate::commands::aws_profile_import::AwsProfileDef;

#[path = "aws_profiles_fs.rs"]
mod aws_profiles_fs;
#[cfg(test)]
#[path = "aws_profiles_tests.rs"]
mod tests;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub rows: Vec<Row>,
    /// Why `~/.aws/config` could not be read; the UI translates the code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
}

/// No home folder, so no `~/.aws/config` path.
const NO_HOME: &str = "no_home";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedProfile {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_url: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: String,
    pub detail: String,
}

/// A write that failed is an answer, not an `Err`: nothing was written and the UI shows why.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub added: Vec<AddedProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
}

/// The definitions of the profiles `accounts` use, read from this machine's `~/.aws/config`
/// (never `AWS_CONFIG_FILE`, never `~/.aws/credentials`). An unreadable file exports none.
pub(super) fn defs(accounts: &[AwsEntry]) -> Vec<AwsProfileDef> {
    match aws_sso::aws_config_path() {
        Some(config) => defs_from(accounts, &config),
        None => Vec::new(),
    }
}

fn defs_from(accounts: &[AwsEntry], config: &Path) -> Vec<AwsProfileDef> {
    let mut names: Vec<String> = Vec::new();
    for name in accounts.iter().filter_map(|a| a.profile_name.as_deref()).map(str::trim) {
        if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    if names.is_empty() {
        return Vec::new();
    }
    match std::fs::read_to_string(config) {
        Ok(text) => export_defs(&text, &names),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(event = "aws_profile_export_read_failed", kind = ?e.kind());
            }
            Vec::new()
        }
    }
}

fn failure(code: &str, detail: String) -> Failure {
    Failure { code: code.to_string(), detail }
}

/// The config's text; a missing file reads as empty.
fn read_config(config: &Path) -> Result<String, Failure> {
    aws_profiles_fs::read_text(os_of(std::env::consts::OS), config).map_err(|p| failure(p.code, p.detail))
}

/// `config`: this machine's `~/.aws/config`, `None` without a home folder.
pub(super) async fn preview_in(db: &Db, bundle_path: &str, config: Option<&Path>) -> Result<Preview, String> {
    crate::features::require(db, aws_accounts::FEATURE).await?;
    let bundle = read_bundle(bundle_path)?;
    let text = match config.ok_or_else(|| failure(NO_HOME, String::new())).and_then(read_config) {
        Ok(text) => text,
        Err(failure) => return Ok(Preview { rows: Vec::new(), failure: Some(failure) }),
    };
    Ok(Preview { rows: plan_append(&text, &bundle.aws_profiles, None).rows, failure: None })
}

pub(super) async fn apply_in(
    db: &Db,
    bundle_path: &str,
    config: Option<PathBuf>,
    names: Vec<String>,
    io: Io,
) -> Result<ApplyResult, String> {
    crate::features::require(db, aws_accounts::FEATURE).await?;
    let defs = read_bundle(bundle_path)?.aws_profiles;
    let Some(config) = config else {
        return Ok(ApplyResult { added: Vec::new(), backup_path: None, failure: Some(failure(NO_HOME, String::new())) });
    };
    let now = chrono::Utc::now();
    let rand8: String = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let incoming = defs.clone();
    let done = tokio::task::spawn_blocking(move || aws_profiles_fs::apply_file(&io, &config, &incoming, &names, now, &rand8))
        .await
        .map_err(|e| e.to_string())?;
    Ok(match done {
        Ok(applied) => {
            tracing::info!(event = "aws_profiles_applied", added = applied.added.len());
            let added = applied
                .added
                .into_iter()
                .map(|name| {
                    let start_url = defs.iter().find(|d| d.name == name).and_then(start_url);
                    AddedProfile { name, start_url }
                })
                .collect();
            ApplyResult { added, backup_path: applied.backup.map(|p| p.display().to_string()), failure: None }
        }
        Err(problem) => {
            tracing::warn!(event = "aws_profiles_apply_failed", code = problem.code);
            ApplyResult {
                added: Vec::new(),
                backup_path: None,
                failure: Some(failure(problem.code, problem.detail)),
            }
        }
    })
}

/// What appending the backup's AWS profiles to `~/.aws/config` would do. Writes nothing.
#[tauri::command]
pub async fn aws_profiles_preview(db: State<'_, Db>, path: String) -> Result<Preview, String> {
    preview_in(db.inner(), &path, aws_sso::aws_config_path().as_deref()).await
}

/// Append the ticked profiles (`names`) that the preview offers to add to `~/.aws/config`.
#[tauri::command]
pub async fn aws_profiles_apply(db: State<'_, Db>, path: String, names: Vec<String>) -> Result<ApplyResult, String> {
    apply_in(db.inner(), &path, aws_sso::aws_config_path(), names, Io::system()).await
}
