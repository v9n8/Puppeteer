use super::*;
use crate::remote::push::store::{self, tests::{mem_db, row}, NewRow};
use crate::remote::session;

/// The master password and the stored credential live in one process-wide secret store: the tests
/// that write them take turns.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const PASSWORD: &str = "correct horse battery";

/// No stored credential, no master password.
async fn clean_secrets() {
    session_store::forget().await;
    keychain::set_master_password(String::new()).await.unwrap();
}

/// A bound session with its stored credential and one push device, plus one device of another
/// session. Returns the session secret.
async fn paired(db: &Db, state: &RemoteState) -> String {
    let b = session::generate("run-1").unwrap();
    let secret = b.session_secret.clone();
    let tag = crate::remote::push::session_tag(&secret);
    store::upsert(db, NewRow { session_tag: &tag, ..row("https://fcm.googleapis.com/mine") }, "t0").await.unwrap();
    store::upsert(db, NewRow { session_tag: "other", ..row("https://fcm.googleapis.com/other") }, "t0").await.unwrap();
    assert!(session_store::persist(session_store::credential_of(&b, u64::MAX / 2)).await);
    *state.bound.lock().await = Some(b);
    secret
}

async fn revoke_rows(db: &Db) -> Vec<audit::AuditEntry> {
    audit::list_audit(db, 50).await.unwrap().into_iter().filter(|e| e.action == "revoke_all").collect()
}

/// Starts from a fresh DB, where Remote control is off: cleanup is not behind the switch.
#[tokio::test]
async fn revoke_all_ends_the_session_forgets_its_push_devices_and_clears_the_password() {
    let _guard = LOCK.lock().await;
    clean_secrets().await;
    let (db, state) = (mem_db().await, RemoteState::new());
    let secret = paired(&db, &state).await;
    keychain::set_master_password(PASSWORD.into()).await.unwrap();

    let out = revoke_all(&db, &state).await.unwrap();

    assert!(out.cleared_master_password);
    assert!(state.bound.lock().await.is_none());
    assert!(session_store::load().await.is_none(), "the old session secret is still stored");
    let left: Vec<String> = store::list(&db).await.unwrap().into_iter().map(|s| s.endpoint).collect();
    assert_eq!(left, ["https://fcm.googleapis.com/other"]);
    assert!(!keychain::has_master_password().await);

    let all = audit::list_audit(&db, 50).await.unwrap();
    let rows = revoke_rows(&db).await;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].result.as_str(), rows[0].reason.as_deref()), (audit::RESULT_ACCEPTED, None));
    assert!(all.iter().any(|e| e.action == "end_session"), "the reused end_session writes its own row");
    for e in &all {
        let text = format!("{e:?}");
        assert!(!text.contains(PASSWORD) && !text.contains(&secret), "secret in audit: {text}");
    }
}

#[tokio::test]
async fn revoke_all_with_nothing_to_revoke_still_succeeds() {
    let _guard = LOCK.lock().await;
    clean_secrets().await;
    let (db, state) = (mem_db().await, RemoteState::new());

    let out = revoke_all(&db, &state).await.unwrap();

    assert!(!out.cleared_master_password);
    let rows = revoke_rows(&db).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].result, audit::RESULT_ACCEPTED);
}

/// A repeated click, a password with no session, and a session with no password.
#[tokio::test]
async fn revoke_all_covers_each_half_and_a_second_call() {
    let _guard = LOCK.lock().await;
    clean_secrets().await;

    // Password only.
    let (db, state) = (mem_db().await, RemoteState::new());
    keychain::set_master_password(PASSWORD.into()).await.unwrap();
    assert!(revoke_all(&db, &state).await.unwrap().cleared_master_password);
    assert!(!keychain::has_master_password().await);

    // Session only; then again with nothing left.
    let (db, state) = (mem_db().await, RemoteState::new());
    paired(&db, &state).await;
    assert!(!revoke_all(&db, &state).await.unwrap().cleared_master_password);
    assert!(session_store::load().await.is_none());
    assert_eq!(store::list(&db).await.unwrap().len(), 1, "another session's device was dropped");
    assert!(!revoke_all(&db, &state).await.unwrap().cleared_master_password);
    assert_eq!(revoke_rows(&db).await.len(), 2);
}

#[test]
fn a_failed_step_is_named_in_the_error_and_the_audit_reason_without_its_detail() {
    assert_eq!((failed_steps(&[]), incomplete_error(&[])), (None, None));
    let failed = [
        ("end_session", "the stored session could not be deleted".to_string()),
        ("clear_master_password", "store unavailable".to_string()),
    ];
    assert_eq!(failed_steps(&failed).as_deref(), Some("end_session, clear_master_password"));
    assert_eq!(
        incomplete_error(&failed).as_deref(),
        Some(
            "remote_revoke_incomplete: end_session: the stored session could not be deleted; \
             clear_master_password: store unavailable"
        )
    );
}

/// Every step runs even when an earlier one failed: no `?` in the body, and the Keychain is reached
/// through the wrappers that keep it off the async worker.
#[test]
fn revoke_runs_every_step_through_the_keychain_wrappers() {
    let src = include_str!("revoke.rs");
    let src = &src[..src.find("#[cfg(test)]").unwrap()];
    let start = src.find("pub(crate) async fn revoke_all").unwrap();
    let body = &src[start..src[start..].find("\n}\n").unwrap() + start];
    assert!(!body.contains(")?") && !body.contains(".await?"), "a failed step stops revoke_all");
    assert!(!src.contains("crate::secrets::"));
    assert!(!src.contains("let _ ="));
    assert!(!src.contains("features::require"), "revoke must work with Remote control off");
}

/// The password is cleared before the session ends, and a session bound in between is ended too: a
/// password login must not slip a fresh session in while revoking.
#[test]
fn revoke_clears_the_password_before_ending_the_session() {
    let src = include_str!("revoke.rs");
    let start = src.find("pub(crate) async fn revoke_all").unwrap();
    let body = &src[start..src[start..].find("\n}\n").unwrap() + start];
    let clear = body.find("keychain::set_master_password(").expect("password clear is gone");
    let ends: Vec<usize> = body.match_indices("commands::end_session(").map(|(i, _)| i).collect();
    let rebound = body.find("state.bound.lock().await.is_some()").expect("re-check of bound is gone");
    assert_eq!(ends.len(), 2, "end_session once, and once more for a session bound meanwhile");
    assert!(clear < ends[0] && ends[0] < rebound && rebound < ends[1]);
}
