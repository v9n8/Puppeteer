//! Tauri commands the Host UI (U5) invokes to drive Remote Control.
//!
//! Config (relay_url/enabled/device_id) lives in `settings`; secrets
//! (auth_token/session) live in the Keychain (`crate::secrets`). No command ever
//! returns a secret value except the session LINK, which is meant to be shown
//! once as a QR/copy-link and carries the high-entropy `link_secret`
//! out-of-band (never sent to the relay or persisted server-side).

use crate::db::Db;
use crate::remote::audit::{self, AuditEntry};
use crate::remote::protocol::LinkPayload;
use crate::remote::{self, keychain, session, session_store, RemoteState};
use crate::runs::{BrokerApprovals, RunRegistry};
use serde::Serialize;
use tauri::{AppHandle, State};

/// Snapshot of Remote Control status for the UI badge.
#[derive(Debug, Serialize)]
pub struct RemoteStatus {
    /// The owner turned Remote Control on and its feature is on: the agent should run.
    pub enabled: bool,
    /// Whether the agent task is running.
    pub running: bool,
    /// Whether a relay connection is currently up + authenticated.
    pub connected: bool,
    /// Whether the host↔relay socket is down and the agent is retrying (backoff).
    /// Distinct from `connected`: lets the UI show "reconnecting…" during a blip.
    pub reconnecting: bool,
    /// The configured relay URL ("" when unset).
    pub relay_url: String,
    /// Whether an auth token is present in the keyring (never the value).
    pub has_auth_token: bool,
    /// Whether an owner master password is set (never the value). When true a
    /// controller may authenticate with it instead of the per-join OTP.
    pub has_master_password: bool,
    /// Whether this Host has its own password-login salt yet (made on the first
    /// login offer). Until then the legacy-salt switch has nothing to act on.
    pub has_login_salt: bool,
    /// Whether password logins still accept the legacy shared salt
    /// (`login::LEGACY_SETTING`, off unless set to `"true"`). Set with `update_setting`.
    pub login_legacy_salt: bool,
    /// Whether the relay refused this Host's login listen because another
    /// device on the relay holds the login code (`relay_proof`).
    pub login_slot_taken: bool,
    /// Whether the computer is kept from idle-sleeping while the agent runs
    /// (`remote::KEY_KEEP_AWAKE`, off unless `"true"`). Set with `update_setting`.
    pub keep_awake: bool,
    /// The Host device id (generated once), when known.
    pub device_id: Option<String>,
    /// This device's alias (selects its password-login code), when set.
    pub device_alias: Option<String>,
    /// The run the session link was minted for, when a remote session is active.
    /// A multi-run Controller can move beyond it — see `focus_run_id`.
    pub bound_run_id: Option<String>,
    /// The run the Controller is currently looking at. Equals `bound_run_id`
    /// until the Controller opens another run.
    pub focus_run_id: Option<String>,
    /// Every run the Controller is currently streaming.
    pub subscribed_run_ids: Vec<String>,
    /// Whether the bound session has authenticated a controller.
    pub session_authenticated: bool,
    /// Sliding idle expiry (Unix secs) of the bound session, when known.
    pub session_idle_expires_at: Option<u64>,
}

/// Persist relay config (DATA-001). `auth_token`, when provided (non-empty), is
/// stored in the Keychain and never in SQLite. An empty/omitted token
/// leaves the stored token unchanged.
#[tauri::command]
pub async fn remote_set_config(
    db: State<'_, Db>,
    relay_url: String,
    auth_token: Option<String>,
) -> Result<(), String> {
    remote::require_feature(db.inner()).await?;
    let relay_url = relay_url.trim();
    if !relay_url.is_empty() {
        remote::check_relay_url(relay_url)?;
    }
    remote::set_setting(db.inner(), remote::KEY_RELAY_URL, relay_url).await?;
    if let Some(token) = auth_token {
        if !token.trim().is_empty() {
            keychain::set_auth_token(token.trim().to_string()).await?;
        }
    }
    let _ = remote::ensure_device_id(db.inner()).await;
    Ok(())
}

