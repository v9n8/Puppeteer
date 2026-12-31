//! Host side of one password-login attempt, kept out of `agent.rs`: the signed
//! offer, the refusal (count, notify, audit, close), the session it grants and
//! the grant's pin.
//!
//! A refused frame looks the same on the wire whatever the reason, so a peer
//! learns nothing about why; only the audit row says `bad_password` or
//! `legacy_salt`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use base64::Engine as _;
use remote_e2e::{host_fingerprint, Keypair};

use crate::db::Db;
use crate::remote::agent::AgentDeps;
use crate::remote::audit;
use crate::remote::login::{FailureLimiter, Refusal, FAILURES};
use crate::remote::login_identity::{self, sign_offer};
use crate::remote::outbound::OutboundTx;
use crate::remote::pairing_hex;
use crate::remote::protocol::{Envelope, HandshakePayload, StreamPayload};
use crate::remote::session::BoundSession;
use crate::remote::session_store;
use tokio::sync::Mutex as TokioMutex;

/// A fresh login offer: the attempt's ephemeral key pair, the salt it carries
/// and the base64 JSON to send. The offer is signed by the login identity
/// when this Host has one.
pub async fn offer(db: &Db) -> Option<(Keypair, Option<Vec<u8>>, String)> {
    let keypair = Keypair::generate();
    let fingerprint = host_fingerprint(&keypair.public).ok()?;
    let salt = crate::remote::login::login_salt(db).await;
    let alias = crate::remote::device_alias(db).await;
    let code = crate::remote::login::login_code(alias.as_deref());
    let login_identity = login_identity::identity().await.map(|id| sign_offer(&id, &code, &keypair.public, salt.as_deref()));
    let offer = HandshakePayload::HsOffer {
        host_pub: pairing_hex(&keypair.public),
        host_fingerprint: fingerprint,
        login_salt: salt.as_deref().map(pairing_hex),
        login_identity,
        room_nonce: None,
    };
    let json = serde_json::to_vec(&offer).ok()?;
    Some((keypair, salt, base64::engine::general_purpose::STANDARD.encode(json)))
}

/// The audit reason of a refusal.
pub fn audit_reason(why: Refusal) -> &'static str {
    match why {
        Refusal::Wrong => "bad_password",
        Refusal::LegacySalt => "legacy_salt",
    }
}

/// What the controller sees for any refusal: its room closes.
pub fn refusal_frames(room_id: &str) -> Vec<Envelope> {
    vec![Envelope::revoke(room_id)]
}

/// Refuse a login frame: count the failure (notifying the owner when due),
/// audit it, and close the room.
pub async fn refuse(deps: &AgentDeps, out_tx: &OutboundTx, controller_pub: &[u8], room_id: &str, why: Refusal) {
    let lang = crate::runs::language_prompt::app_language(&deps.db).await;
    count_failure_with(&FAILURES, controller_pub, Instant::now(), lang, |title, body| notify_owner(&deps.app, title, body));
    tracing::warn!(event = "remote_login_failed", room_id = %room_id, reason = audit_reason(why));
    audit::audit(&deps.db, None, Some(room_id), None, "login", audit::RESULT_REJECTED, Some(audit_reason(why))).await;
    for env in refusal_frames(room_id) {
        let _ = out_tx.send(env);
    }
}

/// Record one failure in `limiter` and call `notify` when the owner is due an
/// alert, written in `lang`.
pub fn count_failure_with(
    limiter: &Mutex<FailureLimiter>,
    key: &[u8],
    now: Instant,
    lang: &str,
    notify: impl FnOnce(&str, &str),
) {
    let due = limiter.lock().ok().and_then(|mut l| l.record_failure(key, now));
    if let Some(streak) = due {
        let (title, body) = alert_text(lang, streak);
        notify(title, &body);
    }
}

