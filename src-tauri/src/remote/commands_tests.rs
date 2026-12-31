use crate::remote::lock_scan;

const LOCK: &str = "bound.lock().await";

/// A Keychain call can sit behind a macOS prompt for as long as the user leaves it open; holding
/// `bound` over it would freeze every other Remote command (`remote_status` waits on `bound`).
#[test]
fn no_keychain_call_while_bound_is_held_in_commands() {
    let src = include_str!("commands.rs");
    let held = lock_scan::held_regions(src, LOCK).len();
    assert!(held >= 6, "the scan found only {held} `bound` guards in commands.rs");
    let bad = lock_scan::keychain_calls_under(src, LOCK);
    assert!(bad.is_empty(), "Keychain call while `bound` is held:\n{}", bad.join("\n---\n"));

    // The scan sees a wrapper call put back inside the sign-out rotation.
    let planted = src.replacen("b.rotate_session_secret();", "b.rotate_session_secret(); session_store::forget().await;", 1);
    assert_ne!(planted, src, "the planted line's anchor is gone from commands.rs");
    assert_eq!(lock_scan::keychain_calls_under(&planted, LOCK).len(), 1);
}

/// A failed Keychain write or delete is logged by `session_store`, never dropped in silence.
#[test]
fn remote_keychain_errors_are_not_dropped() {
    for (name, src) in [("commands.rs", include_str!("commands.rs")), ("handler.rs", include_str!("handler.rs"))] {
        assert!(!src.contains("let _ = crate::secrets::"), "{name} drops a Keychain error");
    }
}

/// The handler runs on an async worker: its Keychain calls go through `session_store`, which runs
/// them on the blocking pool.
#[test]
fn handler_keeps_keychain_calls_off_the_async_worker() {
    assert!(!include_str!("handler.rs").contains("crate::secrets::"));
}

/// Where `remote_create_session_link` binds the new link and drops the old credential, in its body.
fn bind_and_forget_offsets(src: &str) -> (Option<usize>, Option<usize>) {
    let start = src.find("pub async fn remote_create_session_link").expect("remote_create_session_link is gone");
    let body = &src[start..];
    let body = &body[..body.find("#[tauri::command]").unwrap_or(body.len())];
    (body.find("*state.bound.lock().await = Some(bound);"), body.find("session_store::forget()"))
}

/// The old credential is dropped only once the new link is bound: a credential the agent stores for
/// the old session in between would otherwise survive the supersede.
#[test]
fn a_new_link_is_bound_before_the_old_credential_is_forgotten() {
    let src = include_str!("commands.rs");
    let (bind, forget) = bind_and_forget_offsets(src);
    let (bind, forget) = (bind.expect("bind line is gone"), forget.expect("forget call is gone"));
    assert!(bind < forget, "remote_create_session_link forgets the credential before binding the new link");

    // The check sees the old order (forget first).
    let forget_line = "    session_store::forget().await;\n";
    let reverted = src.replacen(forget_line, "", 1).replacen(
        "    let bound = session::generate(&run_id)?;",
        &format!("{forget_line}    let bound = session::generate(&run_id)?;"),
        1,
    );
    let (bind, forget) = bind_and_forget_offsets(&reverted);
    assert!(forget.unwrap() < bind.unwrap());
}

/// Where `remote_end_session` drops the stored credential and where it waits on the DB for the push
/// rows, in its body.
fn end_session_offsets(src: &str) -> (Option<usize>, Option<usize>) {
    let start = src.find("pub async fn remote_end_session").expect("remote_end_session is gone");
    let body = &src[start..];
    let body = &body[..body.find("#[tauri::command]").unwrap_or(body.len())];
    (body.find("session_store::forget()"), body.find("push::forget_session("))
}

/// Once the session is out of `bound`, the agent's connect-time rehydrate reads the stored credential:
/// it must be gone before the DB wait, or the ended session comes back.
#[test]
fn an_ended_session_is_forgotten_before_the_db_wait() {
    let src = include_str!("commands.rs");
    let (forget, db) = end_session_offsets(src);
    let (forget, db) = (forget.expect("forget call is gone"), db.expect("forget_session call is gone"));
    assert!(forget < db, "remote_end_session waits on the DB before it forgets the credential");
}

/// The body of the command `name` in `src`, up to the next command or the tests.
fn command_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("{name} is gone"));
    let body = &src[start..];
    let end = ["#[tauri::command]", "#[cfg(test)]"].iter().filter_map(|m| body.find(m)).min();
    &body[..end.unwrap_or(body.len())]
}

