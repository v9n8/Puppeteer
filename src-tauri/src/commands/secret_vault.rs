//! Tauri commands of the secret notes vault (`crate::secret_vault`).
//!
//! Secret notes window and the main window only: every command refuses any other
//! webview, such as the windows that render agent output. None is reachable from
//! the phone Controller.
//! Argon2id runs on the blocking pool; password attempts are serialized
//! so parallel calls cannot slip past the backoff. Changes emit `SECRET_VAULT_EVENT` so
//! the other windows refresh; it carries no note data. Every read or change of the
//! notes also brings the public deadline reminders in line (`note_reminder_public`).

use crate::db::Db;
use crate::note_work::{NoteWork, NoteWorkPatch};
use crate::secret_vault::{self as vault, SecretNoteMeta, VaultData, DEFAULT_KDF};
use crate::secrets::with_vault;
use serde::Serialize;
use sqlx::Row;
use tauri::{AppHandle, Emitter, State, Webview};

pub const SECRET_VAULT_EVENT: &str = "secret-vault://changed";

/// Every command that opens the vault is refused while it is off
/// (`features::require`). `secret_vault_status` and `secret_vault_lock` are
/// not: the owner can still see and lock a vault left open.
pub const FEATURE: &str = "productivity.secret_vault";

/// Setting holding the auto-lock time in minutes (backup-portable).
pub const AUTO_LOCK_SETTING: &str = "secret_vault.auto_lock_minutes";
/// Menu of the UI: src/lib/secretVaultTimers.ts. The command accepts any value in between.
const AUTO_LOCK_MIN_MAX: std::ops::RangeInclusive<u32> = 1..=60;

/// Minutes in the setting, else (missing, not a number, out of range) the default.
fn parse_auto_lock_minutes(raw: Option<&str>) -> u64 {
    raw.and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|m| AUTO_LOCK_MIN_MAX.contains(m))
        .map_or(vault::DEFAULT_AUTO_LOCK_SECS, |m| u64::from(m) * 60)
}

/// Read the setting and make it the idle time in use. Also run on every status
/// read, so a restored backup takes effect without a restart.
async fn apply_auto_lock(db: &Db) -> u64 {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(AUTO_LOCK_SETTING)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    let secs = parse_auto_lock_minutes(raw.as_deref());
    vault::set_auto_lock_secs(secs);
    secs
}

/// The main window, where the vault can also be a screen (V3-41).
const MAIN_WINDOW: &str = "main";
/// The Notes window (`SECRET_NOTES_WINDOW_LABEL` in src/lib/secretNotesWindow.ts): the one
/// own window of the Notes screen, regular and secret notes. It kept the Secret notes window's
/// label, so the allowlist still names one own window (NT-06).
const SECRET_NOTES_WINDOW: &str = "secret-notes";

fn allowed(label: &str) -> bool {
    label == SECRET_NOTES_WINDOW || label == MAIN_WINDOW
}

pub(super) fn local_only(webview: &Webview) -> Result<(), String> {
    if !allowed(webview.label()) {
        return Err("remote_denied".into());
    }
    Ok(())
}

/// One password check at a time (unlock, merge, change password).
static PASSWORD_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Deadline reminders keep the secret notes' ids and work fields; a locked vault keeps
/// the last copy (`None`).
fn refresh_reminders() -> Option<Vec<SecretNoteMeta>> {
    if let Ok(metas) = unlocked(false, |d, dek| vault::list(d, dek)) {
        super::note_reminders::refresh_secret(&metas);
        return Some(metas);
    }
    None
}

/// The vault locked or changed without a note change: refresh the reminders and the windows.
fn changed(app: &AppHandle) {
    refresh_reminders();
    let _ = app.emit(SECRET_VAULT_EVENT, ());
}

/// [`changed`] after the notes may have changed: the public deadline reminders are
/// brought in line first, so the windows refresh after the table.
pub(super) async fn changed_synced(app: &AppHandle, db: &Db) {
    if let Some(metas) = refresh_reminders() {
        super::note_reminder_public::sync(db, &metas).await;
    }
    let _ = app.emit(SECRET_VAULT_EVENT, ());
}

