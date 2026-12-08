//! Proving the Host's login identity to the relay, and noticing when the relay
//! refuses a listen because another Host holds the code.
//!
//! The relay puts a per-connection `challenge` in its register ack. Every
//! `create_pair` then carries `host_key` / `host_sig`, a signature over
//! `(challenge, slot, code)`, so the relay binds the code to this Host. The
//! register frame and the first `create_pair` are queued back to back before
//! the read loop runs, so the socket writer holds each `create_pair` until the
//! ack is in ([`ACK_WAIT`] at most, then it goes out identity-less).
//!
//! An older relay sends no challenge and ignores the fields: nothing changes.
//! A refused listen comes back as `error{code_taken, slot}`, which is not in
//! the agent's redial list, so the Host never loops on it; a refused login
//! listen shows in `RemoteStatus` ([`LOGIN_SLOT_TAKEN`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use remote_e2e::{relay_listen_message, Identity};
use tokio::sync::watch;

use crate::remote::login::LOGIN_SLOT;
use crate::remote::protocol::{Envelope, FrameType};
use crate::remote::{pairing_hex, pairing_unhex};

/// Whether the relay refused this Host's login listen (another Host on the
/// relay holds the login code). Process-wide, like the login limiter.
pub static LOGIN_SLOT_TAKEN: AtomicBool = AtomicBool::new(false);

/// How long a `create_pair` waits for the register ack's challenge.
pub const ACK_WAIT: Duration = Duration::from_secs(10);

/// The relay error code for a refused listen.
pub const CODE_TAKEN: &str = "code_taken";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Challenge {
    Pending,
    /// The ack arrived; `None` = the relay sent no (usable) challenge.
    Ready(Option<[u8; 32]>),
}

/// Read-loop half: learns the challenge and the refusals.
pub struct ProofReader {
    state: watch::Sender<Challenge>,
    flag: &'static AtomicBool,
}

/// Writer half: signs `create_pair` frames.
pub struct ProofWriter {
    state: watch::Receiver<Challenge>,
    identity: Option<Identity>,
    flag: &'static AtomicBool,
    wait: Duration,
}

/// Constructor namespace for one connection's proof halves.
pub struct ListenProof;

impl ListenProof {
    /// The two halves for a new relay connection. `identity` `None` = run
    /// identity-less (no keychain): frames pass through unsigned.
    pub fn start(identity: Option<Identity>, flag: &'static AtomicBool) -> (ProofReader, ProofWriter) {
        Self::start_with(identity, flag, ACK_WAIT)
    }

    fn start_with(identity: Option<Identity>, flag: &'static AtomicBool, wait: Duration) -> (ProofReader, ProofWriter) {
        let (tx, rx) = watch::channel(Challenge::Pending);
        (
            ProofReader { state: tx, flag },
            ProofWriter { state: rx, identity, flag, wait },
        )
    }
}

impl ProofWriter {
    /// `env` as it should go out: a `create_pair` gains the identity proof
    /// once the challenge is known. A new login listen (or a login revoke)
    /// also clears "login slot taken" until the relay says otherwise.
    pub async fn attach(&mut self, mut env: Envelope) -> Envelope {
        let is_login = env.slot.as_deref() == Some(LOGIN_SLOT);
        if is_login && matches!(env.t, FrameType::CreatePair | FrameType::Revoke) {
            self.flag.store(false, Ordering::SeqCst);
        }
        if env.t != FrameType::CreatePair {
            return env;
        }
        let Some(id) = self.identity.as_ref() else { return env };
        let ready = tokio::time::timeout(self.wait, self.state.wait_for(|c| *c != Challenge::Pending)).await;
        let challenge = match ready {
            Ok(Ok(c)) => match *c {
                Challenge::Ready(Some(c)) => c,
                _ => return env,
            },
            _ => {
                tracing::debug!(event = "remote_listen_proof_no_ack");
                return env;
            }
        };
        let code = env.pair_code.clone().unwrap_or_default();
        let slot = env.slot.clone().unwrap_or_default();
        env.host_key = Some(pairing_hex(&id.public));
        env.host_sig = Some(pairing_hex(&id.sign(&relay_listen_message(&challenge, &slot, &code))));
        env
    }
}