/// Delete the relay auth token from the Keychain, stopping the agent first (it cannot stay
/// connected without one). Open while the feature is off: removing a secret is cleanup.
#[tauri::command]
pub async fn remote_clear_auth_token(db: State<'_, Db>, state: State<'_, RemoteState>) -> Result<(), String> {
    clear_auth_token(db.inner(), state.inner()).await
}

pub(crate) async fn clear_auth_token(db: &Db, state: &RemoteState) -> Result<(), String> {
    if state.is_running().await {
        state.stop().await;
    }
    keychain::clear_auth_token().await?;
    audit::audit(db, None, None, None, "clear_auth_token", audit::RESULT_ACCEPTED, None).await;
    Ok(())
}

/// Enable Remote Control: persist the flag and start the agent.
/// Refused while the `remote.remote_control` feature is off.
#[tauri::command]
pub async fn remote_enable(
    app: AppHandle,
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    broker_approvals: State<'_, BrokerApprovals>,
    state: State<'_, RemoteState>,
) -> Result<(), String> {
    state
        .enable(&app, db.inner(), registry.inner(), broker_approvals.inner())
        .await
}

/// Disable Remote Control: stop the agent and persist the flag.
#[tauri::command]
pub async fn remote_disable(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
) -> Result<(), String> {
    persist_disabled(db.inner()).await?;
    state.stop().await;
    Ok(())
}

/// Write `remote_enabled = "false"`, unless the feature is off: the agent cannot
/// run then, and the owner's stored choice waits for the feature to come back (a
/// stale window must not overwrite it).
async fn persist_disabled(db: &Db) -> Result<(), String> {
    if crate::features::is_on(db, remote::FEATURE).await {
        remote::set_setting(db, remote::KEY_ENABLED, "false").await?;
    }
    Ok(())
}

/// Start (or supersede) a per-session remote link for `run_id`. Mints a fresh
/// [`session::BoundSession`] and returns the [`LinkPayload`] the desktop encodes
/// as a QR / copy-link. The `link_secret` is never sent to the relay; on the
/// host it is stored only inside the Keychain session credential
/// ([`session_store::credential_of`]).
///
/// Superseding an existing session tears the old one down: its relay room is
/// queued for revoke and its persisted session credential deleted once the new
/// one is bound, so exactly ONE session is ever bound (single-session invariant).
#[tauri::command]
pub async fn remote_create_session_link(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
    run_id: Option<String>,
) -> Result<LinkPayload, String> {
    // Refused by the switch itself, not only because the agent cannot run without it.
    crate::features::require(db.inner(), remote::FEATURE).await?;
    let relay_url = remote::get_setting(db.inner(), remote::KEY_RELAY_URL)
        .await
        .ok_or_else(|| "remote_relay_url_missing: relay URL is not configured".to_string())?;
    if !state.is_running().await {
        return Err("enable Remote Control before starting a session".to_string());
    }
    // The controller drives the whole app; the run only picks where it lands.
    // Without one (paired from the sidebar), the most recently active run.
    let run_id = match run_id.filter(|r| !r.trim().is_empty()) {
        Some(r) => r,
        None => remote::agent::latest_run_id(db.inner())
            .await
            .ok_or_else(|| "start a session first: the controller opens on a run".to_string())?,
    };

    let bound = session::generate(&run_id)?;
    let link = LinkPayload {
        relay_url,
        host_fingerprint: bound.host_fingerprint.clone(),
        rendezvous_code: bound.rendezvous_code.clone(),
        run_id: run_id.clone(),
        link_secret: bound.link_secret.clone(),
    };
    *state.bound.lock().await = Some(bound);
    // Supersede any existing bound session: the agent switches its relay listen
    // to the new code (which drops the old code's room), and the old persisted
    // credential is deleted AFTER binding the new one, so a credential the agent
    // stores for the old session meanwhile cannot outlive it.
    session_store::forget().await;
    // Wake the agent so it announces the persistent rendezvous now.
    state.announce_signal.notify_one();
    state.connected.store(false, std::sync::atomic::Ordering::SeqCst);

    audit::audit(
        db.inner(),
        None,
        None,
        Some(&run_id),
        "create_session_link",
        audit::RESULT_ACCEPTED,
        None,
    )
    .await;
    Ok(link)
}

