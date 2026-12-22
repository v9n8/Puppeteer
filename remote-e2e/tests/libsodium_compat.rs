//! Cross-implementation check: `vectors/libsodium_compat*.json` were captured
//! from the libsodium-wrappers 0.8.4 controller impl before it moved to
//! `@noble/*`, and `src/lib/__tests__/remoteE2eCompat.test.mjs` pins the new TS
//! impl to them. This test proves the Rust (dryoc) side agrees with the same
//! bytes and the same Ed25519 accept / reject decisions.
//!
//! Known, pre-existing divergence (protocol-unreachable: the psk fed to
//! sessions is always 32 bytes and every link secret is 64 hex chars): dryoc
//! only accepts BLAKE2b keys of 16..=64 bytes, libsodium also takes 0..=15.
//! Such keys make `Session::new` fail and `derive_effective_psk` return zeros.

use dryoc::classic::crypto_core::{crypto_scalarmult, crypto_scalarmult_base};
use remote_e2e::{
    derive_effective_psk, hex_decode, hex_encode, host_fingerprint, verify, E2eError, Identity,
    Keypair, Role, Session, SessionV2,
};
use serde::Deserialize;

/// Ed25519 cases where dryoc's `verify` differs from libsodium, with dryoc's
/// result. The vectors keep libsodium's result (the TS impl follows it); none known.
const DRYOC_DIVERGES: &[(&str, bool)] = &[];

#[derive(Deserialize)]
struct Kp {
    sk: String,
    pk: String,
}

#[derive(Deserialize)]
struct Dh {
    sk: String,
    pk: String,
    dh: String,
}

#[derive(Deserialize)]
struct Sess {
    a: usize,
    b: usize,
    psk_hex: String,
    key_hex: Option<String>,
    error: Option<bool>,
}

#[derive(Deserialize)]
struct Seal {
    nonce_hex: String,
    plaintext_hex: String,
    cipher_b64: String,
}