fn current_id(data: &VaultData) -> Option<String> {
    data.header.as_ref().map(|h| h.vault_id.clone())
}

/// Read the vault, and the DEK of its current header (else `vault_locked`).
pub(super) fn unlocked<R>(write: bool, f: impl FnOnce(&mut VaultData, &[u8; 32]) -> Result<R, String>) -> Result<R, String> {
    with_vault(write, |data| {
        let dek = vault::session_dek(current_id(data).as_deref())?;
        f(data, &dek)
    })
}

async fn blocking<R: Send + 'static>(f: impl FnOnce() -> Result<R, String> + Send + 'static) -> Result<R, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[derive(Debug, Serialize)]
pub struct VaultStatus {
    pub exists: bool,
    pub unlocked: bool,
    /// Notes of the current vault.
    pub note_count: usize,
    /// Notes of an older vault (from an import), mergeable with its password.
    pub legacy_count: usize,
    /// Notes whose vault header this device does not have.
    pub pending_count: usize,
    pub has_recovery: bool,
    pub auto_lock_secs: u64,
}

#[tauri::command]
pub async fn secret_vault_status(webview: Webview, db: State<'_, Db>) -> Result<VaultStatus, String> {
    local_only(&webview)?;
    let auto_lock_secs = apply_auto_lock(db.inner()).await;
    let status = with_vault(false, |data| {
        let id = current_id(data);
        Ok(VaultStatus {
            exists: id.is_some(),
            unlocked: vault::is_unlocked(id.as_deref()),
            note_count: data.notes.values().filter(|n| Some(&n.vault_id) == id.as_ref()).count(),
            legacy_count: data.legacy_count(),
            pending_count: data.pending_count(),
            has_recovery: data.header.as_ref().is_some_and(|h| h.recovery_wrapped.is_some()),
            auto_lock_secs,
        })
    })?;
    // No vault on this device: no public deadline reminder is left behind.
    super::note_reminder_public::forget_without_vault(db.inner(), Some(status.exists)).await;
    Ok(status)
}

/// Choose how long an unlocked vault may sit idle before it locks (1 to 60 minutes).
#[tauri::command]
pub async fn secret_vault_set_auto_lock(webview: Webview, db: State<'_, Db>, minutes: u32) -> Result<u64, String> {
    local_only(&webview)?;
    if !AUTO_LOCK_MIN_MAX.contains(&minutes) {
        return Err("invalid_auto_lock".into());
    }
    crate::commands::settings::set_setting(db.inner(), AUTO_LOCK_SETTING, &minutes.to_string()).await?;
    let secs = u64::from(minutes) * 60;
    vault::set_auto_lock_secs(secs);
    Ok(secs)
}

/// Create the vault (unlocked) and return the recovery key, shown once.
#[tauri::command]
pub async fn secret_vault_setup(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    password: String,
) -> Result<String, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    if with_vault(false, |d| Ok(d.header.is_some()))? {
        return Err(vault::E_EXISTS.into());
    }
    let (header, dek, recovery) = blocking(move || vault::new_header(&password, DEFAULT_KDF)).await?;
    let id = header.vault_id.clone();
    with_vault(true, move |d| {
        if d.header.is_some() {
            return Err(vault::E_EXISTS.to_string());
        }
        d.header = Some(header);
        Ok(())
    })?;
    vault::set_unlocked(&id, dek, false);
    changed_synced(&app, db.inner()).await;
    Ok(recovery)
}

async fn unlock_with(
    app: &AppHandle,
    db: &Db,
    secret: String,
    via_recovery: bool,
    open: fn(&vault::VaultHeader, &str) -> Result<zeroize::Zeroizing<[u8; 32]>, String>,
) -> Result<(), String> {
    let _gate = PASSWORD_GATE.lock().await;
    vault::check_throttle()?;
    let header = with_vault(false, |d| d.header.clone().ok_or_else(|| vault::E_MISSING.to_string()))?;
    let id = header.vault_id.clone();
    let result = blocking(move || open(&header, &secret)).await;
    vault::record_attempt(result.is_ok());
    vault::set_unlocked(&id, result?, via_recovery);
    changed_synced(app, db).await;
    Ok(())
}

