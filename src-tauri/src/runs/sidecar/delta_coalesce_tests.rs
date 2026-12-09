use super::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn base() -> Instant {
    Instant::from_std(std::time::Instant::now())
}

fn delta(index: u64, d: Value) -> Value {
    json!({
        "type": "stream_event",
        "event": { "type": "content_block_delta", "index": index, "delta": d },
        "parent_tool_use_id": null,
        "uuid": format!("u-{index}-{}", d),
        "session_id": "s",
    })
}

fn text(index: u64, t: &str) -> Value {
    delta(index, json!({ "type": "text_delta", "text": t }))
}

fn stop(index: u64) -> Value {
    json!({ "type": "stream_event", "event": { "type": "content_block_stop", "index": index }, "parent_tool_use_id": null })
}

fn text_of(v: &Value) -> &str {
    v["event"]["delta"]["text"].as_str().unwrap()
}

/// Pushes each event at its time, flushing on deadlines as the drain's timer
/// arm would, then flushes the tail.
fn replay(events: &[(Duration, Value)]) -> Vec<(Duration, Value)> {
    let t0 = base();
    let mut c = DeltaCoalescer::default();
    let mut out = Vec::new();
    for (t, v) in events {
        let now = t0 + *t;
        if let Some(d) = c.deadline().filter(|d| *d <= now) {
            out.push((d - t0, c.take().unwrap()));
        }
        out.extend(c.push(v, now).into_iter().map(|e| (*t, e)));
    }
    let end = events.last().map_or(Duration::ZERO, |(t, _)| *t);
    out.extend(c.take().map(|e| (end, e)));
    out
}

#[test]
fn a_thousand_text_deltas_in_the_window_make_one_event() {
    let events: Vec<_> = (0..1000u64)
        .map(|i| (Duration::from_micros(i * 40), text(0, &format!("{i},"))))
        .collect();
    let out = replay(&events);
    assert_eq!(out.len(), 1);
    let want: String = (0..1000).map(|i| format!("{i},")).collect();
    assert_eq!(text_of(&out[0].1), want);
}

#[test]
fn a_stop_between_deltas_keeps_order() {
    let t0 = base();
    let mut c = DeltaCoalescer::default();
    let mut out = Vec::new();
    for v in [text(0, "a"), text(0, "b"), stop(0), text(0, "c")] {
        out.extend(c.push(&v, t0));
    }
    out.extend(c.take());
    assert_eq!(out.len(), 3);
    assert_eq!(text_of(&out[0]), "ab");
    assert_eq!(out[1], stop(0));
    assert_eq!(text_of(&out[2]), "c");
}

#[test]
fn interleaved_indexes_never_merge() {
    let t0 = base();
    let mut c = DeltaCoalescer::default();
    let mut out = Vec::new();
    for v in [text(0, "a"), text(1, "x"), text(0, "b"), text(1, "y")] {
        out.extend(c.push(&v, t0));
    }
    out.extend(c.take());
    let got: Vec<_> = out.iter().map(|v| (v["event"]["index"].as_u64().unwrap(), text_of(v))).collect();
    assert_eq!(got, [(0, "a"), (1, "x"), (0, "b"), (1, "y")]);
}

#[test]
fn another_parent_tool_use_id_never_merges() {
    let t0 = base();
    let mut c = DeltaCoalescer::default();
    let mut sub = text(0, "sub");
    sub["parent_tool_use_id"] = json!("toolu_1");
    let mut out = Vec::new();
    for v in [text(0, "main"), sub.clone(), text(0, "more")] {
        out.extend(c.push(&v, t0));
    }
    out.extend(c.take());
    let got: Vec<_> = out.iter().map(text_of).collect();
    assert_eq!(got, ["main", "sub", "more"]);
    assert_eq!(out[1], sub);
}

