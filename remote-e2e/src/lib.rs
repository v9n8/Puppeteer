//! Puppeteer Remote Control — E2E crypto contract (spec: `docs/remote-e2e-spec.md`).
//!
//! Provides the shared, cross-compatible (Rust ↔ TS) encryption layer between a
//! Puppeteer Host and a Controller. The relay only ever sees the base64 `cipher`
//! produced here (SRS SEC-006 / CON-04 / AC-19). We NEVER implement crypto
//! primitives by hand — everything routes through `dryoc` (libsodium-compatible):
//!
//! - KEX:  X25519 ECDH, ephemeral per session (forward secrecy).
//! - KDF:  BLAKE2b keyed with the pairing `psk` (defeats a relay MITM).
//! - AEAD: XChaCha20-Poly1305-IETF, 24-byte nonce, never reused.
//!
//! Frame layout of the decoded `cipher` (see spec §4):
//! `version(1B) | nonce(24B) | aead_ct`, with the version byte bound as AEAD
//! associated data. The session channel uses framing v2 ([`v2`]): directional
//! keys and an authenticated counter; v1 stays for the login channel.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use dryoc::classic::crypto_aead_xchacha20poly1305_ietf::{
    crypto_aead_xchacha20poly1305_ietf_decrypt, crypto_aead_xchacha20poly1305_ietf_encrypt,
};
use dryoc::classic::crypto_box::crypto_box_keypair;
use dryoc::classic::crypto_core::crypto_scalarmult;
use dryoc::classic::crypto_generichash::crypto_generichash;
use dryoc::classic::crypto_sign::{
    crypto_sign_detached, crypto_sign_seed_keypair, crypto_sign_verify_detached,
};
use dryoc::rng::copy_randombytes;

pub mod v2;
pub use v2::{Role, SessionV2, E2E_VERSION_V2};

/// Wire format version carried as the first byte of every frame (spec §2).
pub const E2E_VERSION: u8 = 0x01;
/// Domain-separation label mixed into the session-key KDF (spec §3).
pub const CONTEXT: &[u8] = b"puppeteer-remote-e2e/v1";
/// Domain-separation label for the host fingerprint (spec §3).
pub const FP_CONTEXT: &[u8] = b"puppeteer-host-fp/v1";
/// Domain-separation label for the two-layer (link_secret + OTP) psk KDF.
pub const OTP_KDF_CONTEXT: &[u8] = b"puppeteer-remote-otp/v1";

/// Domain-separation label of the message a Host login identity signs in a
/// password-login `hs_offer` (binds the ephemeral key and salt to the code).
pub const LOGIN_OFFER_CONTEXT: &[u8] = b"puppeteer-login-offer/v1";
/// Domain-separation label of the message a Host login identity signs to prove
/// itself to the relay when listening on a code. The relay duplicates this
/// format (`relay/src/identity.rs`); a shared vector pins both.
pub const RELAY_LISTEN_CONTEXT: &[u8] = b"puppeteer-relay-listen/v1";
/// Ed25519 detached signature length.
pub const SIG_LEN: usize = 64;

/// X25519 / AEAD key length.
pub const KEY_LEN: usize = 32;
/// XChaCha20-Poly1305 nonce length.
pub const NONCE_LEN: usize = 24;
/// Poly1305 tag length.
pub const TAG_LEN: usize = 16;
/// X25519 public/secret key length.
pub const PUB_LEN: usize = 32;

/// Errors surfaced by the E2E layer. No panics, no `unwrap` in library code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum E2eError {
    /// A key/psk/nonce was given with the wrong byte length.
    BadLength {
        /// Which field was wrong.
        what: &'static str,
        /// Expected byte length.
        expected: usize,
        /// Actual byte length received.
        got: usize,
    },
    /// The decoded frame was too short or structurally invalid.
    BadFrame,
    /// The frame carried a version this build does not understand.
    UnsupportedVersion(u8),
    /// The `cipher` string was not valid base64.
    Base64,
    /// X25519 produced an all-zero shared secret (low-order point) — rejected.
    WeakKex,
    /// AEAD decryption / authentication failed (tampered or wrong key).
    Decrypt,
    /// A v2 frame whose counter is not newer than the last accepted one.
    Replay,
    /// A v2 frame sealed by this same side, fed back to it.
    Reflected,
    /// The v2 send counter has no value left; the session must end.
    CounterExhausted,
}

