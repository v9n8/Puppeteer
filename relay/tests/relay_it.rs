//! Integration tests for the relay using a real in-process WebSocket client
//! (`tokio-tungstenite`). The relay binds an ephemeral port (`127.0.0.1:0`) so
//! tests run without any external service or VPS.
//!
//! Model under test: a Host listens on a code for as long as its connection
//! lives; a Controller joins it (latest join wins); any dead connection —
//! closed or silent past the liveness timeout — closes its room and the
//! survivor gets `peer_left`.

use std::time::Duration;

use puppeteer_relay::config::Config;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

const TEST_TOKEN: &str = "test-secret-token-1234567890";

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn start_relay() -> String {
    start_relay_with(Duration::from_secs(15), Duration::from_secs(45), 1000).await
}

async fn start_relay_with(ping_interval: Duration, peer_liveness_timeout: Duration, rate_limit_max: u32) -> String {
    let config = Config {
        bind: "127.0.0.1:0".to_string(),
        host_token: TEST_TOKEN.to_string(),
        rate_limit_max,
        rate_limit_window: Duration::from_secs(10),
        ping_interval,
        peer_liveness_timeout,
        max_rooms: 256,
        max_message_bytes: 32 * 1024 * 1024,
        binding_ttl: Duration::from_secs(30 * 24 * 3600),
        max_bindings: 4096,
    };
    let (handle, accept_loop) = puppeteer_relay::server::serve(config)
        .await
        .expect("relay must bind");
    let addr = handle.local_addr;
    tokio::spawn(accept_loop);
    format!("ws://{addr}")
}

async fn connect(url: &str) -> Ws {
    let (ws, _resp) = connect_async(url).await.expect("client must connect");
    ws
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string()))
        .await
        .expect("send must succeed");
}

/// Read the next JSON frame within `wait`; None on close/timeout. Reading also
/// answers the relay's pings, which keeps this socket alive.
async fn recv_within(ws: &mut Ws, wait: Duration) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let next = tokio::time::timeout_at(deadline, ws.next()).await;
        match next {
            Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(&t).ok(),
            Ok(Some(Ok(Message::Close(_)))) => return None,
            Ok(Some(Ok(_))) => continue,
            Ok(Some(Err(_))) | Ok(None) => return None,
            Err(_) => return None,
        }
    }
}

async fn recv_json(ws: &mut Ws) -> Option<Value> {
    recv_within(ws, Duration::from_secs(2)).await
}

/// Register a Host.
async fn register_host(url: &str) -> Ws {
    register_host_with_challenge(url).await.0
}