#[tauri::command]
pub async fn secret_vault_unlock(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    password: String,
) -> Result<(), String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlock_with(&app, db.inner(), password, false, vault::unwrap_password).await
}

/// Unlock with the recovery key (then set a new password).
#[tauri::command]
pub async fn secret_vault_unlock_recovery(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    recovery_key: String,
) -> Result<(), String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlock_with(&app, db.inner(), recovery_key, true, vault::unwrap_recovery).await
}

#[tauri::command]
pub async fn secret_vault_lock(app: AppHandle, webview: Webview) -> Result<(), String> {
    local_only(&webview)?;
    vault::lock();
    changed(&app);
    Ok(())
}

/// The user is active in the unlocked vault (typing in the editor): push the
/// idle lock back. `vault_locked` when it already locked.
#[tauri::command]
pub async fn secret_vault_touch(webview: Webview, db: State<'_, Db>) -> Result<(), String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlocked(false, |_, _| Ok(()))
}

/// New vault password (vault unlocked): rotates to a new vault (id, DEK,
/// recovery key) so the old password, header and recovery key open nothing
/// current. Needs the current password, unless the vault was opened with the
/// recovery key. Resolves to the new recovery key, to show once.
#[tauri::command]
pub async fn secret_vault_change_password(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    current_password: Option<String>,
    password: String,
) -> Result<String, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let _gate = PASSWORD_GATE.lock().await;
    let header = unlocked(false, |d, _| d.header.clone().ok_or_else(|| vault::E_MISSING.to_string()))?;
    if !vault::unlocked_via_recovery() {
        vault::check_throttle()?;
        let current = current_password.unwrap_or_default();
        let h = header.clone();
        let check = blocking(move || vault::unwrap_password(&h, &current).map(|_| ())).await;
        vault::record_attempt(check.is_ok());
        check?;
    }
    let id = header.vault_id;
    let (new_id, dek, recovery) = blocking(move || {
        with_vault(true, |d| {
            // Replaced meanwhile (backup import): start over from the newer vault.
            if current_id(d).as_deref() != Some(id.as_str()) {
                return Err(vault::E_LOCKED.to_string());
            }
            let dek = vault::session_dek(Some(&id))?;
            let (new_dek, recovery) = vault::rotate(d, &dek, &password, DEFAULT_KDF)?;
            Ok((current_id(d).unwrap_or_default(), new_dek, recovery))
        })
    })
    .await?;
    vault::set_unlocked(&new_id, dek, false);
    changed_synced(&app, db.inner()).await;
    Ok(recovery)
}

/// Merge the notes of older vaults `password` opens into the current one.
#[tauri::command]
pub async fn secret_vault_merge_old(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    password: String,
) -> Result<usize, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let _gate = PASSWORD_GATE.lock().await;
    vault::check_throttle()?;
    let (mut data, dek) = unlocked(false, |d, dek| Ok((d.clone(), zeroize::Zeroizing::new(*dek))))?;
    let before = current_id(&data);
    let (data, merged) = blocking(move || {
        let r = vault::merge_old(&mut data, &dek, &password);
        vault::record_attempt(r.is_ok());
        Ok((data, r?))
    })
    .await?;
    with_vault(true, move |d| {
        if current_id(d) != before {
            return Err(vault::E_LOCKED.to_string());
        }
        // Keep notes changed meanwhile; take the re-sealed ones.
        for (id, note) in data.notes {
            if d.notes.get(&id).is_some_and(|n| n.updated_at == note.updated_at) {
                d.notes.insert(id, note);
            }
        }
        d.drop_unused_old_headers();
        Ok(())
    })?;
    changed_synced(&app, db.inner()).await;
    Ok(merged)
}

#[tauri::command]
pub async fn secret_notes_list(webview: Webview, db: State<'_, Db>) -> Result<Vec<SecretNoteMeta>, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let metas = unlocked(false, |d, dek| vault::list(d, dek))?;
    super::note_reminders::refresh_secret(&metas);
    super::note_reminder_public::sync(db.inner(), &metas).await;
    Ok(metas)
}

