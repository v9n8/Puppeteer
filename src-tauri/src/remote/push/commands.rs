//! Desktop (Settings → Remote Control) commands for Web Push: the subscribed
//! devices (and, for a week, those the Host removed on its own, with the
//! reason), the per-kind switches, "only notify when I'm away", and a test
//! send. None is reachable from the phone Controller.

use super::coalesce::PushEvents;
use super::send::Outcome;
use super::store::{self, DeviceInfo};
use crate::db::Db;
use crate::remote::RemoteState;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
pub struct PushOverview {
    pub devices: Vec<DeviceInfo>,
    pub events: PushEvents,
    pub away_only: bool,
}

#[tauri::command]
pub async fn remote_push_overview(db: State<'_, Db>) -> Result<PushOverview, String> {
    let devices = store::overview_devices(db.inner(), &chrono::Utc::now().to_rfc3339()).await?;
    Ok(PushOverview {
        devices: devices.iter().map(DeviceInfo::from).collect(),
        events: store::events(db.inner()).await,
        away_only: store::away_only(db.inner()).await,
    })
}

#[tauri::command]
pub async fn remote_push_remove(db: State<'_, Db>, id: String) -> Result<bool, String> {
    // A tombstone, not a delete: the phone's automatic re-subscribe must not
    // bring it back (turning notifications on again on the phone does).
    Ok(store::mark_removed(db.inner(), &id, &chrono::Utc::now().to_rfc3339()).await)
}

#[tauri::command]
pub async fn remote_push_set_events(db: State<'_, Db>, events: PushEvents) -> Result<(), String> {
    store::set_events(db.inner(), events).await
}

/// Not `update_setting`: switching off must also hand out a prompt that waits
/// for the user to leave.
#[tauri::command]
pub async fn remote_push_set_away_only(db: State<'_, Db>, state: State<'_, RemoteState>, on: bool) -> Result<(), String> {
    store::set_away_only(db.inner(), on).await?;
    state.push.set_away_only(on);
    Ok(())
}

/// Send the test notification to one device. `Err` carries a short reason
/// (`not_found` when the push service no longer knows it — it is then removed).
/// Refused while Web Push is off (`features::require`).
#[tauri::command]
pub async fn remote_push_test(db: State<'_, Db>, state: State<'_, RemoteState>, id: String) -> Result<(), String> {
    crate::features::require(db.inner(), crate::remote::PUSH_FEATURE).await?;
    // The desktop list also shows tombstones; a removed device never gets a push.
    let sub = store::by_id(db.inner(), &id).await.filter(|s| !s.removed).ok_or("not_found")?;
    match super::send_test(&state.push, db.inner(), &sub).await {
        Outcome::Delivered => Ok(()),
        Outcome::Gone => Err("not_found".into()),
        Outcome::Unauthorized => Err("unauthorized".into()),
        Outcome::Failed(reason) => Err(reason),
    }
}
