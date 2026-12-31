//! The "Production — always ask" flag of a server (`servers.protected`): every
//! command an agent runs on such a server waits for the user's approval
//! (`runs::server_protection`). The settings-backup import writes it here; the
//! server form writes it in the same UPDATE as its other fields. A module of its
//! own because `vps_servers.rs` is near the file-size cap.

use crate::db::Db;

#[cfg(test)]
#[path = "vps_server_protection_tests.rs"]
mod tests;

/// Writes the flag on server `id`. `None` (the field is absent: an update that
/// does not carry it, a backup made before the flag existed) keeps the stored
/// value, so a missing field never turns protection off. `true` = the row changed.
pub(crate) async fn set_flag(db: &Db, id: &str, flag: Option<bool>) -> Result<bool, String> {
    let Some(flag) = flag else { return Ok(false) };
    let r = sqlx::query("UPDATE servers SET protected = ? WHERE id = ? AND protected IS NOT ?")
        .bind(flag)
        .bind(id)
        .bind(flag)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(r.rows_affected() > 0)
}