impl core::fmt::Display for E2eError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            E2eError::BadLength {
                what,
                expected,
                got,
            } => write!(f, "bad length for {what}: expected {expected}, got {got}"),
            E2eError::BadFrame => write!(f, "malformed cipher frame"),
            E2eError::UnsupportedVersion(v) => write!(f, "unsupported e2e version: {v}"),
            E2eError::Base64 => write!(f, "cipher is not valid base64"),
            E2eError::WeakKex => write!(f, "x25519 shared secret is degenerate"),
            E2eError::Decrypt => write!(f, "aead authentication failed"),
            E2eError::Replay => write!(f, "replayed or reordered frame"),
            E2eError::Reflected => write!(f, "frame sealed by this side"),
            E2eError::CounterExhausted => write!(f, "send counter exhausted"),
        }
    }
}

impl std::error::Error for E2eError {}

/// An ephemeral X25519 keypair for one remote session.
#[derive(Clone)]
pub struct Keypair {
    /// Public key, safe to send over the relay.
    pub public: [u8; PUB_LEN],
    /// Secret key. Kept private; dropped at end of session (forward secrecy).
    pub secret: [u8; PUB_LEN],
}

impl Keypair {
    /// Generates a fresh ephemeral keypair using the OS RNG.
    #[must_use]
    pub fn generate() -> Self {
        let (public, secret) = crypto_box_keypair();
        Keypair { public, secret }
    }

    /// Reconstructs a keypair from raw bytes (used to load test vectors).
    ///
    /// # Errors
    /// Returns [`E2eError::BadLength`] if either slice is not [`PUB_LEN`] bytes.
    pub fn from_bytes(public: &[u8], secret: &[u8]) -> Result<Self, E2eError> {
        Ok(Keypair {
            public: to_array::<PUB_LEN>(public, "public key")?,
            secret: to_array::<PUB_LEN>(secret, "secret key")?,
        })
    }
}

/// A derived session, holding the symmetric key for seal/open.
///
/// The key is derived once from the ECDH shared secret + `psk`; individual
/// messages get a fresh random nonce.
pub struct Session {
    key: [u8; KEY_LEN],
}

impl Session {
    /// Runs the handshake (spec §3) and derives the session key.
    ///
    /// `psk` is the pairing pre-shared key (out-of-band via QR); `my_keypair`
    /// is this side's ephemeral keypair; `their_public` is the peer's ephemeral
    /// public key received over the relay.
    ///
    /// # Errors
    /// - [`E2eError::BadLength`] if `psk` or `their_public` has the wrong size.
    /// - [`E2eError::WeakKex`] if the peer sent a low-order public key.
    pub fn new(psk: &[u8], my_keypair: &Keypair, their_public: &[u8]) -> Result<Self, E2eError> {
        if psk.is_empty() {
            return Err(E2eError::BadLength {
                what: "psk",
                expected: 1,
                got: 0,
            });
        }
        let their_public = to_array::<PUB_LEN>(their_public, "peer public key")?;

        // dh = X25519(my_secret, their_public)
        let mut dh = [0u8; PUB_LEN];
        crypto_scalarmult(&mut dh, &my_keypair.secret, &their_public)
            .map_err(|_| E2eError::WeakKex)?;

        // Sort the two public keys so both roles derive the same key.
        let (lo, hi) = sort_pair(&my_keypair.public, &their_public);

        // material = CONTEXT || pk_lo || pk_hi || dh
        let mut material = Vec::with_capacity(CONTEXT.len() + PUB_LEN * 3);
        material.extend_from_slice(CONTEXT);
        material.extend_from_slice(&lo);
        material.extend_from_slice(&hi);
        material.extend_from_slice(&dh);

        // K = BLAKE2b(key = psk, input = material)
        let mut key = [0u8; KEY_LEN];
        crypto_generichash(&mut key, &material, Some(psk)).map_err(|_| E2eError::BadFrame)?;

        Ok(Session { key })
    }

    /// The derived 32-byte session key (exposed for test-vector checks only).
    #[must_use]
    pub fn key_bytes(&self) -> [u8; KEY_LEN] {
        self.key
    }

    /// Seals `plaintext` into a base64 `cipher` with a fresh random nonce.
    #[must_use]
    pub fn seal(&self, plaintext: &[u8]) -> String {
        let mut nonce = [0u8; NONCE_LEN];
        copy_randombytes(&mut nonce);
        self.seal_with_nonce(plaintext, &nonce)
            .unwrap_or_default()
    }