/// Register a Host; also returns the identity challenge from the ack.
async fn register_host_with_challenge(url: &str) -> (Ws, [u8; 32]) {
    let mut ws = connect(url).await;
    send(
        &mut ws,
        json!({ "t": "register_host", "device_id": "dev-1", "auth_token": TEST_TOKEN }),
    )
    .await;
    let ack = recv_json(&mut ws).await.expect("register ack");
    assert_eq!(ack["t"], "control", "register should be acked");
    let hex = ack["challenge"].as_str().expect("ack carries a challenge");
    assert_eq!(hex.len(), 64);
    let challenge: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
    (ws, challenge.try_into().unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `create_pair` frame proving the identity of `seed` over `challenge`.
fn keyed_pair(seed: u8, challenge: &[u8; 32], slot: &str, code: &str) -> Value {
    use dryoc::classic::crypto_sign::{crypto_sign_detached, crypto_sign_seed_keypair};
    let (pk, sk) = crypto_sign_seed_keypair(&[seed; 32]);
    let mut sig = [0u8; 64];
    crypto_sign_detached(&mut sig, &puppeteer_relay::identity::listen_message(challenge, slot, code), &sk).unwrap();
    let mut v = json!({ "t": "create_pair", "pair_code": code, "host_key": hex(&pk), "host_sig": hex(&sig) });
    if !slot.is_empty() {
        v["slot"] = json!(slot);
    }
    v
}

/// A Host with identity `seed` listening on `code` in `slot`.
async fn keyed_host(url: &str, seed: u8, slot: &str, code: &str) -> Ws {
    let (mut ws, challenge) = register_host_with_challenge(url).await;
    send(&mut ws, keyed_pair(seed, &challenge, slot, code)).await;
    let rr = recv_json(&mut ws).await.expect("ack for keyed create_pair");
    assert_eq!(rr["code"], "armed", "got {rr}");
    ws
}

/// The next frame must be `error{code_taken}` echoing `slot`.
async fn expect_code_taken(ws: &mut Ws, slot: Option<&str>) {
    let e = recv_json(ws).await.expect("error frame");
    assert_eq!(e["t"], "error");
    assert_eq!(e["code"], "code_taken", "got {e}");
    assert_eq!(e.get("slot").and_then(Value::as_str), slot);
    assert!(!e.to_string().contains("puppeteer-login"), "the code is never echoed");
}

/// Host listens on `code`; returns the room id the next join will get.
async fn listen(host: &mut Ws, code: &str) -> String {
    send(host, json!({ "t": "create_pair", "pair_code": code, "persistent": true })).await;
    let rr = recv_json(host).await.expect("ack for create_pair");
    assert_eq!(rr["t"], "room_ready");
    assert_eq!(rr["code"], "armed", "the ack is marked so the host ignores it");
    rr["room_id"].as_str().expect("room_id string").to_string()
}

/// Controller joins `code`; returns (controller socket, room id) after checking
/// both peers got `room_ready`.
async fn join(url: &str, host: &mut Ws, code: &str) -> (Ws, String) {
    let mut ctrl = connect(url).await;
    send(&mut ctrl, json!({ "t": "join", "pair_code": code })).await;
    let c = recv_json(&mut ctrl).await.expect("controller room_ready");
    assert_eq!(c["t"], "room_ready", "got {c}");
    let room = c["room_id"].as_str().unwrap().to_string();
    let h = recv_json(host).await.expect("host room_ready");
    assert_eq!(h["t"], "room_ready");
    assert_eq!(h["room_id"], room.as_str());
    assert!(h.get("code").is_none(), "a real join is not marked armed");
    (ctrl, room)
}

#[tokio::test]
async fn register_ok_and_bad_token_closes() {
    let url = start_relay().await;
    let _host = register_host(&url).await;

    let mut bad = connect(&url).await;
    send(&mut bad, json!({ "t": "register_host", "device_id": "x", "auth_token": "nope" })).await;
    let err = recv_json(&mut bad).await.expect("error frame");
    assert_eq!(err["code"], "auth_failed");
    assert!(recv_json(&mut bad).await.is_none(), "connection closed");
}

#[tokio::test]
async fn join_without_a_listening_host_is_invalid() {
    let url = start_relay().await;
    let mut ctrl = connect(&url).await;
    send(&mut ctrl, json!({ "t": "join", "pair_code": "nobody" })).await;
    let err = recv_json(&mut ctrl).await.expect("error");
    assert_eq!(err["code"], "pair_invalid");
}

#[tokio::test]
async fn join_uses_the_armed_room_id_and_routes_both_ways() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    let armed = listen(&mut host, "code-1").await;
    let (mut ctrl, room) = join(&url, &mut host, "code-1").await;
    assert_eq!(room, armed);

    // Data routes immediately — no handshake_done gate.
    send(&mut ctrl, json!({ "t": "cmd", "room_id": room, "cipher": "AAA", "seq": 1 })).await;
    let got = recv_json(&mut host).await.expect("host gets cmd");
    assert_eq!(got["t"], "cmd");
    assert_eq!(got["cipher"], "AAA");

    send(&mut host, json!({ "t": "stream", "room_id": room, "cipher": "BBB", "seq": 1 })).await;
    let got = recv_json(&mut ctrl).await.expect("controller gets stream");
    assert_eq!(got["cipher"], "BBB");
}

#[tokio::test]
async fn data_to_an_unknown_room_is_refused() {
    let url = start_relay().await;
    let mut ctrl = connect(&url).await;
    send(&mut ctrl, json!({ "t": "cmd", "room_id": "rm_nope", "cipher": "x" })).await;
    let err = recv_json(&mut ctrl).await.expect("error");
    assert_eq!(err["code"], "room_not_found");
    assert_eq!(err["room_id"], "rm_nope");
}

#[tokio::test]
async fn newer_controller_supersedes_the_older_one() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-2").await;
    let (mut old, room_a) = join(&url, &mut host, "code-2").await;

    let mut new = connect(&url).await;
    send(&mut new, json!({ "t": "join", "pair_code": "code-2" })).await;

    let o = recv_json(&mut old).await.expect("old controller told");
    assert_eq!(o["t"], "error");
    assert_eq!(o["code"], "superseded");
    assert!(recv_json(&mut old).await.is_none(), "superseded socket is closed");
    let h1 = recv_json(&mut host).await.expect("host peer_left");
    assert_eq!(h1["t"], "peer_left");
    assert_eq!(h1["room_id"], room_a.as_str());
    let h2 = recv_json(&mut host).await.expect("host room_ready");
    assert_eq!(h2["t"], "room_ready");
    let n = recv_json(&mut new).await.expect("new room_ready");
    assert_eq!(n["room_id"], h2["room_id"]);
    assert_ne!(n["room_id"], room_a.as_str());
}

