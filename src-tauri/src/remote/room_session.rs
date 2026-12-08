//! The Host end of an authenticated room's E2E v2 session.
//!
//! The receiver accepts only counters above the last one it took, so the Host
//! must put frames on the wire in counter order. Frames come from many tasks at
//! once (forwarder, handlers, push replies, the IPC bridge), but they all funnel
//! through one FIFO drained by one writer. So a frame is queued as a plaintext
//! [`SealJob`] and sealed when the writer dequeues it
//! ([`crate::remote::outbound::OutboundRx::recv`]): counter order equals socket
//! order by construction, and a shed frame never takes a counter. There is no
//! API here that hands a v2 cipher back to a call site, so the order cannot be
//! bypassed.

use std::sync::Arc;

use remote_e2e::{E2eError, SessionV2};

use crate::remote::outbound::OutFrame;
use crate::remote::protocol::{Envelope, FrameType};

/// Shared handle to a room's v2 session (Host role). Cheap to clone.
#[derive(Clone)]
pub struct RoomSession(Arc<SessionV2>);

/// A frame waiting in the outbound queue to be sealed at dequeue.
pub struct SealJob {
    session: RoomSession,
    t: FrameType,
    room_id: String,
    plaintext: Vec<u8>,
    seq: u64,
}

impl RoomSession {
    pub fn new(inner: SessionV2) -> Self {
        RoomSession(Arc::new(inner))
    }

    /// A data frame to queue; it is sealed when the writer takes it.
    pub fn frame(&self, t: FrameType, room_id: &str, plaintext: Vec<u8>, seq: u64) -> OutFrame {
        OutFrame::Seal(SealJob {
            session: self.clone(),
            t,
            room_id: room_id.to_string(),
            plaintext,
            seq,
        })
    }

    /// Opens a Controller frame; replayed, reflected and forged frames fail.
    pub fn open(&self, cipher: &str) -> Result<Vec<u8>, E2eError> {
        self.0.open(cipher)
    }

    /// A Host session plus the matching Controller session, for tests.
    #[cfg(test)]
    pub(crate) fn test_pair() -> (RoomSession, SessionV2) {
        let (host, controller) = test_sessions();
        (RoomSession::new(host), controller)
    }
}

/// Fresh Host and Controller v2 sessions on a random key pair and room nonce.
#[cfg(test)]
pub(crate) fn test_sessions() -> (SessionV2, SessionV2) {
    use remote_e2e::{Keypair, Role};
    let host = Keypair::generate();
    let ctl = Keypair::generate();
    let psk = [5u8; 32];
    let nonce = [6u8; 32];
    let h = SessionV2::new(Role::Host, &psk, &host, &ctl.public, &nonce).expect("host session");
    let c = SessionV2::new(Role::Controller, &psk, &ctl, &host.public, &nonce).expect("controller session");
    (h, c)
}

impl SealJob {
    /// Seals with the next send counter. Only the outbound consumer calls this.
    pub(crate) fn seal(self) -> Result<Envelope, E2eError> {
        let cipher = self.session.0.seal(&self.plaintext)?;
        Ok(Envelope::data(self.t, self.room_id, cipher, self.seq))
    }
}

/// The fixed reason code of a rejected frame, and whether it is worth an
/// `info` line. Replay, reflection and a foreign version point at a relay
/// misbehaving; decrypt-class failures stay at `debug` so a flooding relay
/// cannot fill the log at the default level.
fn reject_reason(e: &E2eError) -> (&'static str, bool) {
    match e {
        E2eError::Replay => ("replay", true),
        E2eError::Reflected => ("reflected", true),
        E2eError::UnsupportedVersion(_) => ("bad_version", true),
        E2eError::Decrypt => ("decrypt", false),
        _ => ("malformed", false),
    }
}

/// Logs one rejected Controller frame: direction and reason code only.
pub(crate) fn log_rejected(e: &E2eError) {
    let (reason, notable) = reject_reason(e);
    if notable {
        tracing::info!(event = "remote_e2e_frame_rejected", direction = "controller_to_host", reason);
    } else {
        tracing::debug!(event = "remote_e2e_frame_rejected", direction = "controller_to_host", reason);
    }
}