    /// Seals with a caller-supplied nonce. Deterministic — used by test vectors.
    ///
    /// # Errors
    /// [`E2eError::BadLength`] if `nonce` is not [`NONCE_LEN`] bytes.
    pub fn seal_with_nonce(&self, plaintext: &[u8], nonce: &[u8]) -> Result<String, E2eError> {
        let nonce = to_array::<NONCE_LEN>(nonce, "nonce")?;
        let ad = [E2E_VERSION];

        let mut aead_ct = vec![0u8; plaintext.len() + TAG_LEN];
        crypto_aead_xchacha20poly1305_ietf_encrypt(
            &mut aead_ct,
            plaintext,
            Some(&ad),
            &nonce,
            &self.key,
        )
        .map_err(|_| E2eError::BadFrame)?;

        let mut frame = Vec::with_capacity(1 + NONCE_LEN + aead_ct.len());
        frame.push(E2E_VERSION);
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&aead_ct);
        Ok(B64.encode(frame))
    }

    /// Opens a base64 `cipher` back into plaintext bytes.
    ///
    /// # Errors
    /// - [`E2eError::Base64`] if not valid base64.
    /// - [`E2eError::BadFrame`] if the frame is too short.
    /// - [`E2eError::UnsupportedVersion`] if the version byte is unknown.
    /// - [`E2eError::Decrypt`] if authentication fails.
    pub fn open(&self, cipher_b64: &str) -> Result<Vec<u8>, E2eError> {
        let frame = B64.decode(cipher_b64).map_err(|_| E2eError::Base64)?;
        if frame.len() < 1 + NONCE_LEN + TAG_LEN {
            return Err(E2eError::BadFrame);
        }
        let version = frame[0];
        if version != E2E_VERSION {
            return Err(E2eError::UnsupportedVersion(version));
        }
        let nonce = to_array::<NONCE_LEN>(&frame[1..1 + NONCE_LEN], "nonce")?;
        let aead_ct = &frame[1 + NONCE_LEN..];
        let ad = [E2E_VERSION];

        let mut plaintext = vec![0u8; aead_ct.len() - TAG_LEN];
        crypto_aead_xchacha20poly1305_ietf_decrypt(
            &mut plaintext,
            aead_ct,
            Some(&ad),
            &nonce,
            &self.key,
        )
        .map_err(|_| E2eError::Decrypt)?;
        Ok(plaintext)
    }
}

/// A Host's long-term Ed25519 login identity. The seed is persisted by the
/// app; the expanded secret never leaves this struct.
#[derive(Clone)]
pub struct Identity {
    /// Ed25519 public key, safe to publish.
    pub public: [u8; PUB_LEN],
    secret: [u8; SIG_LEN],
}

impl Identity {
    /// Rebuilds the key pair from its 32-byte seed (deterministic).
    #[must_use]
    pub fn from_seed(seed: &[u8; KEY_LEN]) -> Self {
        let (public, secret) = crypto_sign_seed_keypair(seed);
        Identity { public, secret }
    }

    /// A fresh random seed from the OS RNG.
    #[must_use]
    pub fn generate_seed() -> [u8; KEY_LEN] {
        let mut seed = [0u8; KEY_LEN];
        copy_randombytes(&mut seed);
        seed
    }

    /// Detached Ed25519 signature over `msg` (deterministic, libsodium-compatible).
    #[must_use]
    pub fn sign(&self, msg: &[u8]) -> [u8; SIG_LEN] {
        let mut sig = [0u8; SIG_LEN];
        // Fixed-size inputs: dryoc documents this as infallible; on the
        // unreachable error the zero signature simply fails verification.
        let _ = crypto_sign_detached(&mut sig, msg, &self.secret);
        sig
    }
}

/// Verifies a detached Ed25519 signature.
///
/// # Errors
/// - [`E2eError::BadLength`] if `public` or `sig` has the wrong size.
/// - [`E2eError::Decrypt`] if the signature does not authenticate `msg`.
pub fn verify(public: &[u8], msg: &[u8], sig: &[u8]) -> Result<(), E2eError> {
    let public = to_array::<PUB_LEN>(public, "identity public key")?;
    let sig = to_array::<SIG_LEN>(sig, "signature")?;
    crypto_sign_verify_detached(&sig, msg, &public).map_err(|_| E2eError::Decrypt)
}

/// The message a login identity signs in a password-login offer:
/// `LOGIN_OFFER_CONTEXT ‖ u16be(len code) ‖ code ‖ eph_pub ‖ u16be(len salt) ‖ salt`
/// (salt length 0 when the offer carries none).
#[must_use]
pub fn login_offer_message(login_code: &str, eph_pub: &[u8; PUB_LEN], salt: Option<&[u8]>) -> Vec<u8> {
    let salt = salt.unwrap_or_default();
    let mut m = Vec::with_capacity(LOGIN_OFFER_CONTEXT.len() + 4 + login_code.len() + PUB_LEN + salt.len());
    m.extend_from_slice(LOGIN_OFFER_CONTEXT);
    push_len_prefixed(&mut m, login_code.as_bytes());
    m.extend_from_slice(eph_pub);
    push_len_prefixed(&mut m, salt);
    m
}