#[test]
fn signature_unknown_start_and_noise_flush_and_pass_unchanged() {
    let others = [
        delta(0, json!({ "type": "signature_delta", "signature": "sig" })),
        delta(0, json!({ "type": "citations_delta", "citation": {} })),
        json!({ "type": "stream_event", "event": { "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } } }),
        json!({ "type": "system", "subtype": "thinking_tokens", "estimated_tokens": 10 }),
    ];
    for other in others {
        let t0 = base();
        let mut c = DeltaCoalescer::default();
        assert!(c.push(&text(0, "a"), t0).is_empty());
        assert!(!mergeable(&Some(other.clone())), "{other}");
        let out = c.push(&other, t0);
        assert_eq!(out.len(), 2, "{other}");
        assert_eq!(text_of(&out[0]), "a");
        assert_eq!(out[1], other);
        assert!(c.take().is_none());
    }
}

#[test]
fn the_deadline_is_the_first_delta_plus_50ms() {
    let t0 = base();
    let mut c = DeltaCoalescer::default();
    assert_eq!(c.deadline(), None);
    c.push(&text(0, "a"), t0);
    c.push(&text(0, "b"), t0 + Duration::from_millis(30));
    assert_eq!(c.deadline(), Some(t0 + Duration::from_millis(50)));
    // A same-block delta at or past the deadline starts a new batch.
    let out = c.push(&text(0, "c"), t0 + Duration::from_millis(50));
    assert_eq!(out.len(), 1);
    assert_eq!(text_of(&out[0]), "ab");
    assert_eq!(c.deadline(), Some(t0 + Duration::from_millis(100)));
}

#[test]
fn take_after_the_deadline_returns_the_batch() {
    let t0 = base();
    let mut c = DeltaCoalescer::default();
    c.push(&text(2, "x"), t0);
    c.push(&text(2, "y"), t0 + Duration::from_millis(10));
    assert_eq!(text_of(&c.take().unwrap()), "xy");
    assert_eq!(c.deadline(), None);
    assert!(c.take().is_none());
}

fn key_set(v: &Value, path: &str, out: &mut BTreeSet<String>) {
    if let Value::Object(m) = v {
        for (k, child) in m {
            let p = format!("{path}/{k}");
            out.insert(p.clone());
            key_set(child, &p, out);
        }
    }
}

#[test]
fn merged_event_has_the_single_delta_key_set() {
    for (first, second) in [
        (text(0, "a"), text(0, "b")),
        (
            delta(3, json!({ "type": "thinking_delta", "thinking": "hm" })),
            delta(3, json!({ "type": "thinking_delta", "thinking": "m" })),
        ),
        (
            delta(1, json!({ "type": "input_json_delta", "partial_json": "{\"a\"" })),
            delta(1, json!({ "type": "input_json_delta", "partial_json": ":1}" })),
        ),
    ] {
        let t0 = base();
        let mut c = DeltaCoalescer::default();
        c.push(&first, t0);
        c.push(&second, t0);
        let merged = c.take().unwrap();
        let (mut want, mut got) = (BTreeSet::new(), BTreeSet::new());
        key_set(&first, "", &mut want);
        key_set(&merged, "", &mut got);
        assert_eq!(got, want);
        // Envelope is the first delta's; only the string grew.
        assert_eq!(merged["uuid"], first["uuid"]);
        let f = field(merged["event"]["delta"]["type"].as_str().unwrap());
        let joined = format!("{}{}", first["event"]["delta"][f].as_str().unwrap(), second["event"]["delta"][f].as_str().unwrap());
        assert_eq!(merged["event"]["delta"][f], json!(joined));
    }
}

/// The drain itself needs an `AppHandle`, which the crate has no test harness
/// for, so its flush points are pinned by source order.
#[test]
fn drain_flushes_before_result_and_before_the_tail() {
    let line = include_str!("drain_line.rs").replace("\r\n", "\n");
    let pos = |src: &str, needle: &str| src.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
    let top_flush = pos(&line, "if !delta_coalesce::mergeable(parsed) {");
    assert!(top_flush < pos(&line, "match (parsed.as_ref(), kind)"), "flush before any line is handled");
    assert!(top_flush < pos(&line, "drain_result::on_result("));
    // `first_token_ms` is stamped from the raw delta, not the merged one.
    assert!(pos(&line, "timing.on_event(") < pos(&line, "deltas.emit(v, now)"));
    assert!(!line.contains("app.emit(&format!(\"run:event:{}\", run_id), v.clone())"), "raw events go through the coalescer");

    let drain = include_str!("../sidecar.rs").replace("\r\n", "\n");
    let tick = pos(&drain, "_ = flush_tick.tick() =>");
    let tick_flush = tick + pos(&drain[tick..], "deltas.flush()");
    assert!(tick_flush < tick + pos(&drain[tick..], "live.flush("), "deltas go out before live records");
    assert!(drain.contains("super::deadline::sleep_until(deltas.deadline())"));
    let after_loop = pos(&drain, "    deltas.flush();\n    routing.close().await;");
    assert!(after_loop < pos(&drain, "drain_tail::finish_drain("), "the tail flush runs once the loop is over");
}

/// A deterministic stand-in for one streamed turn (no engine is run): a
/// thinking block, a tool-free text answer, and the block / message markers,
/// with delta gaps cycling through a jittered pattern (bursts and pauses,
/// about 90 deltas a second). The numbers it prints are synthetic.
fn synthetic_turn() -> Vec<(Duration, Value)> {
    const GAPS_MS: [u64; 12] = [0, 1, 9, 14, 0, 22, 11, 3, 17, 8, 30, 12];
    let mut t = 0u64;
    let mut gap = 0usize;
    let mut out = Vec::new();
    let mut at = |t: u64, v: Value| out.push((Duration::from_millis(t), v));
    let marker = |e: Value| json!({ "type": "stream_event", "event": e, "parent_tool_use_id": null });
    at(t, marker(json!({ "type": "message_start", "message": {} })));
    at(t, marker(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } })));
    for (block, kind, field, n) in [(0u64, "thinking_delta", "thinking", 180), (1, "text_delta", "text", 720)] {
        if block == 1 {
            at(t, marker(json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } })));
        }
        for i in 0..n {
            t += GAPS_MS[gap % GAPS_MS.len()];
            gap += 1;
            let mut d = json!({ "type": kind });
            d[field] = json!(format!("w{i} "));
            at(t, delta(block, d));
        }
        if block == 0 {
            at(t, delta(0, json!({ "type": "signature_delta", "signature": "sig" })));
        }
        at(t, stop(block));
    }
    at(t, marker(json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" } })));
    at(t, marker(json!({ "type": "message_stop" })));
    out
}

fn peak_per_second(times: impl Iterator<Item = Duration>) -> usize {
    let mut buckets = BTreeMap::new();
    for t in times {
        *buckets.entry(t.as_secs()).or_insert(0usize) += 1;
    }
    buckets.into_values().max().unwrap_or(0)
}

fn block_text(events: impl Iterator<Item = Value>) -> BTreeMap<u64, String> {
    let mut out = BTreeMap::new();
    for v in events {
        let d = &v["event"]["delta"];
        if let Some(s) = d["text"].as_str().or(d["thinking"].as_str()) {
            out.entry(v["event"]["index"].as_u64().unwrap()).or_insert_with(String::new).push_str(s);
        }
    }
    out
}

#[test]
fn fixture_replay_counts() {
    let input = synthetic_turn();
    let out = replay(&input);
    assert_eq!(block_text(input.iter().map(|(_, v)| v.clone())), block_text(out.iter().map(|(_, v)| v.clone())));
    let (before, after) = (input.len(), out.len());
    // Deterministic synthetic turn: a coalescing regression must fail here, not just print a worse ratio.
    assert!(before >= 5 * after, "run:event before {before}, after {after}: fewer than 5x");
    let (peak_before, peak_after) = (peak_per_second(input.iter().map(|(t, _)| *t)), peak_per_second(out.iter().map(|(t, _)| *t)));
    println!(
        "synthetic turn: run:event before {before}, after {after} ({:.1}x fewer); peak per second before {peak_before}, after {peak_after}",
        before as f64 / after as f64
    );
}