/// Commands that reach the relay are refused by the feature switch itself, before they read the
/// relay URL or the Keychain token, not only because the agent cannot run without it.
#[test]
fn relay_commands_check_the_feature_first() {
    let gate = "crate::features::require(db.inner(), remote::FEATURE).await?;";
    for (src, name, first_use) in [
        (include_str!("commands.rs"), "remote_create_session_link", "remote::KEY_RELAY_URL"),
        (include_str!("relay_check.rs"), "remote_check_relay", "remote::keychain::auth_token()"),
    ] {
        let body = command_body(src, name);
        let at = body.find(gate).unwrap_or_else(|| panic!("{name} lost its feature gate"));
        let used = body.find(first_use).unwrap_or_else(|| panic!("{name}: anchor {first_use} is gone"));
        assert!(at < used, "{name} reaches the relay before checking the feature");
    }
}

/// While the feature is off, a stale window's "disable" keeps the owner's stored choice; while it
/// is on, "disable" is written.
#[tokio::test]
async fn disabling_while_the_feature_is_off_keeps_the_stored_choice() {
    use crate::remote::{get_setting, set_setting, KEY_ENABLED};
    for (module, want) in [("false", "true"), ("true", "false")] {
        let db = crate::remote::push::store::tests::mem_db().await;
        set_setting(&db, KEY_ENABLED, "true").await.unwrap();
        set_setting(&db, "feature.remote.remote_control", "true").await.unwrap();
        set_setting(&db, "feature.remote", module).await.unwrap();
        super::persist_disabled(&db).await.unwrap();
        assert_eq!(get_setting(&db, KEY_ENABLED).await.as_deref(), Some(want), "module {module}");
    }
}

/// While Remote control is off (a fresh DB), the config commands are refused with Remote's own code,
/// before they write anything. Clearing the master password stays open.
#[tokio::test]
async fn config_commands_are_refused_while_remote_is_off() {
    let db = crate::remote::push::store::tests::mem_db().await;
    let err = crate::remote::require_feature(&db).await.unwrap_err();
    assert!(err.starts_with("remote_feature_off: "), "{err}");
    // featureErrors.ts matches this text anywhere and would hide Remote's code.
    assert!(!err.contains("feature_disabled:"), "{err}");

    let src = include_str!("commands.rs");
    let gate = "remote::require_feature(db.inner()).await?;";
    for (name, first_write) in [
        ("remote_set_config", "remote::set_setting("),
        ("remote_set_device_alias", "remote::set_setting("),
        ("remote_set_master_password", "keychain::set_master_password("),
    ] {
        let body = command_body(src, name);
        let at = body.find(gate).unwrap_or_else(|| panic!("{name} lost its feature gate"));
        let write = body.find(first_write).unwrap_or_else(|| panic!("{name}: anchor {first_write} is gone"));
        assert!(at < write, "{name} writes before checking the feature");
    }
    let body = command_body(src, "remote_set_master_password");
    let empty = body.find("if !password.trim().is_empty() {").expect("the clear branch is gone");
    assert!(empty < body.find(gate).unwrap(), "clearing the master password is gated");
}

/// Cleanup must work while the feature is off: it ends access or removes secrets.
#[test]
fn cleanup_commands_are_not_gated() {
    let src = include_str!("commands.rs");
    for name in ["remote_end_session", "remote_kick_controller", "remote_disable", "remote_clear_auth_token"] {
        let body = command_body(src, name);
        assert!(!body.contains("require_feature") && !body.contains("features::require"), "{name} is gated");
    }
}

/// The relay token can be removed while Remote control is off; the audit row never holds it.
#[tokio::test]
async fn clearing_the_relay_token_works_while_remote_is_off() {
    use crate::remote::{keychain, RemoteState};
    let db = crate::remote::push::store::tests::mem_db().await;
    let state = RemoteState::new();
    keychain::set_auth_token("t0k".into()).await.unwrap();
    assert!(keychain::has_auth_token().await);

    super::clear_auth_token(&db, &state).await.unwrap();
    assert!(!keychain::has_auth_token().await);
    let rows = crate::remote::audit::list_audit(&db, 10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].action.as_str(), rows[0].result.as_str()), ("clear_auth_token", crate::remote::audit::RESULT_ACCEPTED));
    assert!(!format!("{:?}", rows[0]).contains("t0k"));

    // Nothing left to clear is not an error.
    super::clear_auth_token(&db, &state).await.unwrap();
}
