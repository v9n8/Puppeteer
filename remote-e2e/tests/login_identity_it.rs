//! Interop test for the Host login identity: the frozen vector
//! (`vectors/login_identity.json`) is also checked by the TS controller
//! (`src/lib/__tests__/remoteLoginIdentity.test.mjs`) and the relay
//! (`relay/src/identity.rs`), so all three agree on the signed bytes.

use remote_e2e::{
    hex_decode, hex_encode, host_fingerprint, login_offer_message, relay_listen_message, verify,
    Identity, Keypair, Session,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vector {
    seed_hex: String,
    identity_public_hex: String,
    identity_fingerprint_hex: String,
    login_code: String,
    host_eph_pub_hex: String,
    salt_hex: String,
    offer_message_hex: String,
    offer_sig_hex: String,
    offer_message_no_salt_hex: String,
    challenge_hex: String,
    slot: String,
    listen_message_hex: String,
    listen_sig_hex: String,
}

fn load() -> Vector {
    serde_json::from_str(include_str!("../vectors/login_identity.json"))
        .expect("vector JSON parses")
}

fn arr32(h: &str) -> [u8; 32] {
    hex_decode(h).expect("hex").try_into().expect("32 bytes")
}

fn identity(v: &Vector) -> Identity {
    Identity::from_seed(&arr32(&v.seed_hex))
}

#[test]
fn identity_from_seed_matches_vector() {
    let v = load();
    let id = identity(&v);
    assert_eq!(hex_encode(&id.public), v.identity_public_hex);
    assert_eq!(
        host_fingerprint(&id.public).expect("fp"),
        v.identity_fingerprint_hex
    );
}

#[test]
fn login_offer_message_and_signature_match_vector() {
    let v = load();
    let id = identity(&v);
    let eph = arr32(&v.host_eph_pub_hex);
    let salt = hex_decode(&v.salt_hex).expect("salt");
    let msg = login_offer_message(&v.login_code, &eph, Some(&salt));
    assert_eq!(hex_encode(&msg), v.offer_message_hex);
    assert_eq!(
        hex_encode(&login_offer_message(&v.login_code, &eph, None)),
        v.offer_message_no_salt_hex
    );
    let sig = id.sign(&msg);
    assert_eq!(
        hex_encode(&sig),
        v.offer_sig_hex,
        "Ed25519 is deterministic"
    );
    assert_eq!(verify(&id.public, &msg, &sig), Ok(()));
}

#[test]
fn relay_listen_message_and_signature_match_vector() {
    let v = load();
    let id = identity(&v);
    let msg = relay_listen_message(&arr32(&v.challenge_hex), &v.slot, &v.login_code);
    assert_eq!(hex_encode(&msg), v.listen_message_hex);
    assert_eq!(hex_encode(&id.sign(&msg)), v.listen_sig_hex);
}

#[test]
fn verify_rejects_a_foreign_ephemeral_key_and_bad_lengths() {
    let v = load();
    let id = identity(&v);
    let sig = hex_decode(&v.offer_sig_hex).expect("sig");
    // The genuine identity's signature does not cover an attacker's eph key.
    let attacker = Keypair::generate();
    let forged = login_offer_message(
        &v.login_code,
        &attacker.public,
        Some(&hex_decode(&v.salt_hex).expect("salt")),
    );
    assert!(verify(&id.public, &forged, &sig).is_err());
    // A signature by another identity over the genuine message fails too.
    let other = Identity::from_seed(&[7u8; 32]);
    let msg = hex_decode(&v.offer_message_hex).expect("msg");
    assert!(verify(&id.public, &msg, &other.sign(&msg)).is_err());
    assert!(matches!(
        verify(&id.public[..31], &msg, &sig),
        Err(remote_e2e::E2eError::BadLength { .. })
    ));
    assert!(matches!(
        verify(&id.public, &msg, &sig[..63]),
        Err(remote_e2e::E2eError::BadLength { .. })
    ));
}

#[test]
fn a_replayed_genuine_offer_does_not_let_the_replayer_open_the_proof_frame() {
    // Controller seals its proof under K = KDF(psk, X25519(ctrl, host_eph)).
    // A replayer has the genuine signed host_eph_pub but not its secret.
    let psk = [9u8; 32];
    let host = Keypair::generate();
    let ctrl = Keypair::generate();
    let ctrl_session = Session::new(&psk, &ctrl, &host.public).expect("ctrl");
    let frame = ctrl_session.seal(b"{\"kind\":\"login\"}");

    let host_session = Session::new(&psk, &host, &ctrl.public).expect("host");
    assert_eq!(
        host_session.open(&frame).expect("host opens"),
        b"{\"kind\":\"login\"}"
    );

    // Even with the right psk (password guessed right), its own key pair fails.
    let replayer = Keypair::generate();
    let replayer_session = Session::new(&psk, &replayer, &ctrl.public).expect("replayer");
    assert!(replayer_session.open(&frame).is_err());
}

#[test]
fn generated_seeds_differ_and_round_trip() {
    let a = Identity::generate_seed();
    let b = Identity::generate_seed();
    assert_ne!(a, b);
    assert_eq!(
        Identity::from_seed(&a).public,
        Identity::from_seed(&a).public
    );
}