/// The owner alert, in the app's language like the app's other OS
/// notifications; it names no password, salt, key, room or code.
pub fn alert_text(lang: &str, streak: u32) -> (&'static str, String) {
    if lang == "vi" {
        return (
            "Đăng nhập Remote: sai mật khẩu",
            format!(
                "{streak} lần nhập sai mật khẩu chính liên tiếp vào đăng nhập Remote của Puppeteer này. \
                 Đăng nhập bị làm chậm. Nếu không phải bạn, hãy đổi mật khẩu chính ở Cài đặt → Remote Control."
            ),
        );
    }
    (
        "Remote sign-in: wrong passwords",
        format!(
            "{streak} wrong master passwords in a row were tried on this Puppeteer's remote sign-in. \
             Sign-in is slowed down. If this was not you, change the master password in Settings → Remote Control."
        ),
    )
}

fn notify_owner(app: &tauri::AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    tracing::warn!(event = "remote_login_alert");
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!(event = "remote_login_alert_show_failed", %error);
    }
}

/// The bound session's link + token, minting a session first when nothing
/// usable is bound. The token is the CURRENT session secret, so a controller
/// signed out by a rotation (kill switch, password change) gets a working one
/// back by signing in.
///
/// `None` when there is no run to bind to or no session can be minted for it
/// (both logged as `remote_login_no_run`, as before), or when a session was ended since
/// the caller read `seen` (before it read the password, which Revoke all
/// clears). Checked under each `bound` lock: a session bound before the end
/// counted is then seen by the ender's re-check of `bound`, and a link the
/// owner made after it is not handed to this login.
pub async fn ensure_grantable_session(
    db: &Db,
    bound: &TokioMutex<Option<BoundSession>>,
    revoke_epoch: &AtomicU64,
    seen: u64,
) -> Option<StreamPayload> {
    let ended = || revoke_epoch.load(Ordering::SeqCst) != seen;
    let current_run = {
        let bound = bound.lock().await;
        if ended() {
            return refused_after_session_end();
        }
        match bound.as_ref() {
            Some(b) if !b.link_secret.is_empty() => return Some(session_store::grant_of(b)),
            Some(b) => Some(b.run_id.clone()),
            None => None,
        }
    };
    let run_id = match current_run {
        Some(r) => Some(r),
        None => crate::remote::agent::latest_run_id(db).await,
    };
    let Some(fresh) = run_id.and_then(|r| crate::remote::session::generate(&r).ok()) else {
        tracing::warn!(event = "remote_login_no_run");
        return None;
    };
    let (grant, bound_fresh) = {
        let mut bound = bound.lock().await;
        if ended() {
            return refused_after_session_end();
        }
        session_store::bind_unless_grantable(&mut bound, fresh)
    };
    if bound_fresh {
        // The replaced session's stored token (`bound` is released by now).
        session_store::forget().await;
    }
    Some(grant)
}

/// Logs a login whose password was read before a session end and grants nothing.
fn refused_after_session_end() -> Option<StreamPayload> {
    tracing::info!(event = "remote_login_revoked");
    None
}

