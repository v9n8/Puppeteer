//! The Host's long-term login identity (Ed25519, seed in the OS keychain).
//!
//! One key serves two purposes:
//! - it proves this Host to the relay when listening on a code, so another
//!   Host on the same relay cannot take the code over (`relay_proof`);
//! - it signs every password-login offer (`code ‖ eph_pub ‖ salt`), so a
//!   controller that pinned it sends nothing password-derived to anyone else.
//!
//! Controllers learn the pin only over an authenticated E2E channel: the
//! sealed `login_granted` and `session_token` payloads ([`pin`]).

use remote_e2e::{host_fingerprint, login_offer_message, Identity, PUB_LEN};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::remote::{pairing_hex, pairing_unhex};

/// The login identity in a login `hs_offer` (all hex).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OfferIdentity {
    /// Ed25519 public key.
    pub public: String,
    /// `host_fingerprint(public)`, the value controllers pin.
    pub fingerprint: String,
    /// Signature over `login_offer_message(code, host_pub, salt)`.
    pub sig: String,
}

/// What a controller pins for (relay, login code), sent sealed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct IdentityPin {
    /// The login code the pin applies to.
    pub login_code: String,
    pub public: String,
    pub fingerprint: String,
}

/// This Host's login identity, made and stored on first need. `None` when the
/// keychain cannot keep it: the Host then runs without one (no relay proof, no
/// signed offers) rather than with a key that vanishes on restart. Read on the
/// blocking pool: a keychain prompt must not stall an async worker.
pub async fn identity() -> Option<Identity> {
    tokio::task::spawn_blocking(load_identity).await.unwrap_or_else(|e| {
        tracing::warn!(event = "remote_login_identity_unavailable", reason = "task_failed", panicked = e.is_panic());
        None
    })
}

fn load_identity() -> Option<Identity> {
    let seed = crate::secrets::get_or_create_remote_login_identity(|| {
        tracing::info!(event = "remote_login_identity_generated");
        pairing_hex(&Identity::generate_seed())
    })
    // Never the error text: a store read error can quote the keychain item's
    // content, which holds tokens (same rule as `secret_reload`).
    .map_err(|_| tracing::warn!(event = "remote_login_identity_unavailable", reason = "secret_store_unavailable"))
    .ok()?;
    let seed: [u8; 32] = pairing_unhex(&seed).and_then(|b| b.try_into().ok()).or_else(|| {
        tracing::warn!(event = "remote_login_identity_unreadable");
        None
    })?;
    Some(Identity::from_seed(&seed))
}

/// Sign a login offer for `login_code` carrying `eph_pub` and `salt`.
pub fn sign_offer(id: &Identity, login_code: &str, eph_pub: &[u8; PUB_LEN], salt: Option<&[u8]>) -> OfferIdentity {
    let sig = id.sign(&login_offer_message(login_code, eph_pub, salt));
    OfferIdentity {
        public: pairing_hex(&id.public),
        fingerprint: fingerprint(id),
        sig: pairing_hex(&sig),
    }
}

fn fingerprint(id: &Identity) -> String {
    // Infallible for a 32-byte key.
    host_fingerprint(&id.public).unwrap_or_default()
}

/// The pin for `id` under `login_code`.
pub fn pin_of(id: &Identity, login_code: String) -> IdentityPin {
    IdentityPin {
        login_code,
        public: pairing_hex(&id.public),
        fingerprint: fingerprint(id),
    }
}

/// The pin a controller should keep for this Host's current login code. Sent
/// even without a master password, so already-paired controllers are pinned
/// before their first password login.
pub async fn pin(db: &Db) -> Option<IdentityPin> {
    let id = identity().await?;
    let alias = crate::remote::device_alias(db).await;
    Some(pin_of(&id, crate::remote::login::login_code(alias.as_deref())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::protocol::{HandshakePayload, StreamPayload};

    fn fixed() -> Identity {
        Identity::from_seed(&std::array::from_fn(|i| 0x40 + i as u8))
    }

    #[test]
    fn a_signed_offer_verifies_and_matches_the_shared_vector() {
        let eph: [u8; 32] = pairing_unhex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f")
            .unwrap()
            .try_into()
            .unwrap();
        let salt: Vec<u8> = (0..16).collect();
        let offer = sign_offer(&fixed(), "puppeteer-login-v1/mac-mini", &eph, Some(&salt));
        // Same values as remote-e2e/vectors/login_identity.json.
        assert_eq!(offer.public, "2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d");
        assert_eq!(offer.fingerprint, "ecbaa0b9134d50ed9612f59c750e105cbad3041826678befd0dd269d23a3b277");
        assert_eq!(
            offer.sig,
            "e600c760a43624cdd25f6a828b72f42c11cb7a354c27f1f99e8fd0fdaff0356cde329e52cf8bba6d61519499a9cc2bba03b74c7b973cd5286274f6bd3a77f80b"
        );
        let msg = login_offer_message("puppeteer-login-v1/mac-mini", &eph, Some(&salt));
        assert!(remote_e2e::verify(&fixed().public, &msg, &pairing_unhex(&offer.sig).unwrap()).is_ok());
    }

    /// A secrets-layer error may quote store content, so this module never
    /// logs an error value.
    #[test]
    fn no_error_text_is_logged() {
        let src = include_str!("login_identity.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for banned in ["%e", "?e", "error = ", "e.to_string()", "{e}"] {
            assert!(!code.contains(banned), "login_identity.rs logs error text via {banned:?}");
        }
    }

    #[test]
    fn the_identity_is_made_once_and_kept() {
        let a = load_identity().expect("the test keychain keeps it");
        let b = load_identity().expect("second read");
        assert_eq!(a.public, b.public);
    }

    #[test]
    fn session_offers_carry_no_identity_and_sealed_payloads_carry_the_pin() {
        let session_offer = HandshakePayload::HsOffer {
            host_pub: "a".into(),
            host_fingerprint: "b".into(),
            login_salt: None,
            login_identity: None,
            room_nonce: None,
        };
        let v = serde_json::to_value(&session_offer).unwrap();
        assert!(v.get("login_identity").is_none(), "the pre-auth session offer never advertises it");

        let pin = pin_of(&fixed(), "puppeteer-login-v1".into());
        let token = serde_json::to_value(StreamPayload::SessionToken {
            token: "t".into(),
            run_id: "r".into(),
            rendezvous_code: "c".into(),
            idle_expires_at: 1,
            host_features: vec![],
            login_identity: Some(pin.clone()),
        })
        .unwrap();
        assert_eq!(token["login_identity"]["login_code"], "puppeteer-login-v1");
        assert_eq!(token["login_identity"]["public"], pin.public);
        assert_eq!(token["login_identity"]["fingerprint"], pin.fingerprint);
        // An older Host's payload (no field) still parses.
        let old: StreamPayload = serde_json::from_value(serde_json::json!({
            "kind": "session_token", "token": "t", "run_id": "r", "rendezvous_code": "c", "idle_expires_at": 1
        }))
        .unwrap();
        assert!(matches!(old, StreamPayload::SessionToken { login_identity: None, .. }));
    }
}