#[derive(Deserialize)]
struct OpenCase {
    id: String,
    cipher_b64: String,
    plaintext_hex: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Fp {
    pk: String,
    fp: String,
}

#[derive(Deserialize)]
struct Psk {
    link: String,
    secret2: String,
    psk_hex: Option<String>,
    error: Option<bool>,
}

#[derive(Deserialize)]
struct V1 {
    keypairs: Vec<Kp>,
    dh: Vec<Dh>,
    weak_peer_keys: Vec<String>,
    sessions: Vec<Sess>,
    seals: Vec<Seal>,
    open_cases: Vec<OpenCase>,
    fingerprints: Vec<Fp>,
    effective_psk: Vec<Psk>,
}

#[derive(Deserialize)]
struct V2Set {
    host_sk: String,
    host_pk: String,
    controller_sk: String,
    controller_pk: String,
    psk_hex: String,
    room_nonce_hex: String,
    h2c_key_hex: String,
    c2h_key_hex: String,
}

#[derive(Deserialize)]
struct Frame {
    sender: String,
    counter: String,
    nonce_hex: String,
    plaintext_hex: String,
    cipher_b64: String,
}

#[derive(Deserialize)]
struct Negative {
    id: String,
    opener: String,
    cipher_b64: String,
    error: String,
}

#[derive(Deserialize)]
struct V2 {
    sets: Vec<V2Set>,
    frames: Vec<Frame>,
    negatives: Vec<Negative>,
}

#[derive(Deserialize)]
struct EdKey {
    seed: String,
    pk: String,
}

#[derive(Deserialize)]
struct EdSig {
    key: usize,
    msg_hex: String,
    sig_hex: String,
}

#[derive(Deserialize)]
struct VerifyCase {
    id: String,
    pk: String,
    msg_hex: String,
    sig_hex: String,
    expect: bool,
}

#[derive(Deserialize)]
struct Ed {
    keys: Vec<EdKey>,
    signatures: Vec<EdSig>,
    verify_cases: Vec<VerifyCase>,
}

fn v1() -> V1 {
    serde_json::from_str(include_str!("../vectors/libsodium_compat.json")).expect("v1 vector JSON")
}

fn v2() -> V2 {
    serde_json::from_str(include_str!("../vectors/libsodium_compat_v2.json"))
        .expect("v2 vector JSON")
}

fn ed() -> Ed {
    serde_json::from_str(include_str!("../vectors/libsodium_compat_ed25519.json"))
        .expect("ed25519 vector JSON")
}

fn h(s: &str) -> Vec<u8> {
    hex_decode(s).expect("hex")
}

fn arr(s: &str) -> [u8; 32] {
    h(s).try_into().expect("32 bytes")
}

fn kp(v: &V1, i: usize) -> Keypair {
    Keypair::from_bytes(&h(&v.keypairs[i].pk), &h(&v.keypairs[i].sk)).expect("keypair")
}

/// dryoc's BLAKE2b key range (see the module doc).
fn dryoc_key_ok(len: usize) -> bool {
    (16..=64).contains(&len)
}

#[test]
fn base_mult_and_dh_match() {
    let v = v1();
    for k in &v.keypairs {
        let mut pk = [0u8; 32];
        crypto_scalarmult_base(&mut pk, &arr(&k.sk));
        assert_eq!(hex_encode(&pk), k.pk);
    }
    for d in &v.dh {
        let mut out = [0u8; 32];
        crypto_scalarmult(&mut out, &arr(&d.sk), &arr(&d.pk)).expect("dh");
        assert_eq!(hex_encode(&out), d.dh, "{} x {}", d.sk, d.pk);
    }
}

#[test]
fn weak_peer_keys_are_rejected_in_v1_and_v2() {
    let v = v1();
    assert!(v.weak_peer_keys.len() >= 14);
    for pk in &v.weak_peer_keys {
        let r = Session::new(&[7u8; 32], &kp(&v, 0), &h(pk));
        assert!(matches!(r, Err(E2eError::WeakKex)), "v1 {pk}");
        for role in [Role::Host, Role::Controller] {
            let r = SessionV2::new(role, &[7u8; 32], &kp(&v, 0), &h(pk), &[0u8; 32]);
            assert!(matches!(r, Err(E2eError::WeakKex)), "v2 {pk}");
        }
    }
}

#[test]
fn sessions_match() {
    let v = v1();
    for s in &v.sessions {
        let psk = h(&s.psk_hex);
        let ka = Session::new(&psk, &kp(&v, s.a), &kp(&v, s.b).public);
        let kb = Session::new(&psk, &kp(&v, s.b), &kp(&v, s.a).public);
        if s.error == Some(true) || !dryoc_key_ok(psk.len()) {
            assert!(ka.is_err() && kb.is_err(), "psk of {} bytes", psk.len());
            continue;
        }
        let want = s.key_hex.as_deref().expect("key_hex");
        assert_eq!(hex_encode(&ka.expect("a").key_bytes()), want);
        assert_eq!(hex_encode(&kb.expect("b").key_bytes()), want);
    }
}

#[test]
fn seals_and_opens_match() {
    let v = v1();
    let psk = h(&v.sessions[0].psk_hex);
    let sa = Session::new(&psk, &kp(&v, 0), &kp(&v, 1).public).expect("a");
    let sb = Session::new(&psk, &kp(&v, 1), &kp(&v, 0).public).expect("b");
    for s in &v.seals {
        let c = sa
            .seal_with_nonce(&h(&s.plaintext_hex), &h(&s.nonce_hex))
            .expect("seal");
        assert_eq!(c, s.cipher_b64);
        assert_eq!(
            hex_encode(&sb.open(&s.cipher_b64).expect("open")),
            s.plaintext_hex
        );
    }
    for c in &v.open_cases {
        match (sb.open(&c.cipher_b64), &c.plaintext_hex, &c.error) {
            (Ok(pt), Some(want), None) => assert_eq!(&hex_encode(&pt), want, "{}", c.id),
            (Err(e), None, Some(want)) => assert_eq!(&e.to_string(), want, "{}", c.id),
            (r, _, _) => panic!("{}: got {:?}", c.id, r.map(|p| hex_encode(&p))),
        }
    }
}

#[test]
fn fingerprints_and_effective_psk_match() {
    let v = v1();
    for f in &v.fingerprints {
        assert_eq!(host_fingerprint(&h(&f.pk)).expect("fp"), f.fp);
    }
    for p in &v.effective_psk {
        let got = derive_effective_psk(&p.link, &p.secret2);
        if p.error == Some(true) || !dryoc_key_ok(p.link.len()) {
            assert_eq!(got, [0u8; 32], "{}-byte link", p.link.len());
            continue;
        }
        assert_eq!(
            hex_encode(&got),
            p.psk_hex.as_deref().expect("psk_hex"),
            "{}-byte link",
            p.link.len()
        );
    }
}

fn v2_session(set: &V2Set, role: Role) -> SessionV2 {
    let host = Keypair::from_bytes(&h(&set.host_pk), &h(&set.host_sk)).expect("host");
    let ctl =
        Keypair::from_bytes(&h(&set.controller_pk), &h(&set.controller_sk)).expect("controller");
    let (mine, theirs) = match role {
        Role::Host => (&host, &ctl),
        Role::Controller => (&ctl, &host),
    };
    SessionV2::new(
        role,
        &h(&set.psk_hex),
        mine,
        &theirs.public,
        &h(&set.room_nonce_hex),
    )
    .expect("v2 session")
}

fn role(name: &str) -> Role {
    if name == "host" {
        Role::Host
    } else {
        Role::Controller
    }
}

#[test]
fn v2_keys_frames_and_negatives_match() {
    let v = v2();
    for set in &v.sets {
        let hs = v2_session(set, Role::Host);
        let cs = v2_session(set, Role::Controller);
        assert_eq!(hex_encode(&hs.send_key_bytes()), set.h2c_key_hex);
        assert_eq!(hex_encode(&hs.recv_key_bytes()), set.c2h_key_hex);
        assert_eq!(hex_encode(&cs.send_key_bytes()), set.c2h_key_hex);
        assert_eq!(hex_encode(&cs.recv_key_bytes()), set.h2c_key_hex);
    }
    let set = &v.sets[0];
    for f in &v.frames {
        let counter: u64 = f.counter.parse().expect("u64 counter");
        let sealer = v2_session(set, role(&f.sender)).with_send_counter(counter);
        let c = sealer
            .seal_with_nonce(&h(&f.plaintext_hex), &h(&f.nonce_hex))
            .expect("seal");
        assert_eq!(c, f.cipher_b64, "{} #{}", f.sender, f.counter);
        let opener = v2_session(
            set,
            if f.sender == "host" {
                Role::Controller
            } else {
                Role::Host
            },
        );
        assert_eq!(
            hex_encode(&opener.open(&f.cipher_b64).expect("open")),
            f.plaintext_hex
        );
    }
    for n in &v.negatives {
        let got = v2_session(set, role(&n.opener)).open(&n.cipher_b64);
        assert_eq!(
            got.map_err(|e| e.to_string()).map(|p| hex_encode(&p)),
            Err(n.error.clone()),
            "{}",
            n.id
        );
    }
}

#[test]
fn ed25519_keys_signatures_and_verify_match() {
    let v = ed();
    for k in &v.keys {
        assert_eq!(hex_encode(&Identity::from_seed(&arr(&k.seed)).public), k.pk);
    }
    for s in &v.signatures {
        let id = Identity::from_seed(&arr(&v.keys[s.key].seed));
        assert_eq!(hex_encode(&id.sign(&h(&s.msg_hex))), s.sig_hex);
    }
    for c in &v.verify_cases {
        let got = verify(&h(&c.pk), &h(&c.msg_hex), &h(&c.sig_hex)).is_ok();
        let want = DRYOC_DIVERGES
            .iter()
            .find(|(id, _)| *id == c.id)
            .map_or(c.expect, |(_, r)| *r);
        assert_eq!(got, want, "{}", c.id);
    }
}