#[tauri::command]
pub async fn secret_note_reveal(webview: Webview, db: State<'_, Db>, id: String) -> Result<String, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlocked(false, |d, dek| vault::reveal(d, dek, &id))
}

/// Copy a note's content to the clipboard; cleared after `CLIPBOARD_CLEAR`
/// unless something else was copied meanwhile. The content never reaches the
/// webview. Returns the delay in seconds.
#[tauri::command]
pub async fn secret_note_copy(webview: Webview, db: State<'_, Db>, id: String) -> Result<u64, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let content = zeroize::Zeroizing::new(unlocked(false, |d, dek| vault::reveal(d, dek, &id))?);
    let count = vault::clipboard_put(&content)?;
    vault::clipboard_remember(count);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(vault::CLIPBOARD_CLEAR).await;
        vault::clipboard_clear_if(count);
    });
    Ok(vault::CLIPBOARD_CLEAR.as_secs())
}

#[tauri::command]
pub async fn secret_note_create(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    title: String,
    content: String,
    project_id: Option<String>,
    fields: Option<NoteWork>,
    public_reminder: Option<bool>,
) -> Result<SecretNoteMeta, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let work = fields.unwrap_or_default();
    // One Keychain write: the flag is set in the same pass that creates the note.
    let m = unlocked(true, |d, dek| {
        let m = vault::create(d, dek, &title, &content, project_id, work)?;
        if public_reminder == Some(true) { vault::set_public_reminder(d, dek, &m.id, true) } else { Ok(m) }
    })?;
    changed_synced(&app, db.inner()).await;
    Ok(m)
}

#[tauri::command]
pub async fn secret_note_update(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    id: String,
    title: String,
    content: String,
) -> Result<SecretNoteMeta, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let m = unlocked(true, |d, dek| vault::update(d, dek, &id, &title, &content))?;
    changed_synced(&app, db.inner()).await;
    Ok(m)
}

/// Set a note's deadline, priority or status (`patch`: absent = keep, null =
/// clear) without revealing it. Same reach as [`secret_note_update`].
#[tauri::command]
pub async fn secret_note_set_fields(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    id: String,
    patch: NoteWorkPatch,
) -> Result<SecretNoteMeta, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    let m = unlocked(true, |d, dek| vault::set_fields(d, dek, &id, &patch))?;
    changed_synced(&app, db.inner()).await;
    Ok(m)
}

#[tauri::command]
pub async fn secret_note_set_project(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    id: String,
    project_id: Option<String>,
) -> Result<(), String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlocked(true, |d, _| vault::set_project(d, &id, project_id))?;
    changed_synced(&app, db.inner()).await;
    Ok(())
}

#[tauri::command]
pub async fn secret_note_delete(app: AppHandle, webview: Webview, db: State<'_, Db>, id: String) -> Result<(), String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlocked(true, |d, _| vault::delete(d, &id))?;
    changed_synced(&app, db.inner()).await;
    Ok(())
}

#[tauri::command]
pub async fn secret_notes_reorder(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    ids: Vec<String>,
) -> Result<(), String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    unlocked(true, |d, _| vault::reorder(d, &ids))?;
    changed_synced(&app, db.inner()).await;
    Ok(())
}

/// Turn a regular note into a secret one: seal it into the vault, then delete
/// the row (and its session links). Text an agent already read stays in
/// those sessions' logs; the UI says so.
#[tauri::command]
pub async fn secret_note_from_note(
    app: AppHandle,
    webview: Webview,
    db: State<'_, Db>,
    note_id: String,
) -> Result<SecretNoteMeta, String> {
    local_only(&webview)?;
    crate::features::require(db.inner(), FEATURE).await?;
    // Before sealing: a refused `delete_note` below would leave the note in both places.
    crate::features::require(db.inner(), crate::commands::notes::FEATURE).await?;
    let m = move_note_to_vault(db.inner(), &note_id, |title, content, project_id, work| {
        unlocked(true, |d, dek| vault::create(d, dek, title, content, project_id, work))
    })
    .await?;
    changed_synced(&app, db.inner()).await;
    let _ = app.emit("item:changed", serde_json::json!({ "kind": "note" }));
    Ok(m)
}

