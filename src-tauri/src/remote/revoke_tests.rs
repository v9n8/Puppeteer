use super::*;
use crate::remote::push::store::{self, tests::{mem_db, row}, NewRow};
use crate::remote::{lock_scan, login_flow, session, session_store};
use std::future::Future;
use std::sync::atomic::Ordering::SeqCst;
use std::task::Poll;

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
    assert!(!all.iter().any(|e| e.action == "end_session"), "one row per action: Revoke all's own");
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

/// The body of `async fn name` in `src`, up to the first line that closes an item.
fn fn_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src.find(&format!("async fn {name}(")).unwrap_or_else(|| panic!("{name} is gone"));
    &src[start..src[start..].find("\n}\n").unwrap() + start]
}

/// The password is cleared before the session ends: a password login must not slip a fresh session
/// in while revoking. `end_session` itself ends a session bound meanwhile and counts the end (its
/// own scan is in `commands_tests.rs`), so Revoke all calls it once.
#[test]
fn revoke_clears_the_password_before_ending_the_session() {
    let body = fn_body(include_str!("revoke.rs"), "revoke_all");
    let clear = body.find("keychain::set_master_password(").expect("password clear is gone");
    let ends: Vec<usize> = body.match_indices("commands::end_session(").map(|(i, _)| i).collect();
    assert_eq!(ends.len(), 1, "end_session re-checks `bound` itself");
    assert!(clear < ends[0]);
}