/// The message a login identity signs to listen on `code` in `slot` over the
/// relay connection that issued `challenge`:
/// `RELAY_LISTEN_CONTEXT ‖ challenge ‖ u16be(len slot) ‖ slot ‖ u16be(len code) ‖ code`.
#[must_use]
pub fn relay_listen_message(challenge: &[u8; KEY_LEN], slot: &str, code: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(RELAY_LISTEN_CONTEXT.len() + KEY_LEN + 4 + slot.len() + code.len());
    m.extend_from_slice(RELAY_LISTEN_CONTEXT);
    m.extend_from_slice(challenge);
    push_len_prefixed(&mut m, slot.as_bytes());
    push_len_prefixed(&mut m, code.as_bytes());
    m
}

/// Appends `u16be(len) ‖ bytes`. Inputs are short wire strings; anything longer
/// than `u16::MAX` is truncated in the length only, which makes the message
/// unique-but-wrong rather than panicking.
fn push_len_prefixed(m: &mut Vec<u8>, bytes: &[u8]) {
    let len = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    m.extend_from_slice(&len.to_be_bytes());
    m.extend_from_slice(bytes);
}

/// Computes the hex host fingerprint from the host's ephemeral public key
/// (spec §3). Controllers compare this against the value read from the QR to
/// authenticate the Host and detect a relay MITM (SEC-006).
///
/// # Errors
/// [`E2eError::BadLength`] if `host_public` is not [`PUB_LEN`] bytes.
pub fn host_fingerprint(host_public: &[u8]) -> Result<String, E2eError> {
    let host_public = to_array::<PUB_LEN>(host_public, "host public key")?;
    let mut input = Vec::with_capacity(FP_CONTEXT.len() + PUB_LEN);
    input.extend_from_slice(FP_CONTEXT);
    input.extend_from_slice(&host_public);
    let mut out = [0u8; 32];
    crypto_generichash(&mut out, &input, None).map_err(|_| E2eError::BadFrame)?;
    Ok(hex_encode(&out))
}

/// Derives the effective pre-shared key fed to [`Session::new`] from a
/// high-entropy `link_secret_hex` (carried out-of-band in the session link) and
/// a short `secret2` (the OTP shown on the Host during pairing, or the durable
/// `session_secret` on token reconnect). Both peers MUST feed byte-identical
/// inputs, so the OTP/session-secret is a KDF key rather than a compared value:
/// a wrong OTP simply yields a different key and every `open` fails (no oracle).
///
/// `K_psk = BLAKE2b-256(key = link_secret_hex bytes, input = OTP_KDF_CONTEXT || secret2 bytes)`
///
/// The high-entropy `link_secret_hex` (64 hex chars) is the keyed-hash key —
/// BLAKE2b requires a key of 16..=64 bytes, which a short OTP could not satisfy,
/// so the OTP/session-secret goes in the input instead. Returns a fixed 32-byte
/// key (always non-empty, always ≤ BLAKE2b's key ceiling) that plugs straight
/// into [`Session::new`] as the `psk`.
#[must_use]
pub fn derive_effective_psk(link_secret_hex: &str, secret2: &str) -> [u8; KEY_LEN] {
    let mut input = Vec::with_capacity(OTP_KDF_CONTEXT.len() + secret2.len());
    input.extend_from_slice(OTP_KDF_CONTEXT);
    input.extend_from_slice(secret2.as_bytes());
    let mut out = [0u8; KEY_LEN];
    // link_secret_hex (64 bytes) is the keyed-hash key. On the (unreachable)
    // error path `out` stays zeroed, which just makes the derived session key
    // wrong → open fails safely.
    let _ = crypto_generichash(&mut out, &input, Some(link_secret_hex.as_bytes()));
    out
}

// ---- helpers ----

/// Converts a slice into a fixed array, erroring on length mismatch.
pub(crate) fn to_array<const N: usize>(slice: &[u8], what: &'static str) -> Result<[u8; N], E2eError> {
    slice.try_into().map_err(|_| E2eError::BadLength {
        what,
        expected: N,
        got: slice.len(),
    })
}

/// Lexicographic sort of two public keys → deterministic KDF input.
fn sort_pair(a: &[u8; PUB_LEN], b: &[u8; PUB_LEN]) -> ([u8; PUB_LEN], [u8; PUB_LEN]) {
    if a <= b {
        (*a, *b)
    } else {
        (*b, *a)
    }
}

/// Lowercase hex encoding (no external dep).
#[must_use]
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Decodes a lowercase/uppercase hex string into bytes (for loading vectors).
///
/// # Errors
/// Returns [`E2eError::BadFrame`] on odd length or non-hex characters.
pub fn hex_decode(s: &str) -> Result<Vec<u8>, E2eError> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(E2eError::BadFrame);
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_val(pair[0])?;
        let lo = hex_val(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_val(c: u8) -> Result<u8, E2eError> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(E2eError::BadFrame),
    }
}
