use super::*;
use serde_json::json;

const S: &str = "sess-a";

fn claims(capacity: usize) -> MessageClaims {
    MessageClaims::with_limits(capacity, CLAIM_TTL)
}

fn shared() -> SharedClaims {
    Arc::new(Mutex::new(MessageClaims::default()))
}

fn cmd(v: serde_json::Value) -> CmdPayload {
    serde_json::from_value(v).unwrap()
}

#[test]
fn a_new_id_is_fresh_then_in_flight_until_finished() {
    let mut c = claims(8);
    let t0 = Instant::now();
    assert_eq!(c.begin(S, "m1", t0), Begin::Fresh);
    assert_eq!(c.begin(S, "m1", t0), Begin::InFlight);
}

#[test]
fn a_delivered_id_answers_its_result() {
    let mut c = claims(8);
    let t0 = Instant::now();
    c.begin(S, "m1", t0);
    c.deliver(S, "m1", Some("run_9".into()), t0);
    assert_eq!(c.begin(S, "m1", t0), Begin::Delivered(Some("run_9".into())));
    c.begin(S, "m2", t0);
    c.deliver(S, "m2", None, t0);
    assert_eq!(c.begin(S, "m2", t0), Begin::Delivered(None));
}

#[test]
fn a_released_id_is_fresh_again() {
    let mut c = claims(8);
    let t0 = Instant::now();
    c.begin(S, "m1", t0);
    c.release(S, "m1");
    assert_eq!(c.begin(S, "m1", t0), Begin::Fresh);
}

#[test]
fn the_oldest_claim_goes_over_capacity() {
    let mut c = claims(2);
    let t0 = Instant::now();
    for id in ["m1", "m2", "m3"] {
        c.begin(S, id, t0);
        c.deliver(S, id, None, t0);
    }
    assert_eq!(c.begin(S, "m1", t0), Begin::Fresh, "evicted");
    assert_eq!(c.begin(S, "m3", t0), Begin::Delivered(None));
}

#[test]
fn a_claim_expires_after_the_ttl() {
    let mut c = claims(8);
    let t0 = Instant::now();
    c.begin(S, "m1", t0);
    c.deliver(S, "m1", None, t0);
    assert_eq!(c.begin(S, "m1", t0 + CLAIM_TTL - Duration::from_secs(1)), Begin::Delivered(None));
    assert_eq!(c.begin(S, "m1", t0 + CLAIM_TTL), Begin::Fresh);
}

#[test]
fn sessions_do_not_share_ids() {
    let mut c = claims(8);
    let t0 = Instant::now();
    c.begin("a", "m1", t0);
    c.deliver("a", "m1", Some("run_1".into()), t0);
    assert_eq!(c.begin("b", "m1", t0), Begin::Fresh);
    assert_eq!(c.begin("a", "m1", t0), Begin::Delivered(Some("run_1".into())));
}

#[test]
fn ids_are_checked() {
    assert!(valid_id(&"a".repeat(MAX_ID_LEN)));
    assert!(valid_id("Az09_-"));
    // What the controller's crypto.randomUUID() produces.
    assert!(valid_id("3b241101-e2bb-4255-8caf-4136c566a962"));
    for bad in ["", "a/b", "a b", "é", "a.b"] {
        assert!(!valid_id(bad), "{bad:?}");
    }
    assert!(!valid_id(&"a".repeat(MAX_ID_LEN + 1)));
}

#[test]
fn a_bad_id_is_refused_before_anything_is_claimed() {
    let s = shared();
    let t0 = Instant::now();
    assert!(matches!(gate(&s, S, Some("a/b"), t0), Gate::Refuse(RejectReason::Malformed)));
    assert!(matches!(gate(&s, S, Some(&"a".repeat(65)), t0), Gate::Refuse(RejectReason::Malformed)));
    assert!(lock(&s).map.is_empty());
}