/// End the current remote session: close the relay room, delete the persisted
/// session credential, and clear the bound session. Fails, with Revoke all's
/// error, when the credential could not be deleted: the old token may still
/// open the gate.
#[tauri::command]
pub async fn remote_end_session(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
) -> Result<(), String> {
    let ended = end_session(db.inner(), state.inner()).await;
    // The one row of this action (Revoke all writes its own instead).
    let (result, reason) = end_session_audit(ended.forgotten);
    audit::audit(db.inner(), None, None, ended.run_id.as_deref(), "end_session", result, reason).await;
    crate::remote::revoke::not_forgotten_error(ended.forgotten).map_or(Ok(()), Err)
}

/// The step that failed when the stored credential could not be deleted, as the audit reason.
pub(crate) const STORED_SESSION_KEPT: &str = "delete_stored_session";

/// The audit result and reason of ending a session on its own: the failed step's name only, never
/// its error.
fn end_session_audit(forgotten: bool) -> (&'static str, Option<&'static str>) {
    if forgotten {
        (audit::RESULT_ACCEPTED, None)
    } else {
        (audit::RESULT_REJECTED, Some(STORED_SESSION_KEPT))
    }
}

/// What ending the session did.
pub(crate) struct SessionEnd {
    /// `false` when the stored credential could not be deleted.
    pub forgotten: bool,
    /// The run of the session that was bound, if any.
    pub run_id: Option<String>,
}

/// The body of [`remote_end_session`], callable without Tauri state (Revoke all reuses it). Writes no
/// audit row: each caller writes the one row of its own action.
pub(crate) async fn end_session(db: &Db, state: &RemoteState) -> SessionEnd {
    let mut ended = end_bound_session(db, state).await;
    // The stored credential (and, for Revoke all, the password) is gone by now. A password login or
    // a rehydrate that read its secret before this count binds only while the count is unchanged,
    // checked under `bound`: after this line it gives up, and what it bound before is ended below.
    state.revoke_epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let rebound = state.bound.lock().await.is_some();
    if rebound {
        let again = end_bound_session(db, state).await;
        ended.forgotten &= again.forgotten;
        ended.run_id = ended.run_id.or(again.run_id);
    }
    ended
}

/// Ends whatever is bound once: [`end_session`] runs it again for a session bound meanwhile.
async fn end_bound_session(db: &Db, state: &RemoteState) -> SessionEnd {
    let bound = state.bound.lock().await.take();
    let secret = match bound.as_ref() {
        Some(b) => Some(b.session_secret.clone()),
        None => session_store::load().await.map(|c| c.session_secret),
    };
    let run_id = bound.map(|b| b.run_id);
    // Before the DB wait: with nothing bound, the agent's next connect rehydrates whatever credential
    // is still stored, and would bring this session back.
    let forgotten = session_store::forget().await;
    // The devices that subscribed through this session stop being notified.
    if let Some(secret) = secret {
        crate::remote::push::forget_session(db, &secret).await;
    }
    // The agent sees no bound session and revokes its relay listen + room.
    state.announce_signal.notify_one();
    state.subscriptions.lock().await.clear();
    *state.focus_run_id.lock().await = None;
    state
        .connected
        .store(false, std::sync::atomic::Ordering::SeqCst);
    SessionEnd { forgotten, run_id }
}

/// The current pairing OTP for a run, surfaced on demand (so the desktop can
/// re-show the code without waiting for a controller to (re)join).
#[derive(Debug, Serialize)]
pub struct OtpReveal {
    /// The 6-digit code the controller must enter.
    pub otp: String,
    /// Absolute expiry (Unix seconds) of this code.
    pub otp_expires_at: u64,
    /// Remaining OTP attempts before the code is burned.
    pub attempts_left: u8,
}

