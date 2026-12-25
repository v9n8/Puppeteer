//! E2E framing v2: directional keys, an authenticated per-direction counter and
//! a Host per-room nonce in the key derivation.
//!
//! v1 ([`crate::Session`]) uses one key for both directions and binds only the
//! version byte, so a relay can replay a frame, reflect it to its author, or
//! carry a recorded room into a new one. v2 closes those:
//!
//! - KDF: `root = BLAKE2b(key = psk, CONTEXT_V2 ‖ 0x02 ‖ host_pub ‖ controller_pub ‖ room_nonce ‖ dh)`,
//!   then one key per direction `BLAKE2b(key = root, label)`.
//! - Frame: `0x02 ‖ dir(1) ‖ counter(u64 BE) ‖ nonce(24) ‖ aead_ct`; the 10-byte
//!   header is the AEAD associated data.
//! - Receiver: accepts only a counter above the highest it has accepted (gaps
//!   allowed); a rejected frame changes nothing.

use std::sync::atomic::{AtomicU64, Ordering};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use dryoc::classic::crypto_aead_xchacha20poly1305_ietf::{
    crypto_aead_xchacha20poly1305_ietf_decrypt, crypto_aead_xchacha20poly1305_ietf_encrypt,
};
use dryoc::classic::crypto_core::crypto_scalarmult;
use dryoc::classic::crypto_generichash::crypto_generichash;
use dryoc::rng::copy_randombytes;

use crate::{to_array, E2eError, Keypair, KEY_LEN, NONCE_LEN, PUB_LEN, TAG_LEN};

/// Wire format version of a v2 frame (first byte).
pub const E2E_VERSION_V2: u8 = 0x02;
/// Domain-separation label of the v2 root-key KDF.
pub const CONTEXT_V2: &[u8] = b"puppeteer-remote-e2e/v2";
/// Label of the Host → Controller key.
pub const LABEL_H2C: &[u8] = b"puppeteer-remote-e2e/v2/host-to-controller";
/// Label of the Controller → Host key.
pub const LABEL_C2H: &[u8] = b"puppeteer-remote-e2e/v2/controller-to-host";
/// Direction byte of a Host → Controller frame.
pub const DIR_H2C: u8 = 0x01;
/// Direction byte of a Controller → Host frame.
pub const DIR_C2H: u8 = 0x02;
/// `version ‖ dir ‖ u64 counter` — authenticated as AEAD associated data.
pub const HEADER_LEN: usize = 10;
/// Length of the Host's per-room nonce.
pub const ROOM_NONCE_LEN: usize = 32;

/// Which end of the session this side is. Roles are explicit (no key sorting),
/// so each side knows which direction key it sends with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The desktop app that runs commands.
    Host,
    /// The web page or remote desktop window.
    Controller,
}

/// A v2 session: one key per direction plus the two counters.
///
/// The counters are atomics so the type is `Sync` and can be shared behind an
/// `Arc` without a lock. Valid counters are `0 ..= u64::MAX - 1`; `u64::MAX` is
/// never sent and the counter never wraps.
pub struct SessionV2 {
    send_key: [u8; KEY_LEN],
    recv_key: [u8; KEY_LEN],
    send_dir: u8,
    recv_dir: u8,
    send_next: AtomicU64,
    recv_next: AtomicU64,
}