#[test]
fn the_gate_walks_fresh_in_flight_then_duplicate() {
    let s = shared();
    let t0 = Instant::now();
    let Gate::Go(claim) = gate(&s, S, Some("m1"), t0) else { panic!("fresh") };
    assert!(matches!(gate(&s, S, Some("m1"), t0), Gate::Refuse(RejectReason::InFlight)));
    claim.deliver(Some("run_9".into()));
    assert!(matches!(gate(&s, S, Some("m1"), t0), Gate::Duplicate(Some(r)) if r == "run_9"));
}

#[test]
fn dropping_an_undelivered_claim_releases_it() {
    let s = shared();
    let t0 = Instant::now();
    let Gate::Go(claim) = gate(&s, S, Some("m1"), t0) else { panic!("fresh") };
    drop(claim);
    assert!(matches!(gate(&s, S, Some("m1"), t0), Gate::Go(_)));
}

#[test]
fn a_delivered_claim_survives_its_drop() {
    let s = shared();
    let t0 = Instant::now();
    let Gate::Go(claim) = gate(&s, S, Some("m1"), t0) else { panic!("fresh") };
    claim.deliver(None);
    assert!(matches!(gate(&s, S, Some("m1"), t0), Gate::Duplicate(None)));
}

#[test]
fn no_id_is_a_noop_claim() {
    let s = shared();
    let t0 = Instant::now();
    for _ in 0..2 {
        let Gate::Go(claim) = gate(&s, S, None, t0) else { panic!("an old controller always proceeds") };
        claim.deliver(Some("run_1".into()));
    }
    // No bound session tag: no dedupe either.
    for _ in 0..2 {
        assert!(matches!(gate(&s, "", Some("m1"), t0), Gate::Go(_)));
    }
    assert!(lock(&s).map.is_empty());
}

#[test]
fn the_duplicate_ack_carries_the_first_result() {
    let c = cmd(json!({ "action": "start_run", "command_id": "c1", "project_id": "p1", "client_msg_id": "m1" }));
    let Some(StreamPayload::CommandAck { accepted, reason, run_id, path, .. }) =
        ack_for(&c, "start_run", true, RejectReason::Duplicate, Some("run_9".into()))
    else {
        panic!("ack")
    };
    assert!(accepted);
    assert_eq!(reason.as_deref(), Some("duplicate_request"));
    assert_eq!(run_id.as_deref(), Some("run_9"));
    assert_eq!(path, None);

    let p = cmd(json!({ "action": "save_pasted_text", "command_id": "c2", "run_id": "r1", "client_msg_id": "m2" }));
    let Some(StreamPayload::CommandAck { run_id, path, .. }) =
        ack_for(&p, "save_pasted_text", true, RejectReason::Duplicate, Some("/p/1.txt".into()))
    else {
        panic!("ack")
    };
    assert_eq!(run_id, None);
    assert_eq!(path.as_deref(), Some("/p/1.txt"));

    let Some(StreamPayload::CommandAck { accepted, reason, .. }) =
        ack_for(&c, "start_run", false, RejectReason::InFlight, None)
    else {
        panic!("ack")
    };
    assert!(!accepted);
    assert_eq!(reason.as_deref(), Some("in_flight"));

    let no_id = cmd(json!({ "action": "send_chat_message", "run_id": "r1" }));
    assert!(ack_for(&no_id, "send_chat_message", false, RejectReason::InFlight, None).is_none());
}

#[test]
fn the_field_is_optional_on_the_wire() {
    let with = cmd(json!({ "action": "send_chat_message", "run_id": "r1", "text": "hi", "client_msg_id": "m1" }));
    assert_eq!(with.client_msg_id.as_deref(), Some("m1"));
    let without = cmd(json!({ "action": "send_chat_message", "run_id": "r1", "text": "hi" }));
    assert_eq!(without.client_msg_id, None);
}

#[test]
fn in_flight_has_its_wire_string() {
    assert_eq!(RejectReason::InFlight.as_str(), "in_flight");
}
