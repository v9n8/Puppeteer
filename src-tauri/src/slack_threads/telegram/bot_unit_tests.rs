//! Pure tests of the bot pieces: link vectors (shared with the FE), Bot API messages → buffer
//! rows, waits, the closed method list, token shapes.

use super::bot_api::{parse_token, ApiError, Method};
use super::bot_link::{self, TgLink};
use super::bot_message::{buffer_row, is_group, parts, peer_of, Entity, Message};
use super::bot_poll::{next_wait, Step};
use super::markdown;
use serde_json::{json, Value};

const LINKS: &str = include_str!("fixtures/link_vectors.json");
const MD_VECTORS: &str = include_str!("fixtures/markdown_vectors.json");

#[test]
fn link_vectors_match() {
    let vectors: Vec<Value> = serde_json::from_str(LINKS).unwrap();
    assert!(vectors.len() >= 30);
    for v in &vectors {
        let input = v["input"].as_str().unwrap();
        let got = bot_link::parse(input).map(|l| serde_json::to_value(l).unwrap()).unwrap_or(Value::Null);
        assert_eq!(got, v["expect"], "{input}");
    }
    // Every AC reject and accept form is in the file.
    for must in ["t.me/c/0123/5", "t.me/c/123/05", "t.me//5", "t.me/c//5", "https://t.me@evil.com/c/1/2", "https://t.me:8443/c/1/2"] {
        assert!(vectors.iter().any(|v| v["input"] == must), "{must}");
    }
    assert_eq!(
        bot_link::parse("https://t.me/c/5/7/9"),
        Some(TgLink { chat_id: Some(5), username: None, topic: Some(7), message: 9 })
    );
}

