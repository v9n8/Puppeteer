//! Interop test for E2E framing v2: the frozen vector (`vectors/v2_session.json`)
//! is also checked by the TS twin (`src/lib/__tests__/remoteE2eV2.test.mjs`), so
//! both languages derive the same direction keys and byte-identical frames.

use remote_e2e::{hex_decode, hex_encode, E2eError, Keypair, Role, Session, SessionV2};
use serde::Deserialize;

#[derive(Deserialize)]
struct Frame {
    dir: String,
    counter: u64,
    nonce_hex: String,
    plaintext_utf8: String,
    cipher_b64: String,
}

#[derive(Deserialize)]
struct Negatives {
    stale_gap: Frame,
    altered_counter_b64: String,
    other_room_c2h_b64: String,
}

#[derive(Deserialize)]
struct Vector {
    version: u8,
    psk_hex: String,
    host_sk_hex: String,
    host_pk_hex: String,
    controller_sk_hex: String,
    controller_pk_hex: String,
    room_nonce_hex: String,
    other_room_nonce_hex: String,
    h2c_key_hex: String,
    c2h_key_hex: String,
    other_room_h2c_key_hex: String,
    frames: Vec<Frame>,
    negatives: Negatives,
    outdated_refusal_json: String,
}

#[derive(Deserialize)]
struct Basic {
    psk_hex: String,
    sk_a_hex: String,
    pk_a_hex: String,
    sk_b_hex: String,
    pk_b_hex: String,
    cipher_b64: String,
}

fn load() -> Vector {
    serde_json::from_str(include_str!("../vectors/v2_session.json")).expect("vector JSON parses")
}

fn h(s: &str) -> Vec<u8> {
    hex_decode(s).expect("hex")
}

fn keypair(pk: &str, sk: &str) -> Keypair {
    Keypair::from_bytes(&h(pk), &h(sk)).expect("keypair")
}

/// Fresh Host and Controller sessions for `nonce_hex`.
fn sessions(v: &Vector, nonce_hex: &str) -> (SessionV2, SessionV2) {
    let host = keypair(&v.host_pk_hex, &v.host_sk_hex);
    let ctl = keypair(&v.controller_pk_hex, &v.controller_sk_hex);
    let psk = h(&v.psk_hex);
    let hs = SessionV2::new(Role::Host, &psk, &host, &ctl.public, &h(nonce_hex)).expect("host");
    let cs = SessionV2::new(Role::Controller, &psk, &ctl, &host.public, &h(nonce_hex))
        .expect("controller");
    (hs, cs)
}

#[test]
fn direction_keys_match_vector() {
    let v = load();
    assert_eq!(v.version, 2);
    let (hs, cs) = sessions(&v, &v.room_nonce_hex);
    assert_eq!(hex_encode(&hs.send_key_bytes()), v.h2c_key_hex);
    assert_eq!(hex_encode(&hs.recv_key_bytes()), v.c2h_key_hex);
    assert_eq!(hex_encode(&cs.send_key_bytes()), v.c2h_key_hex);
    assert_eq!(hex_encode(&cs.recv_key_bytes()), v.h2c_key_hex);
    let (other, _) = sessions(&v, &v.other_room_nonce_hex);
    assert_eq!(
        hex_encode(&other.send_key_bytes()),
        v.other_room_h2c_key_hex
    );
    assert_ne!(v.other_room_h2c_key_hex, v.h2c_key_hex);
}

#[test]
fn sealing_reproduces_every_frame_byte_for_byte() {
    let v = load();
    let all = v
        .frames
        .iter()
        .chain(std::iter::once(&v.negatives.stale_gap));
    for f in all {
        // Sealing is deterministic given the counter and nonce, so a fresh
        // sender started at the frame's counter reproduces it.
        let (hs, cs) = sessions(&v, &v.room_nonce_hex);
        let sender = if f.dir == "h2c" { hs } else { cs }.with_send_counter(f.counter);
        let cipher = sender
            .seal_with_nonce(f.plaintext_utf8.as_bytes(), &h(&f.nonce_hex))
            .expect("seal");
        assert_eq!(cipher, f.cipher_b64, "{} counter {}", f.dir, f.counter);
    }
}

#[test]
fn each_side_opens_the_other_sides_frames_in_order() {
    let v = load();
    let (hs, cs) = sessions(&v, &v.room_nonce_hex);
    for f in &v.frames {
        let receiver = if f.dir == "h2c" { &cs } else { &hs };
        assert_eq!(
            receiver.open(&f.cipher_b64).expect("open"),
            f.plaintext_utf8.as_bytes()
        );
    }
}

#[test]
fn negatives_are_rejected() {
    let v = load();
    let (hs, cs) = sessions(&v, &v.room_nonce_hex);
    let h2c: Vec<&Frame> = v.frames.iter().filter(|f| f.dir == "h2c").collect();
    // Replay: counter 0 again after counter 1.
    cs.open(&h2c[0].cipher_b64).expect("0");
    cs.open(&h2c[1].cipher_b64).expect("1");
    assert_eq!(cs.open(&h2c[0].cipher_b64), Err(E2eError::Replay));
    // Stale gap: counter 3 delivered after 7.
    cs.open(&h2c[2].cipher_b64).expect("7");
    assert_eq!(
        cs.open(&v.negatives.stale_gap.cipher_b64),
        Err(E2eError::Replay)
    );
    // Reflected: a Host frame fed back to the Host.
    assert_eq!(hs.open(&h2c[0].cipher_b64), Err(E2eError::Reflected));
    // Altered counter byte and another room's frame fail authentication.
    assert_eq!(
        hs.open(&v.negatives.altered_counter_b64),
        Err(E2eError::Decrypt)
    );
    assert_eq!(
        hs.open(&v.negatives.other_room_c2h_b64),
        Err(E2eError::Decrypt)
    );
    // A v1 frame is not v2.
    let basic: Basic = serde_json::from_str(include_str!("../vectors/basic.json")).expect("basic");
    assert_eq!(
        hs.open(&basic.cipher_b64),
        Err(E2eError::UnsupportedVersion(1))
    );
}

#[test]
fn the_outdated_refusal_opens_on_a_v1_controller() {
    let v = load();
    let basic: Basic = serde_json::from_str(include_str!("../vectors/basic.json")).expect("basic");
    let a = keypair(&basic.pk_a_hex, &basic.sk_a_hex);
    let b = keypair(&basic.pk_b_hex, &basic.sk_b_hex);
    let host = Session::new(&h(&basic.psk_hex), &a, &b.public).expect("v1 host");
    let ctl = Session::new(&h(&basic.psk_hex), &b, &a.public).expect("v1 controller");
    let cipher = host.seal(v.outdated_refusal_json.as_bytes());
    assert_eq!(
        ctl.open(&cipher).expect("open"),
        v.outdated_refusal_json.as_bytes()
    );
    let parsed: serde_json::Value = serde_json::from_str(&v.outdated_refusal_json).expect("json");
    assert_eq!(parsed["kind"], "auth_result");
    assert_eq!(parsed["ok"], false);
}