/// Reveal (minting if none is live) the pairing OTP for the current session, so
/// the Host UI can show it on demand instead of only when a controller joins. A
/// live code is reused so it matches what a controller will actually need.
///
/// The code belongs to the SESSION, not to a run — a paired device can drive any
/// run — so this is not scoped by run id. Returns `None` when nothing is bound.
#[tauri::command]
pub async fn remote_reveal_otp(state: State<'_, RemoteState>) -> Result<Option<OtpReveal>, String> {
    use std::time::{Instant, SystemTime, UNIX_EPOCH};
    let mut bound = state.bound.lock().await;
    let Some(b) = bound.as_mut() else {
        return Ok(None);
    };
    let now = Instant::now();
    b.ensure_otp(now);
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(Some(OtpReveal {
        otp: b.otp.clone(),
        otp_expires_at: now_unix + b.otp_remaining_secs(now),
        attempts_left: b.otp_attempts_left,
    }))
}

/// Sign every controller out of the session: rotate the bound session's
/// reconnect secret (in memory and in the persisted credential) so a stored
/// session token no longer opens the gate. Its holder has to sign in again with
/// the OTP or the master password, which hands out the new token. A controller
/// attached right now keeps its live room until it is kicked or reconnects.
///
/// Only the rotation holds `bound`; the Keychain is read and written after it
/// (see [`session_store`]), so a credential stored meanwhile is still rotated.
async fn sign_out_controllers(state: &RemoteState) {
    if let Some(b) = state.bound.lock().await.as_mut() {
        b.rotate_session_secret();
    }
    let Some(cred) = session_store::load().await else { return };
    let cred = session::rotated_credential(cred, state.bound.lock().await.as_ref());
    // Failing to persist must not leave the old secret resumable.
    if !session_store::persist(cred).await {
        session_store::forget().await;
    }
}

/// Set (or clear) the owner's remote master password. An empty string clears it
/// (falls back to the per-join OTP). Stored in the Keychain, never in SQLite.
///
/// Also signs every controller out (see [`sign_out_controllers`]): a session
/// token obtained with the old password must not outlive it. The controller
/// attached now (possibly the one making this change) keeps working until it
/// reconnects, then signs in with the new password.
#[tauri::command]
pub async fn remote_set_master_password(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
    password: String,
) -> Result<(), String> {
    // Clearing stays open while the feature is off: it removes a secret.
    if !password.trim().is_empty() {
        remote::require_feature(db.inner()).await?;
    }
    keychain::set_master_password(password.clone()).await?;
    sign_out_controllers(state.inner()).await;
    // Password login is available exactly while a master password is set.
    state.announce_signal.notify_one();
    let action = if password.trim().is_empty() {
        "clear_master_password"
    } else {
        "set_master_password"
    };
    audit::audit(db.inner(), None, None, None, action, audit::RESULT_ACCEPTED, None).await;
    Ok(())
}

/// Name this device (or clear the name with an empty string). The alias picks
/// the password-login code (`puppeteer-login-v1/<alias>`), so a controller can tell
/// several hosts on one relay apart.
#[tauri::command]
pub async fn remote_set_device_alias(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
    alias: String,
) -> Result<(), String> {
    remote::require_feature(db.inner()).await?;
    let alias = alias.trim();
    if !remote::login::valid_alias(alias) {
        return Err(format!(
            "invalid device name: use up to {} lowercase letters, digits or '-'",
            remote::login::MAX_ALIAS_LEN
        ));
    }
    remote::set_setting(db.inner(), remote::KEY_DEVICE_ALIAS, alias).await?;
    // The agent re-arms the login slot on the new code.
    state.announce_signal.notify_one();
    Ok(())
}

