//! Host login-identity proof for `create_pair`.
//!
//! The relay sends each connection a random `challenge` in its register ack.
//! A Host that has a login identity (Ed25519) signs
//! `listen_message(challenge, slot, code)` and sends the public key and the
//! signature in `create_pair` (`host_key` / `host_sig`). A valid proof lets the
//! relay bind the code to that key, so another Host cannot take it over
//! (`binding.rs`).
//!
//! The message format duplicates `remote_e2e::relay_listen_message` on purpose
//! (the relay builds from `relay/` alone); a shared vector pins both.

use dryoc::classic::crypto_sign::crypto_sign_verify_detached;
use dryoc::rng::copy_randombytes;

/// Domain-separation label; same bytes as `remote_e2e::RELAY_LISTEN_CONTEXT`.
pub const RELAY_LISTEN_CONTEXT: &[u8] = b"puppeteer-relay-listen/v1";

/// An Ed25519 public key that proved itself on a connection.
pub type HostKey = [u8; 32];

/// `RELAY_LISTEN_CONTEXT ‖ challenge ‖ u16be(len slot) ‖ slot ‖ u16be(len code) ‖ code`.
pub fn listen_message(challenge: &[u8; 32], slot: &str, code: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(RELAY_LISTEN_CONTEXT.len() + 32 + 4 + slot.len() + code.len());
    m.extend_from_slice(RELAY_LISTEN_CONTEXT);
    m.extend_from_slice(challenge);
    for part in [slot.as_bytes(), code.as_bytes()] {
        let len = u16::try_from(part.len()).unwrap_or(u16::MAX);
        m.extend_from_slice(&len.to_be_bytes());
        m.extend_from_slice(part);
    }
    m
}

/// The key `host_key_hex` when `sig_hex` is its valid signature over this
/// listen; `None` for anything malformed or unauthentic.
pub fn verify_listen(host_key_hex: &str, sig_hex: &str, challenge: &[u8; 32], slot: &str, code: &str) -> Option<HostKey> {
    let key: HostKey = hex_decode(host_key_hex)?.try_into().ok()?;
    let sig: [u8; 64] = hex_decode(sig_hex)?.try_into().ok()?;
    crypto_sign_verify_detached(&sig, &listen_message(challenge, slot, code), &key).ok()?;
    Some(key)
}

/// Per-connection proof state: the challenge this connection was given and the
/// one key it proved (a connection speaks for a single Host).
pub struct ConnProof {
    challenge: [u8; 32],
    proven: Option<HostKey>,
}

impl ConnProof {
    /// A fresh random challenge for a new connection.
    pub fn new() -> Self {
        let mut challenge = [0u8; 32];
        copy_randombytes(&mut challenge);
        Self::with_challenge(challenge)
    }

    /// Fixed challenge, for tests.
    pub fn with_challenge(challenge: [u8; 32]) -> Self {
        ConnProof { challenge, proven: None }
    }

    /// Hex form sent in the register ack.
    pub fn challenge_hex(&self) -> String {
        hex_encode(&self.challenge)
    }

    /// The identity this `create_pair` proves, or `None` (identity-less) when
    /// the fields are missing, malformed, signed over another challenge, or
    /// name a second key on this connection. Failing toward identity-less is
    /// safe: it can never take a bound code.
    pub fn identity_for(&mut self, host_key: Option<&str>, host_sig: Option<&str>, slot: &str, code: &str) -> Option<HostKey> {
        let (key_hex, sig_hex) = (host_key?, host_sig?);
        let key = verify_listen(key_hex, sig_hex, &self.challenge, slot, code)?;
        match self.proven {
            Some(p) if p != key => None,
            _ => {
                self.proven = Some(key);
                Some(key)
            }
        }
    }
}