#[tokio::test]
async fn controller_drop_notifies_host_and_rejoin_works() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-3").await;
    let (ctrl, room) = join(&url, &mut host, "code-3").await;
    drop(ctrl);

    let pl = recv_json(&mut host).await.expect("peer_left");
    assert_eq!(pl["t"], "peer_left");
    assert_eq!(pl["room_id"], room.as_str());

    // The listen survives: a fresh controller joins right away.
    let (_ctrl2, room2) = join(&url, &mut host, "code-3").await;
    assert_ne!(room2, room);
}

#[tokio::test]
async fn host_drop_notifies_controller_and_relisten_restores_join() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-4").await;
    let (mut ctrl, _room) = join(&url, &mut host, "code-4").await;
    drop(host);

    let pl = recv_json(&mut ctrl).await.expect("peer_left");
    assert_eq!(pl["t"], "peer_left");

    send(&mut ctrl, json!({ "t": "join", "pair_code": "code-4" })).await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["code"], "pair_invalid");

    // Host comes back on a new socket.
    let mut host2 = register_host(&url).await;
    listen(&mut host2, "code-4").await;
    let (_c, _r) = join(&url, &mut host2, "code-4").await;
}

// Identity-less Hosts (older apps) still take over each other's listens.
#[tokio::test]
async fn new_host_socket_takes_over_a_stale_one() {
    let url = start_relay().await;
    let mut stale = register_host(&url).await;
    listen(&mut stale, "code-5").await;
    let (mut ctrl, _room) = join(&url, &mut stale, "code-5").await;

    // The host reconnected while its old socket is still open (half-open).
    let mut fresh = register_host(&url).await;
    listen(&mut fresh, "code-5").await;
    let pl = recv_json(&mut ctrl).await.expect("controller told to re-join");
    assert_eq!(pl["t"], "peer_left");

    send(&mut ctrl, json!({ "t": "join", "pair_code": "code-5" })).await;
    let rr = recv_json(&mut ctrl).await.unwrap();
    assert_eq!(rr["t"], "room_ready");
    let h = recv_json(&mut fresh).await.expect("the FRESH host gets the join");
    assert_eq!(h["room_id"], rr["room_id"]);
    drop(stale);
}

#[tokio::test]
async fn revoke_all_ends_the_session() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-6").await;
    let (mut ctrl, _room) = join(&url, &mut host, "code-6").await;

    send(&mut host, json!({ "t": "revoke", "room_id": "" })).await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["t"], "peer_left");
    send(&mut ctrl, json!({ "t": "join", "pair_code": "code-6" })).await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["code"], "pair_invalid");
}

#[tokio::test]
async fn listening_on_a_new_code_drops_the_old_session() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "old").await;
    let (mut ctrl, _room) = join(&url, &mut host, "old").await;

    listen(&mut host, "new").await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["t"], "peer_left");
    send(&mut ctrl, json!({ "t": "join", "pair_code": "old" })).await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["code"], "pair_invalid");
}

#[tokio::test]
async fn legacy_resume_is_refused() {
    let url = start_relay().await;
    let mut ctrl = connect(&url).await;
    send(&mut ctrl, json!({ "t": "resume", "resume_token": "rt_x" })).await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["code"], "resume_invalid");
}

#[tokio::test]
async fn silent_controller_is_dropped_by_liveness() {
    let url = start_relay_with(Duration::from_millis(300), Duration::from_secs(2), 1000).await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-7").await;
    // The controller joins, then never reads or writes again — it never
    // answers pings, exactly like a half-open socket.
    let (ctrl, room) = join(&url, &mut host, "code-7").await;

    let pl = recv_within(&mut host, Duration::from_secs(5)).await.expect("peer_left");
    assert_eq!(pl["t"], "peer_left");
    assert_eq!(pl["room_id"], room.as_str());
    drop(ctrl);
}