impl ProofReader {
    /// Look at an inbound relay frame. `true` = consumed (a `code_taken`
    /// refusal, which nothing else handles).
    pub fn observe(&self, env: &Envelope) -> bool {
        match env.t {
            FrameType::Control if env.room_id.is_empty() && env.code.as_deref() == Some("ok") => {
                let challenge = env
                    .challenge
                    .as_deref()
                    .and_then(pairing_unhex)
                    .and_then(|b| <[u8; 32]>::try_from(b).ok());
                self.state.send_if_modified(|c| {
                    let first = *c == Challenge::Pending;
                    if first {
                        *c = Challenge::Ready(challenge);
                    }
                    first
                });
                false
            }
            FrameType::Error if env.code.as_deref() == Some(CODE_TAKEN) => {
                if env.slot.as_deref() == Some(LOGIN_SLOT) {
                    self.flag.store(true, Ordering::SeqCst);
                    tracing::warn!(event = "remote_login_code_taken");
                } else {
                    tracing::warn!(event = "remote_session_code_taken");
                }
                true
            }
            FrameType::RoomReady
                if env.code.as_deref() == Some("armed") && env.slot.as_deref() == Some(LOGIN_SLOT) =>
            {
                self.flag.store(false, Ordering::SeqCst);
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    fn id() -> Identity {
        Identity::from_seed(&[5u8; 32])
    }

    fn ack(challenge: Option<&str>) -> Envelope {
        let mut v = serde_json::json!({ "t": "control", "room_id": "", "code": "ok" });
        if let Some(c) = challenge {
            v["challenge"] = serde_json::json!(c);
        }
        serde_json::from_value(v).expect("host Envelope parses the ack")
    }

    fn code_taken(slot: Option<&str>) -> Envelope {
        let mut v = serde_json::json!({ "t": "error", "code": "code_taken", "message": "code is held by another host" });
        if let Some(s) = slot {
            v["slot"] = serde_json::json!(s);
        }
        serde_json::from_value(v).expect("host Envelope parses the error")
    }

    #[test]
    fn a_login_code_taken_sets_the_flag_is_consumed_and_never_redials() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let (reader, _w) = ListenProof::start(Some(id()), &FLAG);
        assert!(reader.observe(&code_taken(Some("login"))));
        assert!(FLAG.load(Ordering::SeqCst));
        assert!(!crate::remote::agent::relay_error_needs_redial(Some(CODE_TAKEN)));
        // A session-slot refusal is consumed too but does not touch the flag.
        FLAG.store(false, Ordering::SeqCst);
        assert!(reader.observe(&code_taken(None)));
        assert!(!FLAG.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn an_armed_login_ack_a_new_login_listen_or_a_login_revoke_clear_the_flag() {
        static FLAG: AtomicBool = AtomicBool::new(true);
        let (reader, mut writer) = ListenProof::start(None, &FLAG);
        let armed: Envelope =
            serde_json::from_value(serde_json::json!({ "t": "room_ready", "room_id": "rm_1", "code": "armed", "slot": "login" })).unwrap();
        assert!(!reader.observe(&armed), "not consumed: the login flow still sees it");
        assert!(!FLAG.load(Ordering::SeqCst));

        FLAG.store(true, Ordering::SeqCst);
        writer.attach(Envelope::create_pair_slot("puppeteer-login-v1", "login")).await;
        assert!(!FLAG.load(Ordering::SeqCst));

        FLAG.store(true, Ordering::SeqCst);
        writer.attach(Envelope::revoke_slot("login")).await;
        assert!(!FLAG.load(Ordering::SeqCst));

        FLAG.store(true, Ordering::SeqCst);
        writer.attach(Envelope::create_pair_persistent("session", true)).await;
        assert!(FLAG.load(Ordering::SeqCst), "a session listen leaves it");
    }

    #[tokio::test]
    async fn create_pair_waits_for_the_challenge_then_carries_a_valid_proof() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let (reader, mut writer) = ListenProof::start(Some(id()), &FLAG);
        let challenge = [7u8; 32];
        let send = tokio::spawn(async move { writer.attach(Envelope::create_pair_slot("puppeteer-login-v1/a", "login")).await });
        tokio::task::yield_now().await;
        assert!(!reader.observe(&ack(Some(&pairing_hex(&challenge)))), "the ack is not consumed");
        let env = send.await.unwrap();
        assert_eq!(env.host_key.as_deref(), Some(pairing_hex(&id().public).as_str()));
        let sig = pairing_unhex(env.host_sig.as_deref().unwrap()).unwrap();
        let msg = relay_listen_message(&challenge, "login", "puppeteer-login-v1/a");
        assert!(remote_e2e::verify(&id().public, &msg, &sig).is_ok());
    }

    #[tokio::test]
    async fn an_old_relay_ack_without_a_challenge_sends_no_proof() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let (reader, mut writer) = ListenProof::start(Some(id()), &FLAG);
        reader.observe(&ack(None));
        let env = writer.attach(Envelope::create_pair_persistent("code", true)).await;
        assert!(env.host_key.is_none() && env.host_sig.is_none());
        let json = serde_json::to_value(&env).unwrap();
        assert!(json.get("host_key").is_none() && json.get("challenge").is_none(), "nothing extra on the wire");
    }

    #[tokio::test]
    async fn no_ack_in_time_sends_the_listen_identity_less() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let (_reader, mut writer) = ListenProof::start_with(Some(id()), &FLAG, Duration::from_millis(20));
        let env = writer.attach(Envelope::create_pair_persistent("code", true)).await;
        assert!(env.host_key.is_none());
        assert_eq!(env.pair_code.as_deref(), Some("code"), "the listen still goes out");
    }

    #[tokio::test]
    async fn other_frames_pass_untouched_and_without_waiting() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        let (_reader, mut writer) = ListenProof::start_with(Some(id()), &FLAG, Duration::from_secs(3600));
        let env = writer.attach(Envelope::keepalive("")).await;
        assert!(env.host_key.is_none());
    }

