//! Generates the shared E2E v2 test vector (frame v2, directional keys, counters).
//!
//! Run: `cargo run --example gen_v2_vectors > vectors/v2_session.json`
//! Checked by `tests/v2_session_it.rs` (Rust) and
//! `src/lib/__tests__/remoteE2eV2.test.mjs` (TS, @noble impl). The keys, psk and
//! nonces here are FIXED TEST DATA — never production secrets.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use remote_e2e::{hex_decode, hex_encode, Keypair, Role, SessionV2};
use serde_json::json;

// TEST VECTOR INPUTS — deterministic, hardcoded on purpose (test data only).
// The key pairs are the `basic.json` pairs: A = Host, B = Controller.
const PSK_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const HOST_SK_HEX: &str = "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";
const CONTROLLER_SK_HEX: &str = "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb";
const ROOM_NONCE_HEX: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf";
const OTHER_ROOM_NONCE_HEX: &str =
    "c0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedf";
/// The refusal a new Host sends to an outdated controller (v1-sealed).
const OUTDATED_REFUSAL_JSON: &str = "{\"kind\":\"auth_result\",\"ok\":false,\"run_id\":\"r_1\",\"reason\":\"This controller is outdated. Reload the page or update Puppeteer, then sign in again.\"}";

fn nonce(tag: u8) -> Vec<u8> {
    (0..24u8).map(|i| tag.wrapping_add(i)).collect()
}

fn keypair(sk_hex: &str) -> Result<Keypair, Box<dyn std::error::Error>> {
    use dryoc::classic::crypto_core::crypto_scalarmult_base;
    let sk: [u8; 32] = hex_decode(sk_hex)?
        .try_into()
        .map_err(|_| "bad secret len")?;
    let mut pk = [0u8; 32];
    crypto_scalarmult_base(&mut pk, &sk);
    Ok(Keypair::from_bytes(&pk, &sk)?)
}

fn frame(
    s: &SessionV2,
    dir: &str,
    counter: u64,
    tag: u8,
    text: &str,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let n = nonce(tag);
    let cipher = s.seal_with_nonce(text.as_bytes(), &n)?;
    Ok(
        json!({ "dir": dir, "counter": counter, "nonce_hex": hex_encode(&n),
               "plaintext_utf8": text, "cipher_b64": cipher }),
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let psk = hex_decode(PSK_HEX)?;
    let host = keypair(HOST_SK_HEX)?;
    let ctl = keypair(CONTROLLER_SK_HEX)?;
    let room = hex_decode(ROOM_NONCE_HEX)?;
    let other = hex_decode(OTHER_ROOM_NONCE_HEX)?;

    let h = SessionV2::new(Role::Host, &psk, &host, &ctl.public, &room)?;
    let c = SessionV2::new(Role::Controller, &psk, &ctl, &host.public, &room)?;
    assert_eq!(h.send_key_bytes(), c.recv_key_bytes());
    assert_eq!(h.recv_key_bytes(), c.send_key_bytes());

    let mut frames = vec![
        frame(&h, "h2c", 0, 0x10, "{\"kind\":\"session_token\",\"n\":0}")?,
        frame(&h, "h2c", 1, 0x20, "{\"kind\":\"auth_result\",\"n\":1}")?,
    ];
    let h = h.with_send_counter(3);
    let stale = frame(&h, "h2c", 3, 0x30, "{\"kind\":\"stream\",\"n\":3}")?;
    let h = h.with_send_counter(7);
    frames.push(frame(&h, "h2c", 7, 0x70, "{\"kind\":\"stream\",\"n\":7}")?);
    frames.push(frame(
        &c,
        "c2h",
        0,
        0x80,
        "{\"action\":\"authenticate\",\"n\":0}",
    )?);
    frames.push(frame(
        &c,
        "c2h",
        1,
        0x90,
        "{\"action\":\"ipc_invoke\",\"n\":1}",
    )?);

    // One counter byte flipped in the first c2h frame (still decodes, fails auth).
    let first_c2h = frames[3]["cipher_b64"].as_str().ok_or("cipher")?;
    let mut altered = B64.decode(first_c2h)?;
    altered[9] ^= 0x01;

    let c_other = SessionV2::new(Role::Controller, &psk, &ctl, &host.public, &other)?;
    let h_other = SessionV2::new(Role::Host, &psk, &host, &ctl.public, &other)?;
    let other_cipher =
        c_other.seal_with_nonce(b"{\"action\":\"authenticate\",\"n\":0}", &nonce(0xa0))?;

    let v = json!({
        "_note": "TEST VECTOR — DO NOT USE IN PRODUCTION. Keys/psk/nonces are fixed test data.",
        "version": 2,
        "psk_hex": PSK_HEX,
        "host_sk_hex": HOST_SK_HEX,
        "host_pk_hex": hex_encode(&host.public),
        "controller_sk_hex": CONTROLLER_SK_HEX,
        "controller_pk_hex": hex_encode(&ctl.public),
        "room_nonce_hex": ROOM_NONCE_HEX,
        "other_room_nonce_hex": OTHER_ROOM_NONCE_HEX,
        "h2c_key_hex": hex_encode(&c.recv_key_bytes()),
        "c2h_key_hex": hex_encode(&c.send_key_bytes()),
        "other_room_h2c_key_hex": hex_encode(&h_other.send_key_bytes()),
        "frames": frames,
        "negatives": {
            "replay": "deliver h2c counter 0 again after counter 1 -> replay",
            "stale_gap": stale,
            "reflected": "feed h2c counter 0 to the Host side -> reflected",
            "altered_counter_b64": B64.encode(altered),
            "other_room_c2h_b64": other_cipher,
            "v1_basic_json": "the basic.json cipher fed to v2 open -> unsupported version 1"
        },
        "outdated_refusal_json": OUTDATED_REFUSAL_JSON
    });
    println!("{}", serde_json::to_string_pretty(&v)?);
    Ok(())
}