#[tokio::test]
async fn a_peer_that_answers_pings_is_never_dropped() {
    let url = start_relay_with(Duration::from_millis(300), Duration::from_secs(1), 1000).await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-8").await;
    let (mut ctrl, _room) = join(&url, &mut host, "code-8").await;

    // Both sides only poll (answering pings) for well past the timeout.
    let (h, c) = tokio::join!(
        recv_within(&mut host, Duration::from_secs(3)),
        recv_within(&mut ctrl, Duration::from_secs(3)),
    );
    assert!(h.is_none() && c.is_none(), "no peer_left: {h:?} {c:?}");
}

#[tokio::test]
async fn data_frames_are_not_rate_limited() {
    let url = start_relay_with(Duration::from_secs(15), Duration::from_secs(45), 5).await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-9").await;
    let (mut ctrl, room) = join(&url, &mut host, "code-9").await;
    for i in 0..50 {
        send(&mut host, json!({ "t": "stream", "room_id": room, "cipher": "x", "seq": i })).await;
    }
    for _ in 0..50 {
        let f = recv_json(&mut ctrl).await.expect("every stream frame arrives");
        assert_eq!(f["t"], "stream");
    }
}

#[tokio::test]
async fn login_slot_is_tagged_and_survives_ending_the_session() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "session-code").await;
    send(&mut host, json!({ "t": "create_pair", "pair_code": "puppeteer-login", "slot": "login" })).await;
    let ack = recv_json(&mut host).await.unwrap();
    assert_eq!(ack["code"], "armed");
    assert_eq!(ack["slot"], "login");

    let mut ctrl = connect(&url).await;
    send(&mut ctrl, json!({ "t": "join", "pair_code": "puppeteer-login" })).await;
    assert_eq!(recv_json(&mut ctrl).await.unwrap()["t"], "room_ready");
    let h = recv_json(&mut host).await.unwrap();
    assert_eq!(h["t"], "room_ready");
    assert_eq!(h["slot"], "login", "the host learns which slot was joined");

    // Ending the session must not drop the login listen.
    send(&mut host, json!({ "t": "revoke", "room_id": "" })).await;
    let mut c2 = connect(&url).await;
    send(&mut c2, json!({ "t": "join", "pair_code": "puppeteer-login" })).await;
    assert_eq!(recv_json(&mut c2).await.unwrap()["t"], "room_ready");
}

#[tokio::test]
async fn oversized_ids_are_refused_without_echo() {
    let url = start_relay().await;
    let long = "r".repeat(200);
    let mut ws = connect(&url).await;
    for frame in [
        json!({ "t": "keepalive", "room_id": long }),
        json!({ "t": "cmd", "room_id": long, "cipher": "x" }),
        json!({ "t": "join", "pair_code": long }),
        json!({ "t": "register_host", "device_id": long, "auth_token": TEST_TOKEN }),
    ] {
        send(&mut ws, frame).await;
        let err = recv_json(&mut ws).await.expect("error frame");
        assert_eq!(err["t"], "error", "got {err}");
        assert_eq!(err["code"], "bad_request", "got {err}");
        assert!(!err.to_string().contains(&long), "the id must not be echoed");
    }

    // A normal keepalive is still answered, and no longer carries the room id.
    send(&mut ws, json!({ "t": "keepalive", "room_id": "rm_x" })).await;
    let ka = recv_json(&mut ws).await.expect("keepalive echo");
    assert_eq!(ka["t"], "keepalive");
    assert_eq!(ka["room_id"], "");
}

#[tokio::test]
async fn a_peer_that_stops_reading_is_dropped_by_queued_bytes() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    listen(&mut host, "code-10").await;
    // The controller joins and then never reads: frames for it pile up.
    let (ctrl, room) = join(&url, &mut host, "code-10").await;

    // 96 x 1 MiB is far under the frame-count cap but well over the byte cap.
    let chunk = "A".repeat(1024 * 1024);
    for _ in 0..96 {
        send(&mut host, json!({ "t": "stream", "room_id": room, "cipher": chunk })).await;
    }
    let pl = recv_within(&mut host, Duration::from_secs(10)).await.expect("peer_left");
    assert_eq!(pl["t"], "peer_left");
    assert_eq!(pl["room_id"], room.as_str());
    drop(ctrl);
}

