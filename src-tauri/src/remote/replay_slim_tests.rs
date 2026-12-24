use super::*;
use crate::remote::forwarder::{replay_history, SeqCounter};
use crate::remote::protocol::StreamPayload;
use crate::remote::room_session::RoomSession;
use serde_json::json;

fn b64(n: usize) -> String {
    "A".repeat(n)
}

fn placeholder() -> Value {
    json!({ "type": "text", "text": REPLAY_IMAGE_PLACEHOLDER })
}

fn slim(v: &Value) -> Value {
    serde_json::from_str(&slim_line(&v.to_string())).unwrap()
}

#[test]
fn a_prompt_image_becomes_a_placeholder() {
    // A prompt with a pasted image, as the Host logs it for Claude and Codex runs.
    let line = json!({"type":"user","at":"2026-12-22T10:00:00Z","message":{"role":"user","content":[
        {"type":"text","text":"look"},
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":b64(300_000)}},
    ]}});
    let out = slim(&line);
    assert_eq!(
        out,
        json!({"type":"user","at":"2026-12-22T10:00:00Z","message":{"role":"user","content":[
            {"type":"text","text":"look"}, placeholder(),
        ]}})
    );
}

#[test]
fn nested_and_url_images_are_replaced() {
    let line = json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[
        {"type":"text","text":"shot"},
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":b64(1000)}},
        {"type":"image","url":"data:image/png;base64,iVBORw0KGgo="},
        {"type":"image","image_url":"data:image/jpeg;base64,/9j/4AAQ"},
        {"type":"image","url":"https://example.com/a.png"},
    ]}]}});
    let out = slim(&line);
    assert_eq!(
        out["message"]["content"][0]["content"],
        json!([
            {"type":"text","text":"shot"}, placeholder(), placeholder(), placeholder(),
            {"type":"image","url":"https://example.com/a.png"},
        ])
    );
}

#[test]
fn a_codex_mcp_image_is_replaced() {
    // Codex logs MCP results raw: the image carries its own `data`, no `source`.
    let line = json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_9",
        "content":[{"type":"text","text":"Screenshot taken"},{"type":"image","data":b64(200_000),"mimeType":"image/png"}],
        "is_error":false}]}});
    let out = slim(&line);
    assert_eq!(
        out["message"]["content"][0]["content"],
        json!([{"type":"text","text":"Screenshot taken"}, placeholder()])
    );
    assert_eq!(out["message"]["content"][0]["tool_use_id"], "call_9");
}

#[test]
fn the_cli_image_copy_is_dropped() {
    let line = json!({"type":"user","message":{"content":[]},
        "tool_use_result":{"type":"image","file":{"base64":b64(50_000),"type":"image/png","originalSize":123}}});
    let out = slim(&line);
    assert_eq!(
        out["tool_use_result"],
        json!({"type":"image","file":{"base64":REPLAY_IMAGE_PLACEHOLDER,"type":"image/png","originalSize":123}})
    );
    // Images already moved to the run folder carry no bytes: the line stays as is.
    let file = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"image","source":{"type":"_puppeteer_file","path":"images/0123456789abcdef.png","media_type":"image/png"}}]}]}}"#;
    assert_eq!(slim_line(file), file);
}

fn assert_cut(s: &str, original_len: usize) {
    let (kept, marker) = s.rsplit_once("…[truncated ").unwrap();
    assert!(kept.len() <= REPLAY_MAX_STRING);
    assert_eq!(marker, format!("{} bytes]", original_len - kept.len()));
}