/// Logs a frame the writer could not seal (the send counter ran out). The
/// caller closes the socket, which drops the room.
pub(crate) fn log_seal_failed(e: &E2eError) {
    let reason = if *e == E2eError::CounterExhausted { "counter_exhausted" } else { "seal_failed" };
    tracing::warn!(event = "remote_e2e_seal_failed", reason);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::forwarder::{seal_stream, SeqCounter};
    use crate::remote::outbound::{channel, OUTBOUND_HIGH_WATER};
    use crate::remote::protocol::{CmdPayload, StreamPayload};

    fn notice(n: usize) -> StreamPayload {
        StreamPayload::Notice { run_id: None, text: format!("n{n}") }
    }

    #[tokio::test]
    async fn frames_are_sealed_at_dequeue_in_queue_order() {
        let (host, ctl) = RoomSession::test_pair();
        let (tx, mut rx) = channel();
        // Two producers build their frames in one order but queue them in the
        // other: the counters must follow the queue (= socket) order.
        let a = host.frame(FrameType::Stream, "rm_1", b"a".to_vec(), 9);
        let b = host.frame(FrameType::Stream, "rm_1", b"b".to_vec(), 3);
        tx.send(b).unwrap();
        tx.send(a).unwrap();
        let first = rx.recv().await.unwrap();
        let second = rx.recv().await.unwrap();
        assert_eq!((first.room_id.as_str(), first.seq), ("rm_1", Some(3)));
        assert_eq!(ctl.open(first.cipher.as_deref().unwrap()).unwrap(), b"b");
        assert_eq!(ctl.open(second.cipher.as_deref().unwrap()).unwrap(), b"a");
        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD.decode(first.cipher.unwrap()).unwrap();
        assert_eq!(raw[0], remote_e2e::E2E_VERSION_V2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_producers_and_shedding_never_break_the_receivers_order() {
        let (host, ctl) = RoomSession::test_pair();
        let (tx, mut rx) = channel();
        let seq = Arc::new(SeqCounter::default());
        let per_task = OUTBOUND_HIGH_WATER / 2;
        let mut tasks = Vec::new();
        for t in 0..4usize {
            let (host, tx, seq) = (host.clone(), tx.clone(), seq.clone());
            tasks.push(tokio::spawn(async move {
                for i in 0..per_task {
                    let n = t * per_task + i;
                    match t {
                        // stream frames (lossy), reply frames (critical), IPC events (offer)
                        0 => tx.send_lossy(seal_stream(&host, "rm_1", &notice(n), seq.next()).unwrap()).unwrap(),
                        1 => tx.send(host.frame(FrameType::Stream, "rm_1", n.to_string().into_bytes(), seq.next())).unwrap(),
                        2 => tx.offer(seal_stream(&host, "rm_1", &notice(n), seq.next()).unwrap()).map(|_| ()).unwrap(),
                        _ => tx.send_lossy(host.frame(FrameType::Stream, "rm_1", vec![b'x'; 8], seq.next())).unwrap(),
                    }
                    if i % 64 == 0 {
                        tokio::task::yield_now().await;
                    }
                }
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        let shed = tx.shed_count();
        assert!(shed > 0, "the test must cross the high-water mark");
        drop(tx);
        let mut delivered = 0u64;
        while let Some(env) = rx.recv().await {
            ctl.open(env.cipher.as_deref().unwrap()).expect("every delivered frame is accepted");
            delivered += 1;
        }
        assert_eq!(delivered + shed, (4 * per_task) as u64, "only shed frames are missing");
    }

    #[tokio::test]
    async fn an_exhausted_counter_ends_the_writer() {
        let (h, ctl) = super::test_sessions();
        let host = RoomSession::new(h.with_send_counter(u64::MAX - 1));
        let (tx, mut rx) = channel();
        tx.send(host.frame(FrameType::Stream, "rm_1", b"last".to_vec(), 1)).unwrap();
        tx.send(host.frame(FrameType::Stream, "rm_1", b"over".to_vec(), 2)).unwrap();
        let last = rx.recv().await.expect("the last counter is still sent");
        assert_eq!(ctl.open(last.cipher.as_deref().unwrap()).unwrap(), b"last");
        assert!(rx.recv().await.is_none(), "no counter left: the writer loop must end");
    }

    #[test]
    fn a_replayed_ipc_invoke_is_rejected_before_it_can_be_parsed() {
        let (host, ctl) = RoomSession::test_pair();
        let cmd = br#"{"action":"ipc_invoke"}"#;
        let frame = ctl.seal(cmd).unwrap();
        let first: CmdPayload = serde_json::from_slice(&host.open(&frame).unwrap()).unwrap();
        assert_eq!(first.action, "ipc_invoke");
        assert_eq!(host.open(&frame), Err(E2eError::Replay));
        // The room stays usable.
        assert!(host.open(&ctl.seal(b"{}").unwrap()).is_ok());
    }

    #[test]
    fn a_host_frame_reflected_back_does_not_open() {
        let (host, _) = RoomSession::test_pair();
        let own = host.0.seal(br#"{"kind":"command_ack","action":"start_run"}"#).unwrap();
        assert_eq!(host.open(&own), Err(E2eError::Reflected));
    }

    #[test]
    fn the_authenticated_path_opens_before_it_dispatches() {
        let src = include_str!("agent.rs");
        let open = src.find("ctx.session.open(cipher)").expect("authenticated branch opens");
        let parse = src[open..].find("serde_json::from_slice(&plaintext)").expect("then parses") + open;
        let dispatch = src[parse..].find("handle(ctx, cmd).await").expect("then dispatches") + parse;
        assert!(open < parse && parse < dispatch);
        assert!(src[open..parse].contains("room_session::log_rejected(&e)"));
    }

    #[test]
    fn rejection_reasons_are_fixed_codes() {
        assert_eq!(reject_reason(&E2eError::Replay), ("replay", true));
        assert_eq!(reject_reason(&E2eError::Reflected), ("reflected", true));
        assert_eq!(reject_reason(&E2eError::UnsupportedVersion(1)), ("bad_version", true));
        assert_eq!(reject_reason(&E2eError::Decrypt), ("decrypt", false));
        assert_eq!(reject_reason(&E2eError::BadFrame), ("malformed", false));
        assert_eq!(reject_reason(&E2eError::Base64), ("malformed", false));
    }

    /// No log line in the E2E paths carries a cipher, counter, key or the raw error.
    #[test]
    fn no_secret_material_is_logged() {
        for (name, src) in [("room_session.rs", include_str!("room_session.rs")), ("room_gate.rs", include_str!("room_gate.rs"))] {
            let body = src.split("#[cfg(test)]\nmod tests").next().unwrap();
            for (i, chunk) in body.split("tracing::").skip(1).enumerate() {
                let call = &chunk[..chunk.find(';').unwrap_or(chunk.len())];
                for banned in ["cipher", "counter =", "key", "%e", "?e", "nonce", "psk", "plaintext", "secret"] {
                    assert!(!call.contains(banned), "{name} tracing call #{i} mentions `{banned}`: {call}");
                }
            }
        }
    }
}