impl Default for ConnProof {
    fn default() -> Self {
        Self::new()
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dryoc::classic::crypto_sign::{crypto_sign_detached, crypto_sign_seed_keypair};

    // Same constants as remote-e2e/vectors/login_identity.json.
    const SEED: [u8; 32] = {
        let mut s = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            s[i] = 0x40 + i as u8;
            i += 1;
        }
        s
    };
    const CODE: &str = "puppeteer-login-v1/mac-mini";
    const PUBLIC_HEX: &str = "2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d";
    const LISTEN_MESSAGE_HEX: &str = "7075707065746565722d72656c61792d6c697374656e2f7631a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf00056c6f67696e001b7075707065746565722d6c6f67696e2d76312f6d61632d6d696e69";
    const LISTEN_SIG_HEX: &str = "99540245d9060277659b175f4ca71468c085e1e52abcaa82b2c8be5bd4480e84340e8f88975b15889e1faf029de969586b2af1e4f4830a14595919c698e69c03";

    fn challenge() -> [u8; 32] {
        std::array::from_fn(|i| 0xa0 + i as u8)
    }

    fn sign(seed: &[u8; 32], msg: &[u8]) -> (String, String) {
        let (pk, sk) = crypto_sign_seed_keypair(seed);
        let mut sig = [0u8; 64];
        crypto_sign_detached(&mut sig, msg, &sk).expect("sign");
        (hex_encode(&pk), hex_encode(&sig))
    }

    #[test]
    fn listen_message_matches_the_shared_vector() {
        assert_eq!(hex_encode(&listen_message(&challenge(), "login", CODE)), LISTEN_MESSAGE_HEX);
        let (pk, sig) = sign(&SEED, &listen_message(&challenge(), "login", CODE));
        assert_eq!(pk, PUBLIC_HEX);
        assert_eq!(sig, LISTEN_SIG_HEX);
    }

    #[test]
    fn the_vector_signature_verifies_and_tampering_does_not() {
        let c = challenge();
        assert!(verify_listen(PUBLIC_HEX, LISTEN_SIG_HEX, &c, "login", CODE).is_some());
        assert!(verify_listen(PUBLIC_HEX, LISTEN_SIG_HEX, &c, "", CODE).is_none(), "other slot");
        assert!(verify_listen(PUBLIC_HEX, LISTEN_SIG_HEX, &c, "login", "puppeteer-login-v1").is_none(), "other code");
        assert!(verify_listen(PUBLIC_HEX, LISTEN_SIG_HEX, &[0u8; 32], "login", CODE).is_none(), "other challenge");
        assert!(verify_listen("zz", LISTEN_SIG_HEX, &c, "login", CODE).is_none());
        assert!(verify_listen(PUBLIC_HEX, &LISTEN_SIG_HEX[..126], &c, "login", CODE).is_none());
        assert!(verify_listen(&PUBLIC_HEX[..62], LISTEN_SIG_HEX, &c, "login", CODE).is_none());
    }

    #[test]
    fn a_connection_proves_one_key_and_only_over_its_own_challenge() {
        let mut proof = ConnProof::with_challenge(challenge());
        assert_eq!(proof.challenge_hex().len(), 64);
        assert!(proof.identity_for(None, None, "login", CODE).is_none());
        assert!(proof.identity_for(Some(PUBLIC_HEX), None, "login", CODE).is_none());
        let key = proof.identity_for(Some(PUBLIC_HEX), Some(LISTEN_SIG_HEX), "login", CODE);
        assert!(key.is_some());
        // A second, otherwise valid key on the same connection is identity-less.
        let (pk2, sig2) = sign(&[7u8; 32], &listen_message(&challenge(), "", "session-code"));
        assert!(proof.identity_for(Some(&pk2), Some(&sig2), "", "session-code").is_none());
        // The first key keeps working for its other codes.
        let (pk1, sig1) = sign(&SEED, &listen_message(&challenge(), "", "session-code"));
        assert_eq!(proof.identity_for(Some(&pk1), Some(&sig1), "", "session-code"), key);
        // A proof made for another connection's challenge is refused.
        let mut other = ConnProof::new();
        assert!(other.identity_for(Some(PUBLIC_HEX), Some(LISTEN_SIG_HEX), "login", CODE).is_none());
    }
}