/// A DB with one run, so a password login has a run to mint a session for.
async fn db_with_a_run() -> Db {
    let db = mem_db().await;
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
        "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('r1', 'p1', 'session', 'done', 'claude', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

/// The login steps the agent runs after the password opened the frame, from the count it read
/// before the password.
async fn login(db: &Db, state: &RemoteState, seen: u64) -> Option<crate::remote::protocol::StreamPayload> {
    login_flow::ensure_grantable_session(db, &state.bound, &state.revoke_epoch, seen).await
}

/// The agent reads the password, derives the key (slow on purpose), then binds. Revoke all can run
/// whole in between; each part puts the bind at another point.
#[tokio::test]
async fn a_password_login_that_read_the_password_before_revoke_all_cannot_bind_after_it() {
    let _guard = LOCK.lock().await;
    clean_secrets().await;
    let (db, state) = (db_with_a_run().await, RemoteState::new());

    // 1. Control: a login that binds before Revoke all is ended by it.
    keychain::set_master_password(PASSWORD.into()).await.unwrap();
    let seen = state.revoke_epoch.load(SeqCst);
    assert!(keychain::master_password().await.is_some());
    assert!(login(&db, &state, seen).await.is_some());
    assert!(state.bound.lock().await.is_some());
    revoke_all(&db, &state).await.unwrap();
    assert!(state.bound.lock().await.is_none());

    // 2. Password read before Revoke all, bind after it returned.
    keychain::set_master_password(PASSWORD.into()).await.unwrap();
    let seen = state.revoke_epoch.load(SeqCst);
    assert!(keychain::master_password().await.is_some());
    revoke_all(&db, &state).await.unwrap();
    assert!(login(&db, &state, seen).await.is_none());
    assert!(state.bound.lock().await.is_none(), "a session was bound after Revoke all returned");
    assert!(session_store::load().await.is_none());

    // 3. The session ends between the login's two looks at `bound`: it waits on the DB for a run
    // (the pool's one connection is held here) after the first.
    keychain::set_master_password(PASSWORD.into()).await.unwrap();
    let seen = state.revoke_epoch.load(SeqCst);
    let conn = db.acquire().await.unwrap();
    let mut pending = Box::pin(login(&db, &state, seen));
    assert!(std::future::poll_fn(|cx| Poll::Ready(pending.as_mut().poll(cx).is_pending())).await);
    state.revoke_epoch.fetch_add(1, SeqCst);
    drop(conn);
    assert!(pending.await.is_none());
    assert!(state.bound.lock().await.is_none(), "bound after the session end");

    // 4. A link the owner makes after Revoke all is not handed to that login, and stays bound.
    let owner = session::generate("r1").unwrap();
    let owner_link = owner.link_secret.clone();
    *state.bound.lock().await = Some(owner);
    assert!(login(&db, &state, seen).await.is_none());
    assert_eq!(state.bound.lock().await.as_ref().map(|b| b.link_secret.clone()), Some(owner_link));
    clean_secrets().await;
}

/// Ending the session on its own (Pair another phone, closing the pairing panel) keeps the password:
/// a login in flight is refused once, and the phone's retry (which reads the password again) gets in.
#[tokio::test]
async fn ending_the_session_refuses_a_login_in_flight_once_and_the_retry_gets_in() {
    let _guard = LOCK.lock().await;
    clean_secrets().await;
    let (db, state) = (db_with_a_run().await, RemoteState::new());
    keychain::set_master_password(PASSWORD.into()).await.unwrap();

    let seen = state.revoke_epoch.load(SeqCst);
    assert!(keychain::master_password().await.is_some());
    assert!(commands::end_session(&db, &state).await.forgotten);
    assert!(login(&db, &state, seen).await.is_none());
    assert!(state.bound.lock().await.is_none());

    let seen = state.revoke_epoch.load(SeqCst);
    assert!(keychain::master_password().await.is_some());
    assert!(login(&db, &state, seen).await.is_some());
    assert!(state.bound.lock().await.is_some());
    clean_secrets().await;
}

/// Just after app start nothing is bound and the credential is stored: the agent's connect reads it
/// and binds it. Ending the session meanwhile must not have it come back.
#[tokio::test]
async fn ending_the_session_during_a_rehydrate_leaves_no_session() {
    let _guard = LOCK.lock().await;
    clean_secrets().await;
    let (db, state) = (mem_db().await, RemoteState::new());
    paired(&db, &state).await;
    *state.bound.lock().await = None;

    // The rehydrate read the credential before the end deleted it, and binds after the end.
    let seen = state.revoke_epoch.load(SeqCst);
    let cred = session_store::load().await.expect("stored");
    assert!(commands::end_session(&db, &state).await.forgotten);
    let rebuilt = session::rehydrate(&cred).unwrap();
    assert!(!session_store::bind_rehydrated(&state.bound, rebuilt, &state.revoke_epoch, seen).await);
    assert!(state.bound.lock().await.is_none(), "the ended session came back");

    // It binds before the end counted: the end waits on the DB for the push rows (the pool's
    // one connection is held here), after the credential is gone. Its re-check ends what got bound.
    assert!(session_store::persist(cred.clone()).await);
    let seen = state.revoke_epoch.load(SeqCst);
    let conn = db.acquire().await.unwrap();
    let ending = tokio::spawn({
        let (db, state) = (db.clone(), state.clone());
        async move { commands::end_session(&db, &state).await.forgotten }
    });
    while session_store::load().await.is_some() {
        tokio::task::yield_now().await;
    }
    let rebuilt = session::rehydrate(&cred).unwrap();
    assert!(session_store::bind_rehydrated(&state.bound, rebuilt, &state.revoke_epoch, seen).await, "bound before the count");
    drop(conn);
    assert!(ending.await.unwrap());
    assert!(state.bound.lock().await.is_none(), "end_session's re-check missed the session");
    assert!(session_store::load().await.is_none());

    // Control: with nothing ended since the read, the rehydrate binds.
    let seen = state.revoke_epoch.load(SeqCst);
    assert!(session_store::bind_rehydrated(&state.bound, session::rehydrate(&cred).unwrap(), &state.revoke_epoch, seen).await);
    *state.bound.lock().await = None;
}

/// The agent's two binders cannot be driven without an `AppHandle` (no test builds one), so their
/// call sites are pinned here: each reads the count before its secret and hands it to the bind,
/// and each bind checks it under the lock that binds.
#[test]
fn binders_read_the_revoke_epoch_before_their_secret_and_check_it_where_they_bind() {
    let agent = include_str!("agent.rs");
    let login = fn_body(agent, "handle_login_frame");
    let read = login.find("revoke_epoch.load(").expect("login reads no count");
    assert!(read < login.find("keychain::master_password()").expect("password read is gone"));
    let grant = login.find("ensure_grantable_session(").expect("grant call is gone");
    assert!(read < grant && login[grant..].starts_with("ensure_grantable_session(&deps.db, &deps.bound, &deps.revoke_epoch, seen)"));
    // A refused grant closes the login room at once, as the throttle does, so the phone does not wait.
    let refused = &login[login.find("granted.await else {").expect("refused grant branch is gone")..];
    let refused = &refused[..refused.find("return;").unwrap()];
    assert!(refused.contains("out_tx.send(Envelope::revoke(room_id))") && refused.contains("*login = None;"), "{refused}");

    let rehydrate = fn_body(agent, "rehydrate_bound_if_empty");
    let read = rehydrate.find("revoke_epoch.load(").expect("rehydrate reads no count");
    assert!(read < rehydrate.find("session_store::load()").expect("credential read is gone"));
    assert!(rehydrate.contains("bind_rehydrated(&deps.bound, b, &deps.revoke_epoch, seen)"));
    assert!(!rehydrate.contains("Some(b)"), "rehydrate binds by itself again");

    const BOUND_LOCK: &str = "bound.lock().await";
    let binds = lock_scan::regions_containing(include_str!("session_store.rs"), BOUND_LOCK, "*bound = Some(b)");
    assert_eq!(binds.len(), 1, "{binds:?}");
    assert!(binds[0].contains("revoke_epoch.load("), "{}", binds[0]);
    let grants = lock_scan::held_regions(include_str!("login_flow.rs"), BOUND_LOCK);
    assert_eq!(grants.len(), 2);
    assert!(grants.iter().all(|h| h.text.contains("ended()")), "a grant lock does not check the count");
}
