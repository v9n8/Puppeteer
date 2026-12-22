//! The automatic backup's password, kept in the consolidated OS store item like every other
//! secret (no extra prompt). Strict reads: a store that cannot be read is an error naming the
//! store, never an empty stand-in, so a run cannot quietly drop the secrets and a write cannot
//! wipe the real item.

use super::{loaded_strict, persist, CACHE, STORE_NAME};

/// `e` as the UI shows it: always starting with the store's name (it differs per OS).
pub(super) fn named(e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    if text.starts_with(STORE_NAME) {
        text
    } else {
        format!("{STORE_NAME}: {text}")
    }
}

/// The OS store's name, for errors built outside this module.
pub fn store_name() -> &'static str {
    STORE_NAME
}

fn replace(value: Option<String>) -> Result<(), String> {
    let mut guard = CACHE.lock().map_err(|_| named("secret cache poisoned"))?;
    let store = loaded_strict(&mut guard).map_err(named)?;
    if store.auto_backup == value {
        return Ok(());
    }
    let previous = std::mem::replace(&mut store.auto_backup, value);
    if let Err(e) = persist(store) {
        store.auto_backup = previous;
        return Err(named(e));
    }
    Ok(())
}

pub fn set_auto_backup_password(password: &str) -> Result<(), String> {
    replace(Some(password.to_string()))
}

pub fn clear_auto_backup_password() -> Result<(), String> {
    replace(None)
}

/// The password, or `None` when none is stored. Fails when the store cannot be read.
pub fn get_auto_backup_password() -> Result<Option<String>, String> {
    let mut guard = CACHE.lock().map_err(|_| named("secret cache poisoned"))?;
    Ok(loaded_strict(&mut guard).map_err(named)?.auto_backup.clone())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{mem, Items};
    use super::super::{read_store, SecretStore};
    use super::*;

    #[test]
    fn errors_name_the_store() {
        assert_eq!(named("denied"), format!("{STORE_NAME}: denied"));
        let already = format!("{STORE_NAME} unavailable: no D-Bus");
        assert_eq!(named(&already), already);
        // An unreachable store (Linux without a Secret Service) reads as an error naming it.
        let items = Items::default();
        let err = read_store(&mem(&items, usize::MAX, Some("*".into()))).err().expect("unreachable");
        assert!(named(err).starts_with(STORE_NAME));
    }

    #[test]
    fn set_get_clear_round_trip() {
        set_auto_backup_password("correct horse").unwrap();
        assert_eq!(get_auto_backup_password().unwrap().as_deref(), Some("correct horse"));
        clear_auto_backup_password().unwrap();
        assert_eq!(get_auto_backup_password().unwrap(), None);
    }

    #[test]
    fn an_unreadable_store_is_never_overwritten() {
        let mut stand_in = SecretStore { unreadable: Some(format!("{STORE_NAME} unavailable: denied")), ..Default::default() };
        stand_in.auto_backup = Some("x".repeat(8));
        let err = persist(&mut stand_in).unwrap_err();
        assert!(named(err).starts_with(STORE_NAME));
    }

    #[test]
    fn the_password_is_stored_with_the_other_secrets() {
        let store = SecretStore { auto_backup: Some("pw-12345".into()), ..Default::default() };
        let json = serde_json::to_string(&store).unwrap();
        let back: SecretStore = serde_json::from_str(&json).unwrap();
        assert_eq!(back.auto_backup.as_deref(), Some("pw-12345"));
        // A store written before this field reads as "no password".
        let old: SecretStore = serde_json::from_str("{}").unwrap();
        assert_eq!(old.auto_backup, None);
    }
}