impl SessionV2 {
    /// Derives both direction keys (see the module doc). Both counters start at 0.
    ///
    /// # Errors
    /// - [`E2eError::BadLength`] if `psk` is empty, or `their_public` /
    ///   `room_nonce` has the wrong size.
    /// - [`E2eError::WeakKex`] if the peer sent a low-order public key.
    pub fn new(
        role: Role,
        psk: &[u8],
        my_keypair: &Keypair,
        their_public: &[u8],
        room_nonce: &[u8],
    ) -> Result<Self, E2eError> {
        if psk.is_empty() {
            return Err(E2eError::BadLength {
                what: "psk",
                expected: 1,
                got: 0,
            });
        }
        let their_public = to_array::<PUB_LEN>(their_public, "peer public key")?;
        let room_nonce = to_array::<ROOM_NONCE_LEN>(room_nonce, "room nonce")?;

        let mut dh = [0u8; PUB_LEN];
        crypto_scalarmult(&mut dh, &my_keypair.secret, &their_public)
            .map_err(|_| E2eError::WeakKex)?;

        let (host_pub, controller_pub) = match role {
            Role::Host => (my_keypair.public, their_public),
            Role::Controller => (their_public, my_keypair.public),
        };
        let mut material = Vec::with_capacity(CONTEXT_V2.len() + 1 + PUB_LEN * 3 + ROOM_NONCE_LEN);
        material.extend_from_slice(CONTEXT_V2);
        material.push(E2E_VERSION_V2);
        material.extend_from_slice(&host_pub);
        material.extend_from_slice(&controller_pub);
        material.extend_from_slice(&room_nonce);
        material.extend_from_slice(&dh);

        let mut root = [0u8; KEY_LEN];
        crypto_generichash(&mut root, &material, Some(psk)).map_err(|_| E2eError::BadFrame)?;
        let mut k_h2c = [0u8; KEY_LEN];
        crypto_generichash(&mut k_h2c, LABEL_H2C, Some(&root)).map_err(|_| E2eError::BadFrame)?;
        let mut k_c2h = [0u8; KEY_LEN];
        crypto_generichash(&mut k_c2h, LABEL_C2H, Some(&root)).map_err(|_| E2eError::BadFrame)?;

        let (send_key, recv_key, send_dir, recv_dir) = match role {
            Role::Host => (k_h2c, k_c2h, DIR_H2C, DIR_C2H),
            Role::Controller => (k_c2h, k_h2c, DIR_C2H, DIR_H2C),
        };
        Ok(SessionV2 {
            send_key,
            recv_key,
            send_dir,
            recv_dir,
            send_next: AtomicU64::new(0),
            recv_next: AtomicU64::new(0),
        })
    }

    /// Starts the send counter at `next` (tests and vectors: gaps, exhaustion).
    #[doc(hidden)]
    #[must_use]
    pub fn with_send_counter(self, next: u64) -> Self {
        self.send_next.store(next, Ordering::SeqCst);
        self
    }

    /// The send key (exposed for test-vector checks only).
    #[must_use]
    pub fn send_key_bytes(&self) -> [u8; KEY_LEN] {
        self.send_key
    }

    /// The receive key (exposed for test-vector checks only).
    #[must_use]
    pub fn recv_key_bytes(&self) -> [u8; KEY_LEN] {
        self.recv_key
    }

    /// Seals `plaintext` with a fresh random nonce and the next send counter.
    ///
    /// # Errors
    /// [`E2eError::CounterExhausted`] once every counter has been used.
    pub fn seal(&self, plaintext: &[u8]) -> Result<String, E2eError> {
        let mut nonce = [0u8; NONCE_LEN];
        copy_randombytes(&mut nonce);
        self.seal_with_nonce(plaintext, &nonce)
    }

