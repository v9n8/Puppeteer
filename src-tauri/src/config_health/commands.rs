//! Desktop-only commands (not in `remote::command::ALLOW_LIST`).

use tauri::{AppHandle, Emitter, State};

use super::{fixes, scan_and_emit, FixResult, HealthReport};
use crate::db::Db;
use crate::impact::{self, ImpactKind, ImpactPlan, Origin};

#[tauri::command]
pub async fn config_health_scan(app: AppHandle, db: State<'_, Db>, manual: bool) -> Result<HealthReport, String> {
    Ok(scan_and_emit(&app, db.inner(), manual).await)
}

#[tauri::command]
pub async fn preview_config_health_fix(db: State<'_, Db>, issue_id: String) -> Result<ImpactPlan, String> {
    fixes::preview(db.inner(), &issue_id).await
}

#[tauri::command]
pub async fn config_health_fix(
    app: AppHandle,
    db: State<'_, Db>,
    issue_id: String,
    expected_fingerprint: Option<String>,
) -> Result<FixResult, String> {
    let applied = fixes::apply(db.inner(), &issue_id, expected_fingerprint.as_deref()).await?;
    impact::notify_applied(&app, Origin::Desktop, &applied.plan);
    if !applied.settings_keys.is_empty() {
        // An open Settings form follows the cleared value (same event as `catalog::announce`).
        if let Err(error) = app.emit("settings:changed", serde_json::json!({ "keys": applied.settings_keys })) {
            tracing::warn!(event = "config_health_settings_emit_failed", %error);
        }
    }
    if applied.plan.items.iter().any(|item| item.kind == ImpactKind::Schedule) {
        // An open Schedules screen reloads the pins and issues the fix changed.
        if let Err(error) = app.emit(crate::schedules::CHANGED_EVENT, ()) {
            tracing::warn!(event = "config_health_schedules_emit_failed", %error);
        }
    }
    let report = scan_and_emit(&app, db.inner(), false).await;
    Ok(FixResult { issue_id, applied: applied.plan, report })
}

#[tauri::command]
pub async fn config_health_dismiss(app: AppHandle, db: State<'_, Db>, issue_id: String) -> Result<(), String> {
    super::dismiss(db.inner(), &issue_id).await?;
    scan_and_emit(&app, db.inner(), false).await;
    Ok(())
}

#[tauri::command]
pub async fn config_health_mark_seen(db: State<'_, Db>, ids: Vec<String>) -> Result<(), String> {
    super::mark_seen(db.inner(), &ids).await
}
