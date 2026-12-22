//! The backup import around [`super::apply_bundle`]: an opt-in feature a backup would switch on
//! here is written only when the user ticked it in the import dialog, and afterwards every window
//! re-reads what the import touched. A module of its own because `settings_backup.rs` is over the
//! file-size cap.

use super::accounts::{self, AccountToSignIn};
use super::{apply_bundle, read_bundle, BackupInfo, Bundle, ImportReport, SecretPayload};
use crate::db::Db;
use crate::features::{self, Module, Prop};
use crate::remote::fs_policy::RemoteFs;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use tauri::AppHandle;

#[path = "refresh.rs"]
mod refresh;
#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;

/// Gated although the registry does not mark it `opt_in` (which would change the upgrade seed):
/// it opens a local API on this machine.
const IMPORT_CONSENT_EXTRA: &[&str] = &["integrations.inbox_api"];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    #[serde(flatten)]
    info: BackupInfo,
    /// Full ids (`orchestration.schedules`) of the gated features the backup would turn on here.
    opt_in_features: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    #[serde(flatten)]
    report: ImportReport,
    /// Full ids of the gated features left as they were because nobody ticked them.
    skipped_features: Vec<String>,
    /// The backup's Claude / Codex / Azure accounts that still have to sign in on this machine.
    needs_sign_in: Vec<AccountToSignIn>,
}

fn needs_consent(m: &Module, p: &Prop) -> bool {
    p.opt_in || IMPORT_CONSENT_EXTRA.contains(&format!("{}.{}", m.id, p.id).as_str())
}

/// The gated features `settings` would switch on while they are off here, as
/// `(full id, settings key)` in registry order. A module key is never gated: its
/// gated props are, one by one.
async fn offered(db: &Db, settings: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for m in features::MODULES {
        for p in m.props.iter().filter(|p| needs_consent(m, p)) {
            let key = p.key(m);
            if !settings.get(&key).is_some_and(|v| features::value_on(v)) {
                continue;
            }
            // Unreadable counts as never saved: the default, off for every gated prop.
            let current: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
                .bind(&key)
                .fetch_optional(db)
                .await
                .ok()
                .flatten();
            if !current.map_or(p.default, |v| features::value_on(&v)) {
                out.push((format!("{}.{}", m.id, p.id), key));
            }
        }
    }
    out
}

/// Drops from `settings` the gated features not in `ticked` and returns their full ids.
/// A Remote Control caller keeps them: `import_settings` refuses every feature key from
/// it, with its own warning.
async fn hold_back(db: &Db, settings: &mut BTreeMap<String, String>, remote: bool, ticked: &[String]) -> Vec<String> {
    if remote {
        return Vec::new();
    }
    let mut skipped = Vec::new();
    for (id, key) in offered(db, settings).await {
        if !ticked.contains(&id) {
            settings.remove(&key);
            skipped.push(id);
        }
    }
    skipped
}

/// [`super::inspect_settings_backup`]'s answer. A Remote Control caller gets no gated
/// features: the import would refuse them anyway.
pub(super) async fn preview(db: &Db, path: &Path, policy: Option<RemoteFs>) -> Result<Preview, String> {
    let bundle = read_bundle(&path.to_string_lossy())?;
    let opt_in_features = match policy {
        Some(_) => Vec::new(),
        None => offered(db, &bundle.settings).await.into_iter().map(|(id, _)| id).collect(),
    };
    Ok(Preview { info: bundle.info(), opt_in_features })
}

/// [`apply_bundle`] with the gated features nobody ticked (`enable_features`) left out,
/// then one refresh event per area the import changed.
#[allow(clippy::too_many_arguments)]
pub(super) async fn apply(
    app: &AppHandle,
    db: &Db,
    mut bundle: Bundle,
    secret: SecretPayload,
    create_missing_dirs: bool,
    policy: Option<&RemoteFs>,
    report: ImportReport,
    enable_features: Option<Vec<String>>,
) -> Result<Report, String> {
    let ticked = enable_features.unwrap_or_default();
    let skipped_features = hold_back(db, &mut bundle.settings, policy.is_some(), &ticked).await;
    let settings = bundle.settings.clone();
    let before = refresh::rows(db).await;
    let labels = accounts::Labels::of(&bundle);
    let mut report = apply_bundle(app, db, bundle, secret, create_missing_dirs, policy, report).await;
    let written = match (before, refresh::rows(db).await) {
        (Ok(before), Ok(after)) => refresh::changed_keys(&settings, &before, &after),
        (Err(e), _) | (_, Err(e)) => {
            report.warnings.push(format!("Refreshing the other windows: {e}"));
            Vec::new()
        }
    };
    refresh::emit(app, &refresh::plan(&report, &written, &settings));
    let needs_sign_in = match crate::data_root::root_dir() {
        Ok(root) => accounts::needs_sign_in(db, &labels, &root, &mut report.warnings).await,
        Err(e) => {
            report.warnings.push(format!("Accounts to sign in: {e}"));
            Vec::new()
        }
    };
    Ok(Report { report, skipped_features, needs_sign_in })
}