#[test]
fn a_long_string_is_cut_on_a_char_boundary() {
    // A 3-byte char straddles the 64 KiB mark.
    let long = format!("{}€{}", "a".repeat(REPLAY_MAX_STRING - 1), "b".repeat(100_000 - REPLAY_MAX_STRING));
    let out = slim(&json!({"type":"user","message":{"content":[{"type":"text","text":long}]}}));
    let text = out["message"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with(&"a".repeat(REPLAY_MAX_STRING - 1)));
    assert!(!text.contains('€'), "the straddling char is dropped whole");
    assert_eq!(text, format!("{}…[truncated {} bytes]", "a".repeat(REPLAY_MAX_STRING - 1), long.len() - (REPLAY_MAX_STRING - 1)));
    assert_cut(text, long.len());

    // A long Codex command output (tool_result content as a string).
    let output = "x".repeat(100_000);
    let out = slim(&json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":"call_1","content":output,"is_error":false}]}}));
    assert_cut(out["message"]["content"][0]["content"].as_str().unwrap(), output.len());
    // A string at the limit is kept whole.
    let edge = json!({"type":"text","text":"y".repeat(REPLAY_MAX_STRING)}).to_string();
    assert_eq!(slim_line(&edge), edge);
}

#[test]
fn a_long_non_json_line_is_only_cut() {
    let line = "plain text ".repeat(10_000);
    let out = slim_line(&line);
    assert!(line.starts_with(out.split("…[truncated ").next().unwrap()));
    assert_cut(&out, line.len());
}

#[test]
fn an_untouched_line_keeps_its_bytes() {
    for line in [
        r#"{"z":1, "a":"x",  "n":1.0}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"call_1","name":"Bash","input":{"command":"ls"}}]}}"#,
        "not json at all",
    ] {
        assert_eq!(slim_line(line), line);
    }
}

#[test]
fn the_budget_keeps_the_newest_lines() {
    let raw: Vec<String> = (0..REPLAY_MAX_LINES).map(|i| format!("{i:06}{}", "x".repeat(5 * 1024 - 6))).collect();
    let kept = select_lines(raw.clone());
    let total: usize = kept.iter().map(String::len).sum();
    assert!(total <= REPLAY_BUDGET_BYTES, "{total} over budget");
    assert_eq!(kept.len(), REPLAY_BUDGET_BYTES / (5 * 1024), "as many as fit");
    assert_eq!(kept.last(), raw.last(), "newest kept");
    assert_eq!(kept[..], raw[raw.len() - kept.len()..], "a contiguous tail, in order");

    let parts = batches(kept.clone());
    assert!(parts.len() > 1);
    for b in &parts {
        assert!(!b.is_empty() && b.len() <= REPLAY_BATCH);
        assert!(b.iter().map(String::len).sum::<usize>() <= REPLAY_BATCH_BYTES);
    }
    assert_eq!(parts.concat(), kept);
    // Small lines: the line count closes a batch.
    let small = batches((0..450).map(|i| i.to_string()).collect());
    assert_eq!(small.iter().map(Vec::len).collect::<Vec<_>>(), [REPLAY_BATCH, REPLAY_BATCH, 50]);
    // A line over the batch bytes, between small ones, travels in a batch of its own.
    let big = batches(vec!["a".repeat(10), "b".repeat(300 * 1024), "c".repeat(10)]);
    assert_eq!(big.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
}

/// Every History frame the Controller would get: (lines, done).
fn replay(path: &std::path::Path) -> (usize, Vec<(Vec<String>, bool)>) {
    let (host, ctrl) = RoomSession::test_pair();
    let (tx, mut rx) = crate::remote::outbound::channel();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let sent = rt.block_on(replay_history(&host, "rm_1", "r_1", path, None, &tx, &SeqCounter::default()));
    drop(tx);
    let _ = std::fs::remove_file(path);
    let mut frames = Vec::new();
    while let Ok(env) = rx.try_recv() {
        let pt = ctrl.open(env.cipher.as_deref().unwrap()).unwrap();
        if let StreamPayload::History { lines, done, .. } = serde_json::from_slice(&pt).unwrap() {
            frames.push((lines, done));
        }
    }
    (sent, frames)
}

fn temp_log(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("puppeteer-replay-slim-{tag}-{}.log", uuid::Uuid::new_v4().simple()))
}

#[test]
fn a_huge_last_line_goes_alone() {
    // 3 MB of 1 KB strings: nothing to cut, yet it is the newest line.
    let blocks: Vec<Value> = (0..3000).map(|_| json!({"type":"text","text":"z".repeat(1000)})).collect();
    let huge = json!({"type":"user","message":{"content":blocks}}).to_string();
    assert!(huge.len() > 3_000_000);
    let path = temp_log("huge");
    std::fs::write(&path, format!("line-a\nline-b\n{huge}\n")).unwrap();
    let (sent, frames) = replay(&path);
    assert_eq!(sent, 1);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0], (vec![huge], true));
}

#[test]
fn replay_history_sends_slimmed_lines() {
    let image = json!({"type":"user","message":{"content":[
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":b64(300_000)}}]}});
    let path = temp_log("image");
    std::fs::write(&path, format!("line-a\n{image}\n")).unwrap();
    let (sent, frames) = replay(&path);
    assert_eq!(sent, 2);
    assert_eq!(frames.len(), 1);
    let (lines, done) = &frames[0];
    assert!(done);
    assert_eq!(lines[0], "line-a");
    assert!(!lines[1].contains("AAAA"), "no base64 left");
    assert_eq!(serde_json::from_str::<Value>(&lines[1]).unwrap()["message"]["content"][0], placeholder());
}