    /// Seals with a caller-supplied nonce (deterministic, for vectors). Still
    /// takes the next send counter.
    ///
    /// # Errors
    /// - [`E2eError::BadLength`] if `nonce` is not [`NONCE_LEN`] bytes.
    /// - [`E2eError::CounterExhausted`] once every counter has been used.
    pub fn seal_with_nonce(&self, plaintext: &[u8], nonce: &[u8]) -> Result<String, E2eError> {
        let nonce = to_array::<NONCE_LEN>(nonce, "nonce")?;
        let counter = advance(&self.send_next, |n| (n < u64::MAX).then(|| n + 1))
            .ok_or(E2eError::CounterExhausted)?;

        let mut frame = Vec::with_capacity(HEADER_LEN + NONCE_LEN + plaintext.len() + TAG_LEN);
        frame.push(E2E_VERSION_V2);
        frame.push(self.send_dir);
        frame.extend_from_slice(&counter.to_be_bytes());
        let mut aead_ct = vec![0u8; plaintext.len() + TAG_LEN];
        crypto_aead_xchacha20poly1305_ietf_encrypt(
            &mut aead_ct,
            plaintext,
            Some(&frame[..HEADER_LEN]),
            &nonce,
            &self.send_key,
        )
        .map_err(|_| E2eError::BadFrame)?;
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&aead_ct);
        Ok(B64.encode(frame))
    }

    /// Opens a v2 `cipher`. Only an authenticated frame whose counter is above
    /// the highest accepted one moves the receive window.
    ///
    /// # Errors
    /// - [`E2eError::Base64`] / [`E2eError::BadFrame`] on a malformed frame.
    /// - [`E2eError::UnsupportedVersion`] if the version byte is not `0x02`.
    /// - [`E2eError::Reflected`] if this side sealed the frame.
    /// - [`E2eError::Replay`] if the counter is not newer than the last accepted.
    /// - [`E2eError::Decrypt`] if authentication fails.
    pub fn open(&self, cipher_b64: &str) -> Result<Vec<u8>, E2eError> {
        let frame = B64.decode(cipher_b64).map_err(|_| E2eError::Base64)?;
        if frame.len() < HEADER_LEN + NONCE_LEN + TAG_LEN {
            return Err(E2eError::BadFrame);
        }
        if frame[0] != E2E_VERSION_V2 {
            return Err(E2eError::UnsupportedVersion(frame[0]));
        }
        if frame[1] == self.send_dir {
            return Err(E2eError::Reflected);
        }
        if frame[1] != self.recv_dir {
            return Err(E2eError::BadFrame);
        }
        let counter = u64::from_be_bytes(to_array::<8>(&frame[2..HEADER_LEN], "counter")?);
        if counter == u64::MAX {
            return Err(E2eError::BadFrame);
        }
        // Cheap early-out on the unauthenticated header: a relay can always
        // drop a frame, but it cannot make one accepted this way.
        if counter < self.recv_next.load(Ordering::SeqCst) {
            return Err(E2eError::Replay);
        }
        let nonce = to_array::<NONCE_LEN>(&frame[HEADER_LEN..HEADER_LEN + NONCE_LEN], "nonce")?;
        let aead_ct = &frame[HEADER_LEN + NONCE_LEN..];
        let mut plaintext = vec![0u8; aead_ct.len() - TAG_LEN];
        crypto_aead_xchacha20poly1305_ietf_decrypt(
            &mut plaintext,
            aead_ct,
            Some(&frame[..HEADER_LEN]),
            &nonce,
            &self.recv_key,
        )
        .map_err(|_| E2eError::Decrypt)?;
        // Commit only now; a concurrent open of the same frame loses here.
        advance(&self.recv_next, |cur| (counter >= cur).then(|| counter + 1))
            .ok_or(E2eError::Replay)?;
        Ok(plaintext)
    }
}