/// Kill switch: disconnect AND sign out the Controller currently attached.
/// The session token it holds is rotated away first, so it cannot re-join on
/// its own; it has to sign in again with the OTP or the master password. To
/// keep it out for good the owner changes the master password (or ends the
/// session).
#[tauri::command]
pub async fn remote_kick_controller(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
) -> Result<(), String> {
    // The signed-out session's phones stop being notified (they subscribe
    // again after signing back in).
    let secret = state.bound.lock().await.as_ref().map(|b| b.session_secret.clone());
    if let Some(secret) = secret {
        crate::remote::push::forget_session(db.inner(), &secret).await;
    }
    // Rotate before cutting the room, so a fast re-join already meets the new
    // secret. Done even when nobody is attached right now (e.g. a controller
    // mid-reconnect): the owner asked for it to be signed out.
    sign_out_controllers(state.inner()).await;
    let attached = state.connected.load(std::sync::atomic::Ordering::SeqCst);
    // Nothing to cut: don't leave a stored permit that would kick the next
    // Controller to join.
    if attached && state.is_running().await {
        state.kick_signal.notify_one();
    }
    audit::audit(db.inner(), None, None, None, "kick_controller", audit::RESULT_ACCEPTED, None).await;
    Ok(())
}

/// Read the audit log. `limit` defaults to 200 when None/<=0.
#[tauri::command]
pub async fn remote_get_audit(
    db: State<'_, Db>,
    limit: Option<i64>,
) -> Result<Vec<AuditEntry>, String> {
    let limit = limit.filter(|n| *n > 0).unwrap_or(200);
    audit::list_audit(db.inner(), limit).await
}

/// Purge the entire audit log (owner-initiated). Returns the number of entries
/// removed so the UI can confirm. Destructive and irreversible — the frontend
/// gates this behind an explicit confirmation.
#[tauri::command]
pub async fn remote_clear_audit(db: State<'_, Db>) -> Result<u64, String> {
    audit::clear_audit(db.inner()).await
}

/// Current Remote Control status for the UI badge.
#[tauri::command]
pub async fn remote_status(
    db: State<'_, Db>,
    state: State<'_, RemoteState>,
) -> Result<RemoteStatus, String> {
    // Not the stored `remote_enabled` alone: with the feature off it would light the
    // sidebar indicator as "on, not running".
    let enabled = remote::agent_wanted(db.inner()).await;
    let relay_url = remote::get_setting(db.inner(), remote::KEY_RELAY_URL)
        .await
        .unwrap_or_default();
    let device_id = remote::get_setting(db.inner(), remote::KEY_DEVICE_ID).await;
    let device_alias = remote::device_alias(db.inner()).await;
    let (bound_run_id, session_authenticated) = {
        let bound = state.bound.lock().await;
        match bound.as_ref() {
            Some(b) => (Some(b.run_id.clone()), b.authenticated),
            None => (None, false),
        }
    };
    let session_idle_expires_at = session_store::load().await.map(|s| s.idle_expires_at);
    // Only meaningful while a controller is actually attached; a stale focus
    // from a closed session would make the desktop mark the wrong run as live.
    let (focus_run_id, subscribed_run_ids) = if session_authenticated {
        let mut subs: Vec<String> = state.subscriptions.lock().await.iter().cloned().collect();
        subs.sort();
        (state.focus_run_id.lock().await.clone(), subs)
    } else {
        (None, Vec::new())
    };
    Ok(RemoteStatus {
        enabled,
        running: state.is_running().await,
        connected: state.connected.load(std::sync::atomic::Ordering::SeqCst),
        reconnecting: state.reconnecting.load(std::sync::atomic::Ordering::SeqCst),
        relay_url,
        has_auth_token: keychain::has_auth_token().await,
        has_master_password: keychain::has_master_password().await,
        has_login_salt: remote::login::stored_salt(db.inner()).await.is_some(),
        login_legacy_salt: remote::login::legacy_salt_accepted(db.inner()).await,
        login_slot_taken: remote::relay_proof::LOGIN_SLOT_TAKEN.load(std::sync::atomic::Ordering::SeqCst),
        keep_awake: remote::keep_awake_on(db.inner()).await,
        device_id,
        device_alias,
        bound_run_id,
        focus_run_id,
        subscribed_run_ids,
        session_authenticated,
        session_idle_expires_at,
    })
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