/// Seals regular note `note_id` through `seal` — title, content, project and its work
/// fields (deadline, priority, status) — then deletes the row and its session links.
/// Apart from the command so a test can run it with a vault of its own.
async fn move_note_to_vault(
    db: &Db,
    note_id: &str,
    seal: impl FnOnce(&str, &str, Option<String>, NoteWork) -> Result<SecretNoteMeta, String>,
) -> Result<SecretNoteMeta, String> {
    let row = sqlx::query(
        "SELECT title, content, project_id, due_date, due_time, priority, status FROM notes WHERE id = ?",
    )
    .bind(note_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| vault::E_NOT_FOUND.to_string())?;
    let title: String = row.get("title");
    let content: String = row.get("content");
    let m = seal(&title, &content, row.get("project_id"), NoteWork::from_row(&row))?;
    // The caller checked the notes feature before sealing.
    crate::commands::notes::delete_note_inner(db, note_id).await?;
    checkpoint_after_make_secret(db, note_id).await;
    Ok(m)
}

/// Copies the WAL into `data.db` and empties it, so the deleted note's frames do not linger in
/// `data.db-wal` (`secure_delete` zeroes the freed space in the pages). The note is already sealed
/// and gone, so a busy or failed checkpoint only warns: SQLite's next checkpoint overwrites it.
async fn checkpoint_after_make_secret(db: &Db, note_id: &str) {
    let reason = match sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").fetch_one(db).await {
        Ok(row) if row.get::<i64, _>(0) == 0 => return,
        Ok(_) => "busy: another connection is still reading".to_string(),
        Err(e) => e.to_string(),
    };
    tracing::warn!(note_id, %reason, "make secret: WAL checkpoint did not complete");
}

/// `features::apply` hook: switching the vault off (or its module) locks a
/// vault left open, so nothing stays readable behind a hidden window.
pub fn on_features_changed(app: &AppHandle, change: &crate::features::apply::Change<'_>) {
    if should_lock(change) && vault::lock_if_unlocked() {
        changed(app);
    }
}

fn should_lock(change: &crate::features::apply::Change<'_>) -> bool {
    !crate::features::effective(change.after, FEATURE)
}