/// The grant to send after a correct password, carrying the login identity pin.
pub async fn granted(db: &Db, grant: StreamPayload) -> StreamPayload {
    match grant {
        StreamPayload::LoginGranted { host_fingerprint, rendezvous_code, run_id, link_secret, token, .. } => {
            StreamPayload::LoginGranted {
                host_fingerprint,
                rendezvous_code,
                run_id,
                link_secret,
                token,
                login_identity: login_identity::pin(db).await,
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::lock_scan;

    #[test]
    fn no_keychain_call_while_bound_is_held_here() {
        let src = include_str!("login_flow.rs");
        assert!(lock_scan::held_regions(src, "bound.lock().await").len() >= 2, "the scan lost the grant's `bound` guards");
        let bad = lock_scan::keychain_calls_under(src, "bound.lock().await");
        assert!(bad.is_empty(), "Keychain call while `bound` is held:\n{}", bad.join("\n---\n"));
    }

    #[test]
    fn a_legacy_salt_refusal_looks_like_a_wrong_password_but_audits_apart() {
        assert_ne!(audit_reason(Refusal::Wrong), audit_reason(Refusal::LegacySalt));
        assert_eq!(audit_reason(Refusal::Wrong), "bad_password");
        assert_eq!(audit_reason(Refusal::LegacySalt), "legacy_salt");
        let wire = |frames: Vec<Envelope>| serde_json::to_string(&frames).unwrap();
        assert_eq!(wire(refusal_frames("rm_1")), r#"[{"t":"revoke","room_id":"rm_1"}]"#);
    }

    #[test]
    fn thirty_failures_in_an_hour_notify_the_owner_once() {
        for lang in ["en", "vi"] {
            let limiter = Mutex::new(FailureLimiter::new());
            let t0 = Instant::now();
            let mut sent = Vec::new();
            for i in 1..=30u32 {
                let t = t0 + std::time::Duration::from_secs(u64::from(i) * 60);
                count_failure_with(&limiter, &i.to_be_bytes(), t, lang, |title, body| {
                    sent.push((title.to_string(), body.to_string()))
                });
            }
            assert_eq!(sent.len(), 1, "{lang}: one alert at the 10th failure, none for 11 to 30");
            if lang == "en" {
                assert_eq!(sent[0].0, "Remote sign-in: wrong passwords");
                assert_eq!(
                    sent[0].1,
                    "10 wrong master passwords in a row were tried on this Puppeteer's remote sign-in. \
                     Sign-in is slowed down. If this was not you, change the master password in Settings → Remote Control."
                );
            } else {
                assert_eq!(sent[0].0, "Đăng nhập Remote: sai mật khẩu");
                assert!(sent[0].1.starts_with("10 lần"), "{}", sent[0].1);
            }
        }
    }

    #[test]
    fn the_alert_names_no_secret() {
        let password = "puppeteer-test-password";
        let salt_hex = "000102030405060708090a0b0c0d0e0f";
        let identity_hex = "2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d";
        let texts: Vec<String> = ["en", "vi"]
            .iter()
            .flat_map(|lang| {
                let (title, body) = alert_text(lang, 10);
                [title.to_string(), body]
            })
            .collect();
        for text in &texts {
            assert!(!text.contains("puppeteer-login-v1"), "no login code");
            assert!(!text.contains("rm_"), "no room id");
            assert!(!text.contains(password) && !text.contains(salt_hex) && !text.contains(identity_hex));
            let longest_hex_run = text
                .split(|c: char| !c.is_ascii_hexdigit())
                .map(str::len)
                .max()
                .unwrap_or(0);
            assert!(longest_hex_run < 16, "no key-like hex in {text:?}");
        }
    }

    #[tokio::test]
    async fn the_grant_carries_the_pin() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let grant = StreamPayload::LoginGranted {
            host_fingerprint: "f".into(),
            rendezvous_code: "c".into(),
            run_id: "r".into(),
            link_secret: "l".into(),
            token: "t".into(),
            login_identity: None,
        };
        let v = serde_json::to_value(granted(&db, grant).await).unwrap();
        assert_eq!(v["login_identity"]["login_code"], "puppeteer-login-v1");
        assert_eq!(v["login_identity"]["public"].as_str().map(str::len), Some(64));
        assert_eq!(v["token"], "t", "the rest of the grant is unchanged");
    }

    #[tokio::test]
    async fn the_offer_is_signed_over_the_login_code_key_and_salt() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let (keypair, salt, cipher) = offer(&db).await.expect("an offer");
        let json = base64::engine::general_purpose::STANDARD.decode(cipher).unwrap();
        let HandshakePayload::HsOffer { host_pub, login_salt, login_identity, .. } = serde_json::from_slice(&json).unwrap() else {
            panic!("an hs_offer");
        };
        assert_eq!(host_pub, pairing_hex(&keypair.public));
        assert_eq!(login_salt, salt.as_deref().map(pairing_hex));
        let id = login_identity.expect("signed");
        let msg = remote_e2e::login_offer_message("puppeteer-login-v1", &keypair.public, salt.as_deref());
        let public = crate::remote::pairing_unhex(&id.public).unwrap();
        assert!(remote_e2e::verify(&public, &msg, &crate::remote::pairing_unhex(&id.sig).unwrap()).is_ok());
        assert_eq!(id.fingerprint, host_fingerprint(&public).unwrap());
    }
}
