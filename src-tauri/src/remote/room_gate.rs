//! The session room's auth gate: which E2E version the Controller speaks, and
//! whether its first sealed frame opens with an accepted secret.
//!
//! The gate frame's version byte decides. A v2 frame is opened with keys that
//! mix in this room's Host nonce, so a room recorded earlier and replayed into
//! a new one derives other keys and never opens. A v1 frame comes from an
//! outdated Controller (or from a relay that stripped the v2 advertisement): if
//! it opens with a valid secret, the Host refuses it with one v1-sealed
//! `auth_result{ok:false}` instead of starting an unprotected session. A frame
//! that opens with no secret is the usual wrong-OTP path in the agent.

use remote_e2e::{derive_effective_psk, Keypair, Role, Session, SessionV2, E2E_VERSION, E2E_VERSION_V2};
use tokio::sync::Mutex as TokioMutex;

use crate::db::Db;
use crate::remote::audit;
use crate::remote::forwarder::SeqCounter;
use crate::remote::outbound::OutboundTx;
use crate::remote::protocol::{Envelope, FrameType, StreamPayload};
use crate::remote::room_session::RoomSession;
use crate::remote::session::BoundSession;

/// The reason an outdated Controller shows verbatim (old pages cannot translate).
pub(crate) const OUTDATED_REASON: &str =
    "This controller is outdated. Reload the page or update Puppeteer, then sign in again.";
/// Audit reason of that refusal, distinct from `bad_otp`.
pub(crate) const AUDIT_OUTDATED: &str = "outdated_controller";

/// What the gate frame turned out to be.
pub(crate) enum GateOpen {
    /// A v2 frame that opened: the room's session and the frame's plaintext.
    V2(RoomSession, Vec<u8>),
    /// A v1 frame that opened with a valid secret: refuse it with this session.
    Outdated(Session),
    /// No accepted secret opens it (or the version is unknown).
    Failed,
}

/// The secrets to try, in order: the reconnect secret; then, while attempts
/// remain, the master password (when set) and the OTP (until it expires). The
/// master password and the OTP share one attempt budget.
pub(crate) fn secrets<'a>(
    session_secret: &'a str,
    master: Option<&'a str>,
    otp: &'a str,
    otp_expired: bool,
    attempts_left: u8,
) -> Vec<&'a str> {
    let mut v = vec![session_secret];
    if attempts_left > 0 {
        v.extend(master);
        if !otp_expired {
            v.push(otp);
        }
    }
    v
}

/// Opens the gate frame with the first secret that works. Both peers feed the
/// same inputs to `derive_effective_psk`, so a wrong secret just derives a
/// different key (no comparison oracle).
pub(crate) fn open(
    link_secret: &str,
    keypair: &Keypair,
    controller_pub: &[u8],
    room_nonce: Option<&[u8; remote_e2e::v2::ROOM_NONCE_LEN]>,
    secrets: &[&str],
    cipher: &str,
) -> GateOpen {
    use base64::Engine as _;
    let Ok(frame) = base64::engine::general_purpose::STANDARD.decode(cipher) else {
        return GateOpen::Failed;
    };
    match frame.first().copied() {
        Some(E2E_VERSION_V2) => {
            // No nonce means no offer for this room (e.g. right after a restart): fail closed.
            let Some(nonce) = room_nonce else { return GateOpen::Failed };
            for s in secrets {
                let psk = derive_effective_psk(link_secret, s);
                let Ok(session) = SessionV2::new(Role::Host, &psk, keypair, controller_pub, nonce) else {
                    continue;
                };
                if let Ok(pt) = session.open(cipher) {
                    return GateOpen::V2(RoomSession::new(session), pt);
                }
            }
        }
        Some(E2E_VERSION) => {
            for s in secrets {
                let psk = derive_effective_psk(link_secret, s);
                let Ok(session) = Session::new(&psk, keypair, controller_pub) else { continue };
                if session.open(cipher).is_ok() {
                    return GateOpen::Outdated(session);
                }
            }
        }
        _ => {}
    }
    GateOpen::Failed
}

/// Whether `b` is still the session the gate opened against: the agent snapshots the secrets, then
/// waits on the Keychain. A new link (other link secret) or a sign-out rotation (other session
/// secret) meanwhile must not be marked authenticated, nor get its credential stored, by a frame
/// that no phone holding the new secrets sent.
pub(crate) fn is_gated_session(b: &BoundSession, session_secret: &str, link_secret: &str) -> bool {
    b.session_secret == session_secret && b.link_secret == link_secret
}