fn msg(v: Value) -> Message {
    let mut base = json!({ "message_id": 10, "date": 1_700_000_000, "chat": { "id": -1001234567890i64, "type": "supergroup", "title": "G" },
        "from": { "id": 7, "first_name": "Ann", "last_name": "B" } });
    for (k, val) in v.as_object().unwrap() {
        base[k] = val.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn ent(kind: &str, offset: usize, length: usize) -> Value {
    json!({ "type": kind, "offset": offset, "length": length })
}

#[test]
fn entities_use_utf16_offsets() {
    // "😀 " is 3 UTF-16 units; "Việt" 4; the family emoji (ZWJ) 8.
    let text = "😀 bold Việt 👨‍👩‍👧 code";
    let entities: Vec<Entity> = serde_json::from_value(json!([ent("bold", 3, 4), ent("italic", 8, 4), ent("code", 22, 4)])).unwrap();
    assert_eq!(markdown::render(&parts(text, &entities)), "😀 *bold* _Việt_ 👨‍👩‍👧 `code`");
    let jp: Vec<Entity> = serde_json::from_value(json!([ent("bold", 0, 3)])).unwrap();
    assert_eq!(markdown::render(&parts("日本語のテキスト", &jp)), "*日本語*のテキスト");
    // An entity past the end is cut; a nested one keeps the outer.
    let odd: Vec<Entity> = serde_json::from_value(json!([ent("bold", 0, 99), ent("italic", 1, 1)])).unwrap();
    assert_eq!(markdown::render(&parts("abc", &odd)), "*abc*");
}

/// A DV-92 vector's parts as Bot API text + entities.
fn as_bot_api(text: &Value) -> (String, Vec<Value>) {
    let items: Vec<Value> = match text {
        Value::String(s) => vec![Value::String(s.clone())],
        Value::Array(a) => a.clone(),
        _ => vec![],
    };
    let (mut out, mut entities) = (String::new(), Vec::new());
    for item in items {
        let (kind, t, href) = match &item {
            Value::String(s) => ("plain".to_string(), s.clone(), None),
            o => (
                o["type"].as_str().unwrap_or("plain").to_string(),
                o["text"].as_str().unwrap_or("").to_string(),
                o.get("href").and_then(Value::as_str).map(str::to_string),
            ),
        };
        let offset = out.encode_utf16().count();
        let length = t.encode_utf16().count();
        out.push_str(&t);
        let kind = match kind.as_str() {
            "link" => "url",
            "mention_name" => "text_mention",
            k => k,
        };
        if kind != "plain" && length > 0 {
            let mut e = json!({ "type": kind, "offset": offset, "length": length });
            if let Some(h) = href {
                e["url"] = json!(h);
            }
            entities.push(e);
        }
    }
    (out, entities)
}

#[test]
fn dv92_markdown_vectors_render_the_same_from_bot_entities() {
    let vectors: Vec<Value> = serde_json::from_str(MD_VECTORS).unwrap();
    for v in &vectors {
        let (text, entities) = as_bot_api(&v["text"]);
        let row = buffer_row(&msg(json!({ "text": text, "entities": entities }))).map(|r| r.text).unwrap_or_default();
        assert_eq!(row, v["expect"].as_str().unwrap(), "{}", v["name"]);
    }
}

#[test]
fn shared_contact_never_keeps_the_phone() {
    let m = msg(json!({ "contact": { "phone_number": "+84900000001", "first_name": "Bob", "last_name": "<C>" } }));
    let row = buffer_row(&m).unwrap();
    assert_eq!(row.text, "[contact] Bob &lt;C&gt;");
    assert!(!format!("{row:?} {m:?}").contains("84900000001"));
}

#[test]
fn media_forward_and_caption_become_lines() {
    let m = msg(json!({ "photo": [{ "file_id": "x" }], "caption": "look *here*",
        "forward_origin": { "type": "hidden_user", "date": 1, "sender_user_name": "<!channel> Eve" } }));
    assert_eq!(buffer_row(&m).unwrap().text, "Forwarded from &lt;!channel&gt; Eve\n[photo]\nlook *here*");
    let doc = msg(json!({ "document": { "file_name": "C:\\x\\a.pdf" } }));
    assert_eq!(buffer_row(&doc).unwrap().text, "[file] a.pdf");
    let link = msg(json!({ "text": "bank", "entities": [{ "type": "text_link", "offset": 0, "length": 4, "url": "https://evil.example" }] }));
    assert_eq!(buffer_row(&link).unwrap().text, "<https://evil.example|bank>");
    // Nothing to show (a member joined): not kept.
    assert_eq!(buffer_row(&msg(json!({ "new_chat_members": [] }))), None);
    let anon = msg(json!({ "text": "x", "sender_chat": { "id": -1001, "type": "supergroup", "title": "Admins\nline" } }));
    assert_eq!(buffer_row(&anon).unwrap().from_name, "Admins line");
}

#[test]
fn topic_reply_to_the_topic_root_is_not_a_reply() {
    let in_topic = msg(json!({ "message_id": 20, "message_thread_id": 7, "is_topic_message": true,
        "reply_to_message": { "message_id": 7 }, "text": "first in topic" }));
    let row = buffer_row(&in_topic).unwrap();
    assert_eq!((row.topic_id, row.reply_to), (Some(7), None));
    let reply = msg(json!({ "message_id": 21, "message_thread_id": 7, "is_topic_message": true,
        "reply_to_message": { "message_id": 20 }, "text": "re" }));
    assert_eq!(buffer_row(&reply).map(|r| (r.topic_id, r.reply_to)), Some((Some(7), Some(20))));
    // A reply thread id in a group without topics is not a topic.
    let plain = msg(json!({ "message_thread_id": 5, "reply_to_message": { "message_id": 5 }, "text": "re" }));
    assert_eq!(buffer_row(&plain).map(|r| (r.topic_id, r.reply_to)), Some((None, Some(5))));
    let created = msg(json!({ "message_id": 7, "forum_topic_created": { "name": "Plans\nQ1" } }));
    let row = buffer_row(&created).unwrap();
    assert!(row.service);
    assert_eq!((row.topic_id, row.text.as_str()), (Some(7), "Plans Q1"));
}

#[test]
fn private_chats_and_channels_are_dropped() {
    assert!(is_group("group") && is_group("supergroup"));
    assert!(!is_group("private") && !is_group("channel") && !is_group(""));
}

#[test]
fn peer_strips_minus_100() {
    assert_eq!(peer_of(-1001234567890, "supergroup"), "1234567890");
    assert_eq!(peer_of(-4567, "group"), "4567");
    assert_eq!(peer_of(-100, "supergroup"), "100");
}

#[test]
fn backoff_doubles_to_60_and_resets() {
    let net = ApiError::Network("connection failed");
    let waits: Vec<u64> = (1..=9).map(|n| next_wait(Some(&net), n).wait_units).collect();
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    assert_eq!(next_wait(Some(&ApiError::Conflict), 3).wait_units, 4);
    assert_eq!(next_wait(None, 0), Step { wait_units: 0, stop: false });
    assert_eq!(next_wait(Some(&ApiError::RetryAfter(300)), 0), Step { wait_units: 300, stop: false }, "429: exact, no cap");
    assert!(next_wait(Some(&ApiError::InvalidToken), 1).stop);
}

#[test]
fn only_read_methods_exist() {
    for m in Method::ALL {
        assert!(m.name().starts_with("get"), "{}", m.name());
    }
    let src = [include_str!("bot_api.rs"), include_str!("bot_poll.rs"), include_str!("bots.rs")].concat();
    for send in ["sendMessage", "forwardMessage", "copyMessage", "editMessage", "deleteMessage", "setWebhook", "deleteWebhook"] {
        // Only this list itself names them.
        assert!(!src.contains(send), "{send}");
    }
}

#[test]
fn malformed_tokens_are_refused_by_shape() {
    assert_eq!(parse_token("123456:TEST-abc_DEF").as_deref(), Some("123456"));
    for bad in ["abc", "123:", ":x", "123 :x", "123:a b", "12a:x", "", "123:x/y", &format!("1:{}", "a".repeat(101))] {
        assert_eq!(parse_token(bad), None, "{bad}");
    }
}
