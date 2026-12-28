//! The backup import around [`super::apply_bundle`]: an opt-in feature a backup would switch on
//! here is written only when the user ticked it in the import dialog, and afterwards every window
//! re-reads what the import touched. A module of its own because `settings_backup.rs` is over the
//! file-size cap.

use super::accounts::{self, AccountToSignIn};
use super::items::{self, ItemPreview};
use super::{apply_bundle, BackupInfo, Bundle, ImportReport, SecretPayload};
use crate::db::Db;
use crate::features::{self, Module, Prop};
use serde::Serialize;
use std::collections::BTreeMap;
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
    /// Every selectable entry compared with this machine; `None` when that comparison failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) items: Option<Vec<ItemPreview>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) items_error: Option<String>,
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
    /// Entries left out because the user unticked them (not counted as unchanged).
    skipped_items: usize,
    /// The backup of this machine's settings saved before the import.
    safety_backup: String,
}

fn needs_consent(m: &Module, p: &Prop) -> bool {
    p.opt_in || IMPORT_CONSENT_EXTRA.contains(&format!("{}.{}", m.id, p.id).as_str())
}

/// The gated features `settings` would switch on while they are off here, as
/// `(full id, settings key)` in registry order. A module key is never gated: its
/// gated props are, one by one.
pub(super) async fn offered(db: &Db, settings: &BTreeMap<String, String>) -> Vec<(String, String)> {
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
async fn hold_back(db: &Db, settings: &mut BTreeMap<String, String>, ticked: &[String]) -> Vec<String> {
    let mut skipped = Vec::new();
    for (id, key) in offered(db, settings).await {
        if !ticked.contains(&id) {
            settings.remove(&key);
            skipped.push(id);
        }
    }
    skipped
}

/// The counts and gated features of `bundle`, given what [`offered`] returned for it.
pub(super) fn preview_of(bundle: &Bundle, offered: Vec<(String, String)>) -> Preview {
    let opt_in_features = offered.into_iter().map(|(id, _)| id).collect();
    Preview { info: bundle.info(), opt_in_features, items: None, items_error: None }
}

/// [`apply_bundle`] without the entries the user unticked (`skip_items`) and the gated features
/// nobody ticked (`enable_features`), then one refresh event per area the import changed.
#[allow(clippy::too_many_arguments)]
pub(super) async fn apply(
    app: &AppHandle,
    db: &Db,
    mut bundle: Bundle,
    mut secret: SecretPayload,
    create_missing_dirs: bool,
    mut report: ImportReport,
    enable_features: Option<Vec<String>>,
    skip_items: Option<Vec<String>>,
) -> Result<Report, String> {
    // Before anything is written: the way back if this was the wrong file.
    let safety_backup = super::auto::save_pre_import(app, db).await?.display().to_string();
    // Then, so an unticked entry reaches neither the import nor the sign-in list.
    let skipped = items::skip(&mut bundle, &mut secret, skip_items.as_deref().unwrap_or(&[]), items::local_home().as_deref());
    report.warnings.extend(skipped.warnings);
    let ticked = enable_features.unwrap_or_default();
    let skipped_features = hold_back(db, &mut bundle.settings, &ticked).await;
    let settings = bundle.settings.clone();
    let before = refresh::rows(db).await;
    let labels = accounts::Labels::of(&bundle);
    let mut report = apply_bundle(app, db, bundle, secret, create_missing_dirs, report).await;
    let written = match (before, refresh::rows(db).await) {
        (Ok(before), Ok(after)) => refresh::changed_keys(&settings, &before, &after),
        (Err(e), _) | (_, Err(e)) => {
            report.warnings.push(format!("Refreshing the other windows: {e}"));
            Vec::new()
        }
    };
    refresh::emit(app, &refresh::plan(&report, &written, &settings));
    crate::config_health::request_scan(app, "backup_import");
    let needs_sign_in = match crate::data_root::root_dir() {
        Ok(root) => accounts::needs_sign_in(db, &labels, &root, &mut report.warnings).await,
        Err(e) => {
            report.warnings.push(format!("Accounts to sign in: {e}"));
            Vec::new()
        }
    };
    super::auto::mark_import(db).await;
    Ok(Report { report, skipped_features, needs_sign_in, skipped_items: skipped.count, safety_backup })
}