/// The one v1-sealed refusal an outdated Controller can read and show.
pub(crate) fn refusal_frame(v1: &Session, room_id: &str, run_id: &str, seq: u64) -> Option<Envelope> {
    let payload = StreamPayload::AuthResult {
        ok: false,
        run_id: run_id.to_string(),
        reason: Some(OUTDATED_REASON.to_string()),
    };
    let json = serde_json::to_vec(&payload).ok()?;
    Some(Envelope::data(FrameType::Stream, room_id, v1.seal(&json), seq))
}

/// Refuses an outdated Controller whose v1 gate frame opened: one refusal
/// frame, an audit row, and the handshake answer forgotten so a second gate
/// frame on it goes nowhere. No token, no dispatch, no forwarding, and the OTP
/// attempt budget is left alone (the secret was right).
pub(crate) async fn refuse_outdated(
    db: &Db,
    bound: &TokioMutex<Option<BoundSession>>,
    out: &OutboundTx,
    seq: &SeqCounter,
    v1: &Session,
    room_id: &str,
) {
    let run_id = {
        let mut bound = bound.lock().await;
        let Some(b) = bound.as_mut() else { return };
        b.controller_pub = None;
        b.run_id.clone()
    };
    if let Some(env) = refusal_frame(v1, room_id, &run_id, seq.next()) {
        let _ = out.send(env);
    }
    audit::audit(
        db, None, Some(room_id), Some(&run_id),
        "authenticate", audit::RESULT_REJECTED, Some(AUDIT_OUTDATED),
    )
    .await;
    tracing::info!(event = "remote_outdated_controller_refused", room_id = %room_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::outbound::channel;
    use crate::remote::session::{self, BoundSession};

    const N1: [u8; 32] = [1u8; 32];
    const N2: [u8; 32] = [2u8; 32];

    /// A bound session with a minted OTP and a Controller key pair that answered.
    fn bound() -> (BoundSession, Keypair) {
        let mut b = session::generate("r_1").unwrap();
        b.ensure_otp(std::time::Instant::now());
        let ctl = Keypair::generate();
        (b, ctl)
    }

    fn controller_v2(b: &BoundSession, ctl: &Keypair, secret: &str, nonce: &[u8; 32]) -> SessionV2 {
        let psk = derive_effective_psk(&b.link_secret, secret);
        SessionV2::new(Role::Controller, &psk, ctl, &b.keypair.public, nonce).unwrap()
    }

    fn controller_v1(b: &BoundSession, ctl: &Keypair, secret: &str) -> Session {
        Session::new(&derive_effective_psk(&b.link_secret, secret), ctl, &b.keypair.public).unwrap()
    }

    fn gate(b: &BoundSession, ctl: &Keypair, nonce: Option<&[u8; 32]>, cipher: &str) -> GateOpen {
        let s = secrets(&b.session_secret, None, &b.otp, false, b.otp_attempts_left);
        open(&b.link_secret, &b.keypair, &ctl.public, nonce, &s, cipher)
    }

    fn label(g: &GateOpen) -> &'static str {
        match g {
            GateOpen::V2(..) => "v2",
            GateOpen::Outdated(_) => "outdated",
            GateOpen::Failed => "failed",
        }
    }

    #[test]
    fn only_the_session_the_gate_snapshotted_is_authenticated() {
        let (mut b, _) = bound();
        let (secret, link) = (b.session_secret.clone(), b.link_secret.clone());
        assert!(is_gated_session(&b, &secret, &link));

        // The owner made a new link while the gate read the Keychain.
        let (newer, _) = bound();
        assert!(!is_gated_session(&newer, &secret, &link), "a new link");
        assert!(!is_gated_session(&b, &secret, &newer.link_secret), "same session secret, other link");

        // The kill switch rotated the secret meanwhile.
        b.rotate_session_secret();
        assert!(!is_gated_session(&b, &secret, &link), "sign-out rotation");
    }

    /// The authenticate block in the agent goes through the check above.
    #[test]
    fn the_agent_authenticates_only_the_snapshotted_session() {
        let src = include_str!("agent.rs");
        let regions = crate::remote::lock_scan::regions_containing(src, "bound.lock().await", "b.authenticated = true;");
        assert_eq!(regions.len(), 1, "{regions:?}");
        assert!(regions[0].contains("is_gated_session(b, &session_secret, &link_secret)"), "{}", regions[0]);
        // A refused frame leaves the connection's idle clock alone.
        let stores: Vec<usize> = src.match_indices("idle.store(idle_expires").map(|(i, _)| i).collect();
        assert_eq!(stores.len(), 1);
        assert!(src.find("b.authenticated = true;").unwrap() < stores[0], "the idle clock moves before the gate check");
    }

    #[test]
    fn secrets_keep_the_order_and_the_shared_budget() {
        assert_eq!(secrets("s", Some("m"), "o", false, 3), ["s", "m", "o"]);
        assert_eq!(secrets("s", None, "o", false, 3), ["s", "o"]);
        assert_eq!(secrets("s", Some("m"), "o", true, 3), ["s", "m"]);
        assert_eq!(secrets("s", Some("m"), "o", false, 0), ["s"]);
    }

    #[test]
    fn a_v2_gate_opens_with_the_reconnect_secret_or_the_otp() {
        let (b, ctl) = bound();
        let c = controller_v2(&b, &ctl, &b.session_secret, &N1);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &c.seal(b"{}").unwrap())), "v2");
        let c = controller_v2(&b, &ctl, &b.otp, &N1);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &c.seal(b"{}").unwrap())), "v2");
    }

    #[test]
    fn a_wrong_otp_then_the_right_one_on_the_same_room() {
        let (b, ctl) = bound();
        let wrong = controller_v2(&b, &ctl, "000000x", &N1);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &wrong.seal(b"{}").unwrap())), "failed");
        let right = controller_v2(&b, &ctl, &b.otp, &N1);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &right.seal(b"{}").unwrap())), "v2");
    }

    #[test]
    fn a_recorded_room_replayed_into_a_new_room_does_not_open() {
        let (b, ctl) = bound();
        // Room R1: the recorded answer (ctl.public), gate frame and one command.
        let c = controller_v2(&b, &ctl, &b.session_secret, &N1);
        let gate_frame = c.seal(br#"{"action":"authenticate"}"#).unwrap();
        let cmd = c.seal(br#"{"action":"start_run"}"#).unwrap();
        // Room R2 has a fresh nonce: neither frame opens, so nothing authenticates
        // or runs (only the V2 arm reaches the token and the dispatch).
        assert_eq!(label(&gate(&b, &ctl, Some(&N2), &gate_frame)), "failed");
        assert_eq!(label(&gate(&b, &ctl, Some(&N2), &cmd)), "failed");
        // Control: in R1 itself the gate frame does open.
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &gate_frame)), "v2");
    }

    #[test]
    fn rooms_with_the_same_psk_and_controller_key_get_different_keys() {
        let (b, ctl) = bound();
        let psk = derive_effective_psk(&b.link_secret, &b.session_secret);
        let r1 = SessionV2::new(Role::Host, &psk, &b.keypair, &ctl.public, &N1).unwrap();
        let r2 = SessionV2::new(Role::Host, &psk, &b.keypair, &ctl.public, &N2).unwrap();
        assert_ne!(r1.send_key_bytes(), r2.send_key_bytes());
        assert_ne!(r1.recv_key_bytes(), r2.recv_key_bytes());
    }

    #[test]
    fn after_a_restart_frames_from_before_never_open() {
        let (mut b, ctl) = bound();
        let before = b.begin_room();
        let nonce: [u8; 32] = crate::remote::pairing_unhex(&before).unwrap().try_into().unwrap();
        let c = controller_v2(&b, &ctl, &b.session_secret, &nonce);
        let recorded = c.seal(b"{}").unwrap();
        let cred = crate::secrets::RemoteSession {
            run_id: b.run_id.clone(),
            rendezvous_code: b.rendezvous_code.clone(),
            session_secret: b.session_secret.clone(),
            host_pub: crate::remote::pairing_hex(&b.keypair.public),
            host_secret: crate::remote::pairing_hex(&b.keypair.secret),
            idle_expires_at: 0,
            link_secret: b.link_secret.clone(),
        };
        let mut again = session::rehydrate(&cred).unwrap();
        again.ensure_otp(std::time::Instant::now());
        // Before any offer there is no nonce: a v2 gate fails closed.
        assert_eq!(label(&gate(&again, &ctl, again.room_nonce.as_ref(), &recorded)), "failed");
        again.begin_room();
        assert_ne!(again.room_nonce, Some(nonce));
        assert_eq!(label(&gate(&again, &ctl, again.room_nonce.as_ref(), &recorded)), "failed");
    }

    #[test]
    fn an_altered_nonce_or_version_byte_opens_nothing() {
        let (b, ctl) = bound();
        let c = controller_v2(&b, &ctl, &b.session_secret, &[9u8; 32]);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &c.seal(b"{}").unwrap())), "failed");
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD;
        let c = controller_v2(&b, &ctl, &b.session_secret, &N1);
        let mut raw = b64.decode(c.seal(b"{}").unwrap()).unwrap();
        raw[0] = E2E_VERSION;
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &b64.encode(raw))), "failed");
    }

    #[tokio::test]
    async fn after_a_v2_gate_every_frame_is_v2_and_works_both_ways() {
        let (b, ctl) = bound();
        let c = controller_v2(&b, &ctl, &b.session_secret, &N1);
        let GateOpen::V2(host, pt) = gate(&b, &ctl, Some(&N1), &c.seal(br#"{"action":"authenticate"}"#).unwrap()) else {
            panic!("v2 gate")
        };
        assert_eq!(pt, br#"{"action":"authenticate"}"#);
        let (tx, mut rx) = channel();
        let seq = SeqCounter::default();
        for kind in ["session_token", "auth_result", "command_ack"] {
            let json = format!(r#"{{"kind":"{kind}"}}"#).into_bytes();
            tx.send(host.frame(FrameType::Stream, "rm_1", json, seq.next())).unwrap();
        }
        drop(tx);
        use base64::Engine as _;
        let mut kinds = Vec::new();
        while let Some(env) = rx.recv().await {
            let cipher = env.cipher.unwrap();
            assert_eq!(base64::engine::general_purpose::STANDARD.decode(&cipher).unwrap()[0], E2E_VERSION_V2);
            let v: serde_json::Value = serde_json::from_slice(&c.open(&cipher).unwrap()).unwrap();
            kinds.push(v["kind"].as_str().unwrap().to_string());
        }
        assert_eq!(kinds, ["session_token", "auth_result", "command_ack"]);
        assert!(host.open(&c.seal(br#"{"action":"request_history"}"#).unwrap()).is_ok());
    }

    #[test]
    fn a_v1_gate_is_outdated_with_a_valid_secret_and_failed_without() {
        let (b, ctl) = bound();
        // A stripped offer leaves even a new Controller on v1: it never gets a v2 session.
        let right = controller_v1(&b, &ctl, &b.otp);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &right.seal(b"{}"))), "outdated");
        let token = controller_v1(&b, &ctl, &b.session_secret);
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &token.seal(b"{}"))), "outdated");
        let wrong = controller_v1(&b, &ctl, "999999x");
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), &wrong.seal(b"{}"))), "failed");
        assert_eq!(label(&gate(&b, &ctl, Some(&N1), "%%%")), "failed");
    }

    #[test]
    fn the_refusal_payload_matches_the_shared_vector() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../remote-e2e/vectors/v2_session.json")).unwrap();
        let payload = StreamPayload::AuthResult {
            ok: false,
            run_id: "r_1".into(),
            reason: Some(OUTDATED_REASON.into()),
        };
        assert_eq!(serde_json::to_string(&payload).unwrap(), v["outdated_refusal_json"].as_str().unwrap());
    }

    #[tokio::test]
    async fn an_outdated_controller_gets_one_refusal_and_keeps_its_attempts() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let (mut b, ctl) = bound();
        b.controller_pub = Some(ctl.public.to_vec());
        let attempts = b.otp_attempts_left;
        let ctl_v1 = controller_v1(&b, &ctl, &b.otp);
        let GateOpen::Outdated(host_v1) = gate(&b, &ctl, Some(&N1), &ctl_v1.seal(b"{}")) else {
            panic!("outdated")
        };
        let bound = TokioMutex::new(Some(b));
        let (tx, mut rx) = channel();
        refuse_outdated(&db, &bound, &tx, &SeqCounter::default(), &host_v1, "rm_1").await;
        drop(tx);

        let env = rx.recv().await.expect("one refusal frame");
        assert_eq!(env.t, FrameType::Stream);
        let opened = ctl_v1.open(env.cipher.as_deref().unwrap()).expect("old controllers can open it");
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../remote-e2e/vectors/v2_session.json")).unwrap();
        assert_eq!(String::from_utf8(opened).unwrap(), v["outdated_refusal_json"].as_str().unwrap());
        assert!(rx.recv().await.is_none(), "exactly one frame: no session_token, no auth ok");

        let guard = bound.lock().await;
        let b = guard.as_ref().unwrap();
        assert_eq!(b.otp_attempts_left, attempts);
        assert!(b.controller_pub.is_none());
        assert!(!b.authenticated);
        drop(guard);

        let rows = audit::list_audit(&db, 10).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].action.as_str(), rows[0].result.as_str()), ("authenticate", audit::RESULT_REJECTED));
        assert_eq!(rows[0].reason.as_deref(), Some(AUDIT_OUTDATED));
        assert_ne!(rows[0].reason.as_deref(), Some("bad_otp"));
    }
}