/// Atomically replaces the value with `step(value)` and returns the previous
/// value; `None` (no change) when `step` refuses. A plain CAS loop, because the
/// std helper for this was renamed across toolchains.
fn advance(a: &AtomicU64, step: impl Fn(u64) -> Option<u64>) -> Option<u64> {
    let mut cur = a.load(Ordering::SeqCst);
    loop {
        let next = step(cur)?;
        match a.compare_exchange_weak(cur, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(prev) => return Some(prev),
            Err(actual) => cur = actual,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PSK: [u8; 32] = [7u8; 32];
    const N1: [u8; 32] = [1u8; 32];
    const N2: [u8; 32] = [2u8; 32];

    fn pair_with(
        psk: &[u8],
        host: &Keypair,
        ctl: &Keypair,
        nonce: &[u8],
    ) -> (SessionV2, SessionV2) {
        let h = SessionV2::new(Role::Host, psk, host, &ctl.public, nonce).expect("host");
        let c =
            SessionV2::new(Role::Controller, psk, ctl, &host.public, nonce).expect("controller");
        (h, c)
    }

    fn pair() -> (SessionV2, SessionV2) {
        pair_with(&PSK, &Keypair::generate(), &Keypair::generate(), &N1)
    }

    /// Rewrites one byte of a decoded frame and re-encodes it.
    fn flip(cipher: &str, idx: usize, value: u8) -> String {
        let mut f = B64.decode(cipher).expect("b64");
        f[idx] = value;
        B64.encode(f)
    }

    #[test]
    fn both_directions_round_trip_with_distinct_keys() {
        let (h, c) = pair();
        assert_eq!(h.send_key_bytes(), c.recv_key_bytes());
        assert_eq!(h.recv_key_bytes(), c.send_key_bytes());
        assert_ne!(h.send_key_bytes(), h.recv_key_bytes());
        assert_eq!(
            c.open(&h.seal(b"to controller").unwrap()).unwrap(),
            b"to controller"
        );
        assert_eq!(h.open(&c.seal(b"to host").unwrap()).unwrap(), b"to host");
        let f = B64.decode(h.seal(b"x").unwrap()).unwrap();
        assert_eq!((f[0], f[1]), (E2E_VERSION_V2, DIR_H2C));
        assert_eq!(&f[2..10], &1u64.to_be_bytes());
    }

    #[test]
    fn a_replayed_frame_is_rejected_and_the_next_fresh_frame_opens() {
        let (h, c) = pair();
        let c2h = c.seal(b"cmd").unwrap();
        assert!(h.open(&c2h).is_ok());
        assert_eq!(h.open(&c2h), Err(E2eError::Replay));
        assert_eq!(h.open(&c.seal(b"next").unwrap()).unwrap(), b"next");
        let h2c = h.seal(b"out").unwrap();
        assert!(c.open(&h2c).is_ok());
        assert_eq!(c.open(&h2c), Err(E2eError::Replay));
        assert_eq!(c.open(&h.seal(b"more").unwrap()).unwrap(), b"more");
    }

    #[test]
    fn an_older_counter_is_rejected_and_a_gap_is_accepted() {
        let (h, c) = pair();
        // Genuine frames at counters 3, 5 and 7; 3 is held back by the relay.
        let h = h.with_send_counter(3);
        let three = h.seal(b"3").unwrap();
        let h = h.with_send_counter(5);
        let five = h.seal(b"5").unwrap();
        let h = h.with_send_counter(7);
        let seven = h.seal(b"7").unwrap();
        assert!(c.open(&five).is_ok());
        assert_eq!(c.open(&three), Err(E2eError::Replay));
        assert_eq!(c.open(&seven).unwrap(), b"7");
    }

    #[test]
    fn a_frame_fed_back_to_its_author_is_reflected() {
        let (h, c) = pair();
        assert_eq!(h.open(&h.seal(b"ack").unwrap()), Err(E2eError::Reflected));
        assert_eq!(c.open(&c.seal(b"cmd").unwrap()), Err(E2eError::Reflected));
    }

    #[test]
    fn a_reflected_frame_with_its_dir_byte_rewritten_does_not_open() {
        let (h, _) = pair();
        let own = h.seal(b"ack").unwrap();
        assert_eq!(h.open(&flip(&own, 1, DIR_C2H)), Err(E2eError::Decrypt));
    }

    #[test]
    fn altering_any_header_byte_fails() {
        let (h, c) = pair();
        let good = c.seal(b"cmd").unwrap();
        assert_eq!(
            h.open(&flip(&good, 0, 0x01)),
            Err(E2eError::UnsupportedVersion(1))
        );
        assert_eq!(h.open(&flip(&good, 1, DIR_H2C)), Err(E2eError::Reflected));
        assert_eq!(h.open(&flip(&good, 1, 0x07)), Err(E2eError::BadFrame));
        assert_eq!(h.open(&flip(&good, 9, 0x05)), Err(E2eError::Decrypt));
        assert_eq!(h.open(&flip(&good, 2, 0x01)), Err(E2eError::Decrypt));
        // None of the failures moved the window.
        assert_eq!(h.open(&good).unwrap(), b"cmd");
    }

    #[test]
    fn the_counter_never_wraps() {
        let (h, c) = pair();
        let h = h.with_send_counter(u64::MAX - 1);
        let last = h.seal(b"last").unwrap();
        assert_eq!(h.seal(b"over"), Err(E2eError::CounterExhausted));
        assert_eq!(h.seal(b"over"), Err(E2eError::CounterExhausted));
        assert_eq!(c.open(&last).unwrap(), b"last");
    }

    #[test]
    fn a_header_claiming_the_reserved_counter_is_malformed() {
        let (h, c) = pair();
        let good = h.seal(b"x").unwrap();
        let mut f = B64.decode(&good).unwrap();
        f[2..10].copy_from_slice(&u64::MAX.to_be_bytes());
        assert_eq!(c.open(&B64.encode(f)), Err(E2eError::BadFrame));
    }

    #[test]
    fn another_room_nonce_derives_other_keys() {
        let host = Keypair::generate();
        let ctl = Keypair::generate();
        let (h1, c1) = pair_with(&PSK, &host, &ctl, &N1);
        let (h2, c2) = pair_with(&PSK, &host, &ctl, &N2);
        assert_ne!(h1.send_key_bytes(), h2.send_key_bytes());
        assert_ne!(h1.recv_key_bytes(), h2.recv_key_bytes());
        // R1's frames do not open in R2, either way, even at a fresh counter.
        assert_eq!(h2.open(&c1.seal(b"cmd").unwrap()), Err(E2eError::Decrypt));
        assert_eq!(c2.open(&h1.seal(b"out").unwrap()), Err(E2eError::Decrypt));
        // A new room restarts both counters at 0.
        let f = B64.decode(c2.seal(b"first").unwrap()).unwrap();
        assert_eq!(&f[2..10], &0u64.to_be_bytes());
    }

    #[test]
    fn an_altered_room_nonce_or_psk_leaves_no_common_key() {
        let host = Keypair::generate();
        let ctl = Keypair::generate();
        let h = SessionV2::new(Role::Host, &PSK, &host, &ctl.public, &N1).unwrap();
        let c = SessionV2::new(Role::Controller, &PSK, &ctl, &host.public, &N2).unwrap();
        assert_eq!(h.open(&c.seal(b"cmd").unwrap()), Err(E2eError::Decrypt));
        assert_eq!(c.open(&h.seal(b"out").unwrap()), Err(E2eError::Decrypt));
        let wrong = SessionV2::new(Role::Controller, &[8u8; 32], &ctl, &host.public, &N1).unwrap();
        assert_eq!(h.open(&wrong.seal(b"cmd").unwrap()), Err(E2eError::Decrypt));
    }

    #[test]
    fn bad_inputs_are_rejected() {
        let kp = Keypair::generate();
        let other = Keypair::generate();
        assert!(matches!(
            SessionV2::new(Role::Host, &[], &kp, &other.public, &N1),
            Err(E2eError::BadLength { what: "psk", .. })
        ));
        assert!(matches!(
            SessionV2::new(Role::Host, &PSK, &kp, &other.public, &[0u8; 31]),
            Err(E2eError::BadLength {
                what: "room nonce",
                ..
            })
        ));
        let (_, c) = pair();
        assert_eq!(c.open("!!"), Err(E2eError::Base64));
        assert_eq!(c.open(&B64.encode([2u8; 49])), Err(E2eError::BadFrame));
    }

    #[test]
    fn a_v1_frame_is_an_unsupported_version() {
        let host = Keypair::generate();
        let ctl = Keypair::generate();
        let v1 = crate::Session::new(&PSK, &ctl, &host.public).unwrap();
        let h = SessionV2::new(Role::Host, &PSK, &host, &ctl.public, &N1).unwrap();
        assert_eq!(
            h.open(&v1.seal(b"{\"action\":\"authenticate\"}")),
            Err(E2eError::UnsupportedVersion(1))
        );
    }

    #[test]
    fn the_new_errors_name_no_counter() {
        for e in [
            E2eError::Replay,
            E2eError::Reflected,
            E2eError::CounterExhausted,
        ] {
            let s = e.to_string();
            assert!(!s.chars().any(|ch| ch.is_ascii_digit()), "{s}");
        }
    }
}