/// Lock the vault once idle for the auto-lock time, while the screen is locked, and
/// after the machine slept (a tick that comes much later than due, by wall
/// clock: the monotonic timer stops while asleep).
pub fn spawn_auto_lock(app: AppHandle) {
    const TICK: std::time::Duration = std::time::Duration::from_secs(15);
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        let mut last = std::time::SystemTime::now();
        loop {
            tick.tick().await;
            let now = std::time::SystemTime::now();
            let slept = now.duration_since(last).map_or(true, |gap| gap > TICK * 4);
            last = now;
            // The lock-state query blocks (WTS, D-Bus): keep it off the async workers.
            let locked = if slept || tokio::task::spawn_blocking(vault::screen_locked).await.unwrap_or(false) {
                vault::lock_if_unlocked()
            } else {
                vault::lock_if_idle()
            };
            if locked {
                // The reminder refresh reads the vault (Keychain): off the async workers too.
                let app = app.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || changed(&app)).await {
                    tracing::warn!(event = "secret_vault_auto_lock_refresh_failed", error = %e);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_notes_window_and_main_are_allowed() {
        assert!(allowed(SECRET_NOTES_WINDOW));
        // The main window (V3-41).
        assert!(allowed(MAIN_WINDOW));
        // `item-list-note` was the old Notes window (NT-06): gone, and refused like any other.
        // The `remote-*` labels belonged to the removed remote desktop.
        for label in ["item-list-note", "remote-item-list-note", "remote-main", "main-2", "session-main", "remote-secret-notes", "session-1", "item-create"] {
            assert!(!allowed(label), "{label} must be refused");
        }
    }

    #[test]
    fn auto_lock_setting_falls_back_to_five_minutes() {
        assert_eq!(parse_auto_lock_minutes(Some("1")), 60);
        assert_eq!(parse_auto_lock_minutes(Some(" 30 ")), 30 * 60);
        for bad in [None, Some(""), Some("0"), Some("61"), Some("-5"), Some("abc"), Some("1.5")] {
            assert_eq!(parse_auto_lock_minutes(bad), 300, "{bad:?}");
        }
    }

    #[test]
    fn switching_the_vault_off_locks_it() {
        use crate::features::{apply::Change, resolve};
        let tree = |pairs: &[(&str, &str)]| {
            resolve(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
        };
        let on = tree(&[("feature.security.secret_vault", "true")]);
        let prop_off = tree(&[]);
        let module_off = tree(&[("feature.security.secret_vault", "true"), ("feature.productivity", "false")]);
        assert!(!should_lock(&Change { before: &on, after: &on }));
        assert!(should_lock(&Change { before: &on, after: &prop_off }));
        assert!(should_lock(&Change { before: &on, after: &module_off }));
    }

    #[test]
    fn every_vault_command_has_the_same_reach() {
        // One allowlist for all: no command lets an extra window through (NT-06 dropped
        // Make secret's exception for the old Notes window).
        let src = include_str!("secret_vault.rs");
        assert!(command_body("secret_note_from_note").contains("local_only(&webview)?;"));
        assert!(!src.contains(&["local_only", "_or("].concat()));
        assert!(!src.contains(&["\"item-list", "-note\";"].concat()));
    }

    /// The body of command `name` in this file, up to the next command.
    fn command_body(name: &str) -> &'static str {
        let src = include_str!("secret_vault.rs");
        let start = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("{name} not found"));
        let body = &src[start..];
        &body[..body.find("#[tauri::command]").unwrap_or(body.len())]
    }

    /// The auto-lock loop is an `async move` block the Keychain guard cannot see into.
    #[test]
    fn the_auto_lock_refreshes_off_the_async_workers() {
        let src = include_str!("secret_vault.rs").replace("\r\n", "\n");
        let start = src.find("pub fn spawn_auto_lock(").expect("spawn_auto_lock is gone");
        let body = &src[start..start + src[start..].find("\n}\n").expect("end of spawn_auto_lock")];
        assert!(body.contains("spawn_blocking(move || changed(&app))"), "{body}");
        assert_eq!(body.matches("changed(&app)").count(), 1, "{body}");
    }

    #[test]
    fn set_fields_has_the_reach_of_update() {
        // Main and the Secret notes window; no other webview.
        let body = command_body("secret_note_set_fields");
        assert!(body.contains("local_only(&webview)?;"), "{body}");
        for label in [MAIN_WINDOW, SECRET_NOTES_WINDOW] {
            assert!(allowed(label), "{label}");
        }
        for label in ["item-list-note", "remote-main", "remote-secret-notes", "session-1", "item-create"] {
            assert!(!allowed(label), "{label} must be refused");
        }
    }

    #[test]
    fn set_fields_checks_the_feature_and_the_lock_first() {
        // `unlocked` answers `vault_locked` without the session DEK; the feature check comes before it.
        let body = command_body("secret_note_set_fields");
        let feature = body.find("features::require(db.inner(), FEATURE)").expect("feature check");
        let open = body.find("unlocked(true,").expect("unlocked write");
        assert!(feature < open, "{body}");
        assert!(body.contains("vault::set_fields(") && body.contains("changed_synced(&app, db.inner())"), "{body}");
    }

    #[tokio::test]
    async fn make_secret_keeps_the_work_fields_and_removes_the_note() {
        use crate::commands::notes::{add_note_inner, set_note_fields_inner};
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let n = add_note_inner(&db, "Ship", "release notes", Some("p1".into()), None).await.unwrap();
        let patch: NoteWorkPatch = serde_json::from_str(
            r#"{"due_date": "2026-12-10", "due_time": "17:30", "priority": 1, "status": "in_progress"}"#,
        )
        .unwrap();
        let note = set_note_fields_inner(&db, &n.id, &patch).await.unwrap();

        let cheap = vault::KdfParams { opslimit: 1, memlimit: 64 * 1024 };
        let (header, dek, _) = vault::new_header("correct horse", cheap).unwrap();
        let mut data = VaultData { header: Some(header), ..Default::default() };
        let m = move_note_to_vault(&db, &n.id, |title, content, project_id, work| {
            vault::create(&mut data, &dek, title, content, project_id, work)
        })
        .await
        .unwrap();

        assert_eq!(m.work, note.work);
        assert!(!m.public_reminder, "a note made secret has no public deadline reminder");
        assert_eq!(m.work.due_date.as_deref(), Some("2026-12-10"));
        assert_eq!(m.work.due_time.as_deref(), Some("17:30"));
        assert_eq!(m.work.priority, Some(1));
        assert_eq!(m.work.status.as_deref(), Some("in_progress"));
        assert_eq!((m.title.as_str(), m.project_id.as_deref()), ("Ship", Some("p1")));
        assert_eq!(vault::list(&data, &dek).unwrap()[0].work, note.work);
        assert_eq!(vault::reveal(&data, &dek, &m.id).unwrap(), "release notes");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes WHERE id = ?")
            .bind(&n.id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, 0, "the regular note is gone");
    }

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-make-secret-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn make_secret(db: &Db, note_id: &str) -> Result<SecretNoteMeta, String> {
        let cheap = vault::KdfParams { opslimit: 1, memlimit: 64 * 1024 };
        let (header, dek, _) = vault::new_header("correct horse", cheap).unwrap();
        let mut data = VaultData { header: Some(header), ..Default::default() };
        move_note_to_vault(db, note_id, |title, content, project_id, work| {
            vault::create(&mut data, &dek, title, content, project_id, work)
        })
        .await
    }

    fn contains(haystack: &[u8], needle: &str) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[tokio::test]
    async fn make_secret_leaves_no_plaintext_in_the_db_files() {
        use crate::commands::notes::{add_note_inner, update_note_inner};
        let dir = temp_dir();
        let path = dir.join("data.db");
        let db = crate::db::init_db(&path).await.unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (title, draft, body) = (format!("TITLE{id}"), format!("DRAFT{id}"), format!("BODY{id}"));
        // Past one 4 KB page, so the final text sits in overflow pages.
        let content = format!("{body} {} {body}", "filler ".repeat(1500));
        let n = add_note_inner(&db, &title, &draft, None, None).await.unwrap();
        update_note_inner(&db, &n.id, &title, &content).await.unwrap();

        make_secret(&db, &n.id).await.unwrap();

        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend(std::fs::read(dir.join("data.db-wal")).unwrap_or_default());
        for marker in [&title, &draft, &body] {
            assert!(!contains(&bytes, marker), "{marker} is still in the database files");
        }
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn make_secret_survives_a_blocked_checkpoint() {
        use crate::commands::notes::add_note_inner;
        let dir = temp_dir();
        let path = dir.join("data.db");
        let opts = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .busy_timeout(std::time::Duration::from_millis(50));
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(2).connect_with(opts).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let n = add_note_inner(&db, "Keys", "hunter2", None, None).await.unwrap();

        // An open read transaction pins the WAL, so TRUNCATE cannot finish.
        let mut reader = db.acquire().await.unwrap();
        sqlx::query("BEGIN").execute(&mut *reader).await.unwrap();
        sqlx::query("SELECT COUNT(*) FROM notes").fetch_one(&mut *reader).await.unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(10), make_secret(&db, &n.id))
            .await
            .expect("a blocked checkpoint must not hang the move")
            .expect("a blocked checkpoint must not fail the move");

        let wal = std::fs::metadata(dir.join("data.db-wal")).map(|m| m.len()).unwrap_or(0);
        assert!(wal > 0, "the checkpoint was not blocked, so this test proves nothing");
        sqlx::query("COMMIT").execute(&mut *reader).await.unwrap();
        drop(reader);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes WHERE id = ?")
            .bind(&n.id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, 0, "the regular note is gone");
        db.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