#[tokio::test]
async fn another_identity_cannot_take_over_a_bound_login_code() {
    let url = start_relay().await;
    let code = "puppeteer-login-v1/mac-mini";
    let mut owner = keyed_host(&url, 1, "login", code).await;

    let (mut squatter, challenge) = register_host_with_challenge(&url).await;
    send(&mut squatter, keyed_pair(2, &challenge, "login", code)).await;
    expect_code_taken(&mut squatter, Some("login")).await;

    // A controller joining the code still reaches the owner.
    let (_ctrl, _room) = join(&url, &mut owner, code).await;
}

#[tokio::test]
async fn an_identity_less_host_cannot_take_over_a_bound_code() {
    let url = start_relay().await;
    let mut owner = keyed_host(&url, 1, "", "session-code-1").await;
    let mut old_app = register_host(&url).await;
    send(&mut old_app, json!({ "t": "create_pair", "pair_code": "session-code-1" })).await;
    expect_code_taken(&mut old_app, None).await;
    let (_ctrl, _room) = join(&url, &mut owner, "session-code-1").await;
}

#[tokio::test]
async fn the_same_identity_on_a_fresh_socket_takes_over() {
    let url = start_relay().await;
    let code = "puppeteer-login-v1";
    let mut stale = keyed_host(&url, 1, "login", code).await;
    let (mut ctrl, _room) = join(&url, &mut stale, code).await;

    let mut fresh = keyed_host(&url, 1, "login", code).await;
    assert_eq!(recv_json(&mut ctrl).await.expect("peer_left")["t"], "peer_left");
    let (_c2, _r2) = join(&url, &mut fresh, code).await;
    drop(stale);
}

#[tokio::test]
async fn a_bound_code_stays_reserved_after_its_host_disconnects() {
    let url = start_relay().await;
    let owner = keyed_host(&url, 1, "login", "puppeteer-login-v1/office").await;
    drop(owner);
    // Give the relay a moment to see the close.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let (mut other, challenge) = register_host_with_challenge(&url).await;
    send(&mut other, keyed_pair(2, &challenge, "login", "puppeteer-login-v1/office")).await;
    expect_code_taken(&mut other, Some("login")).await;
    send(&mut other, json!({ "t": "create_pair", "pair_code": "puppeteer-login-v1/office", "slot": "login" })).await;
    expect_code_taken(&mut other, Some("login")).await;

    // The owner comes back and listens again.
    let _back = keyed_host(&url, 1, "login", "puppeteer-login-v1/office").await;
}

#[tokio::test]
async fn invalid_proofs_count_as_identity_less() {
    let url = start_relay().await;
    let _owner = keyed_host(&url, 1, "", "bound-code").await;

    // A proof signed over another connection's challenge.
    let (_a, challenge_a) = register_host_with_challenge(&url).await;
    let (mut b, _challenge_b) = register_host_with_challenge(&url).await;
    send(&mut b, keyed_pair(1, &challenge_a, "", "bound-code")).await;
    expect_code_taken(&mut b, None).await;

    // A garbage signature.
    let mut frame = keyed_pair(1, &[0u8; 32], "", "bound-code");
    frame["host_sig"] = json!("00".repeat(64));
    send(&mut b, frame).await;
    expect_code_taken(&mut b, None).await;

    // Still fine on a free code: an invalid proof listens identity-less.
    let mut frame = keyed_pair(3, &[0u8; 32], "", "free-code");
    frame["host_sig"] = json!("zz");
    send(&mut b, frame).await;
    assert_eq!(recv_json(&mut b).await.unwrap()["code"], "armed");
}

#[tokio::test]
async fn oversized_proof_fields_are_refused_without_echo() {
    let url = start_relay().await;
    let mut host = register_host(&url).await;
    let big = "a".repeat(300);
    send(&mut host, json!({ "t": "create_pair", "pair_code": "c", "host_key": big, "host_sig": "00" })).await;
    let e = recv_json(&mut host).await.unwrap();
    assert_eq!(e["code"], "bad_request");
    assert!(!e.to_string().contains(&big));
}