    /// The relay's `Envelope` and `FrameType` as of main 110f12d0 (before
    /// AU-21): no `deny_unknown_fields`, so new fields must be ignored.
    #[derive(Deserialize)]
    #[allow(dead_code)]
    struct OldRelayEnvelope {
        t: OldFrameType,
        #[serde(default)]
        room_id: String,
        #[serde(default)]
        seq: Option<u64>,
        #[serde(default)]
        cipher: Option<String>,
        #[serde(default)]
        device_id: Option<String>,
        #[serde(default)]
        auth_token: Option<String>,
        #[serde(default)]
        pair_code: Option<String>,
        #[serde(default)]
        persistent: Option<bool>,
        #[serde(default)]
        resume_token: Option<String>,
        #[serde(default)]
        slot: Option<String>,
        #[serde(default)]
        code: Option<String>,
        #[serde(default)]
        message: Option<String>,
    }

    #[derive(Deserialize, PartialEq, Debug)]
    #[serde(rename_all = "snake_case")]
    enum OldFrameType {
        RegisterHost,
        Join,
        RoomReady,
        PeerLeft,
        Revoke,
        Error,
        CreatePair,
        HandshakeDone,
        Resume,
        Keepalive,
        Stream,
        PermissionRequest,
        Cmd,
        Control,
    }

    #[test]
    fn an_old_relay_parses_a_signed_create_pair() {
        let mut env = Envelope::create_pair_slot("puppeteer-login-v1", "login");
        env.host_key = Some("ab".repeat(32));
        env.host_sig = Some("cd".repeat(64));
        let old: OldRelayEnvelope = serde_json::from_str(&serde_json::to_string(&env).unwrap()).expect("old relay parses it");
        assert_eq!(old.t, OldFrameType::CreatePair);
        assert_eq!(old.pair_code.as_deref(), Some("puppeteer-login-v1"));
        assert_eq!(old.slot.as_deref(), Some("login"));
    }
}
