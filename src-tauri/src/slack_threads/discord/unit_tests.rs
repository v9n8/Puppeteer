//! Pure parts: markdown vectors, message mapping, snowflake ts, token shape.

use super::markdown::{to_mrkdwn, Names};
use super::message::{self, Message};
use super::token::{parse_token, DiscordTokens, FakeToken};
use super::{snowflake_secs, snowflake_ts};
use crate::slack_threads::fetched::ts_key;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

fn names() -> Names {
    let mut n = Names::default();
    n.users.insert(400_000_000_000_000_001, "Alice A".into());
    n.users.insert(400_000_000_000_000_002, "Bob <b>".into());
    n.roles.insert(500_000_000_000_000_001, "Mods".into());
    n.roles.insert(100_000_000_000_000_001, "@everyone".into());
    n.channels.insert(200_000_000_000_000_001, "general".into());
    n
}

#[test]
fn markdown_vectors_match() {
    let vectors: Vec<Value> = serde_json::from_str(include_str!("fixtures/markdown_vectors.json")).unwrap();
    assert!(vectors.len() >= 40);
    let n = names();
    for v in vectors {
        let input = v["input"].as_str().unwrap();
        assert_eq!(to_mrkdwn(input, &n), v["expect"].as_str().unwrap(), "{input}");
    }
}

/// Every `<…>` the converter writes is a link to an http(s) target it built.
fn only_web_links(out: &str) -> bool {
    let mut rest = out;
    while let Some(i) = rest.find('<') {
        let tail = &rest[i + 1..];
        let Some(end) = tail.find('>') else { return false };
        let inner = &tail[..end];
        let target = inner.split('|').next().unwrap_or("");
        if !(target.starts_with("https://") || target.starts_with("http://")) || target.contains(['<', '>', ' ']) {
            return false;
        }
        rest = &tail[end + 1..];
    }
    true
}

#[test]
fn plain_text_never_yields_a_slack_token() {
    let n = names();
    let inputs = [
        "<@U123>", "<!channel>", "<!here|here>", "<https://a|b>", "<#C123|general>", "@everyone", "@here", "&lt;",
        "<script>alert(1)</script>", "<@400000000000000002>", "**<!channel>**", "`<!channel>`", "```\n<!here>\n```",
        "[<!channel>](https://ok.example)", "[x](<https://a|b>)", "> <@U1>", "||<!everyone>||", "<t:abc>", "<:x:1>",
        "</a b:1>", "<a:<!c>:1>", "x <https://ok.example> y", "https://ok.example/<!here>", "\\<@U1>",
    ];
    for input in inputs {
        let out = to_mrkdwn(input, &n);
        assert!(!out.contains("<@") && !out.contains("<!") && !out.contains("<#"), "{input} → {out}");
        assert!(only_web_links(&out), "{input} → {out}");
    }
}

fn base(content: &str) -> Value {
    json!({
        "id": "300000000000000010", "type": 0, "content": content,
        "author": { "id": "400000000000000001", "username": "alice", "global_name": "Alice A", "avatar": "abc", "bot": false },
    })
}

fn parse(v: Value) -> Message {
    serde_json::from_value(v).unwrap()
}

#[test]
fn embeds_stickers_polls_fill_an_empty_message() {
    let mut v = base("");
    v["embeds"] = json!([{ "type": "rich", "title": "Build <ok>", "description": "**done** <@U1>", "url": "https://ci.example/1" }]);
    v["sticker_items"] = json!([{ "name": "wave" }]);
    v["poll"] = json!({ "question": { "text": "Ship it?" } });
    let text = message::text_of(&parse(v), &names());
    assert_eq!(text, "Build &lt;ok&gt;\n*done* &lt;@U1&gt;\n<https://ci.example/1|https://ci.example/1>\n[sticker] wave\n[poll] Ship it?");
    // A link preview next to text adds nothing.
    let mut v = base("see https://a.example");
    v["embeds"] = json!([{ "type": "link", "title": "A", "url": "https://a.example" }]);
    assert_eq!(message::text_of(&parse(v), &names()), "see <https://a.example|https://a.example>");
    // Files only: no text, the file is listed.
    let mut v = base("");
    v["attachments"] = json!([{ "id": "600000000000000001", "filename": "x.exe", "size": 3, "url": "https://cdn.discordapp.com/attachments/1/2/x.exe" }]);
    let m = parse(v);
    assert_eq!(message::text_of(&m, &names()), "");
    assert_eq!(message::to_fetched(&m, &names(), "https://cdn.discordapp.com/").files.len(), 1);
}

#[test]
fn ts_order_equals_snowflake_order_for_17_to_20_digits() {
    let ids: [u64; 6] = [
        41_771_983_423_143_937,        // 17 digits
        99_999_999_999_999_999,
        175_928_847_299_117_063,       // 18
        1_234_567_890_123_456_789,     // 19
        9_999_999_999_999_999_999,
        18_446_744_073_709_551_615,    // 20 (u64::MAX)
    ];
    let ts: Vec<String> = ids.iter().map(|i| snowflake_ts(*i)).collect();
    let mut by_string = ts.clone();
    by_string.sort();
    assert_eq!(by_string, ts, "string order");
    let mut by_key = ts.clone();
    by_key.sort_by_key(|t| ts_key(t));
    assert_eq!(by_key, ts, "ts_key order");
    // The seconds part is the snowflake's time: 175928847299117063 is 2016-04-30 11:18:25.796 UTC.
    assert_eq!(snowflake_secs(175_928_847_299_117_063), 1_462_015_105);
    assert_eq!(snowflake_ts(175_928_847_299_117_063), "1462015105.00175928847299117063");
}

#[test]
fn webhook_author_uses_posted_name_and_no_user_id() {
    let mut v = base("deployed");
    v["webhook_id"] = json!("700000000000000001");
    v["author"] = json!({ "id": "700000000000000001", "username": "CI\nbot", "avatar": "def", "bot": true });
    let m = parse(v);
    let f = message::to_fetched(&m, &names(), "https://cdn.discordapp.com/");
    assert_eq!(f.user_id, None);
    assert_eq!(f.bot_id.as_deref(), Some("700000000000000001"));
    assert_eq!(f.author_name.as_deref(), Some("CI bot"), "one line");
    assert_eq!(f.author_icon_url.as_deref(), Some("https://cdn.discordapp.com/avatars/700000000000000001/def.png"));
    assert!(m.user("https://cdn.discordapp.com/").is_none());
}

#[test]
fn author_name_prefers_global_name() {
    let m = parse(base("hi"));
    let u = m.user("https://cdn.discordapp.com/").unwrap();
    assert_eq!((u.display_name.as_deref(), u.real_name.as_deref()), (Some("Alice A"), Some("alice")));
    assert_eq!(u.avatar_url.as_deref(), Some("https://cdn.discordapp.com/avatars/400000000000000001/abc.png"));
    let mut v = base("hi");
    v["author"]["global_name"] = Value::Null;
    v["author"]["avatar"] = json!("../x");
    let u = parse(v).user("https://cdn.discordapp.com/").unwrap();
    assert_eq!(u.display_name.as_deref(), Some("alice"));
    assert_eq!(u.avatar_url, None, "an odd hash builds no URL");
    let f = message::to_fetched(&parse(base("hi")), &names(), "https://cdn.discordapp.com/");
    assert_eq!(f.user_id.as_deref(), Some("400000000000000001"));
}

#[test]
fn attachment_maps_to_remote_file_with_dc_id() {
    let mut v = base("files");
    v["edited_timestamp"] = json!("2026-12-01T10:00:05.123+00:00");
    v["attachments"] = json!([{
        "id": "600000000000000001", "filename": "Report Q4.PDF", "content_type": "application/pdf",
        "size": 2048, "url": "https://cdn.discordapp.com/attachments/1/2/Report.PDF?ex=1&is=2&hm=3", "width": null,
    }]);
    let f = message::to_fetched(&parse(v), &names(), "https://cdn.discordapp.com/");
    let file = &f.files[0];
    assert_eq!(file.slack_file_id, "dc600000000000000001");
    assert!(file.slack_file_id.bytes().all(|b| b.is_ascii_alphanumeric()), "a safe file id");
    assert_eq!((file.name.as_str(), file.filetype.as_deref(), file.size), ("Report Q4.PDF", Some("pdf"), 2048));
    assert_eq!(file.message_ts, f.ts);
    assert_eq!(file.permalink, None, "no \"open in Slack\" for a Discord file");
    assert_eq!(f.edited_ts.as_deref(), Some("1796119205.000000"));
}

#[test]
fn starter_stub_and_system_types_are_dropped() {
    for (kind, kept) in [(0, true), (19, true), (20, true), (23, true), (21, false), (18, false), (7, false), (6, false)] {
        let mut v = base("x");
        v["type"] = json!(kind);
        assert_eq!(parse(v).is_kept(), kept, "type {kind}");
    }
}

#[test]
fn parse_token_strips_bot_prefix_and_rejects_bad_shapes() {
    assert_eq!(parse_token("  Bot TEST.TEST.abc_-1  ").as_deref(), Some("TEST.TEST.abc_-1"));
    assert_eq!(parse_token("bot  TEST.TEST.x").as_deref(), Some("TEST.TEST.x"));
    assert_eq!(parse_token("BOT TEST.TEST.x").as_deref(), Some("TEST.TEST.x"));
    assert_eq!(parse_token("TEST.TEST.x").as_deref(), Some("TEST.TEST.x"));
    let long = format!("A.B.{}", "c".repeat(197));
    for bad in ["", "   ", "Bot ", "TEST.TEST x", "TEST.TESTx", "TESTTEST", "TEST.TÉST.x", "TEST.TEST.x\n1", "TEST.TEST.<x>", "Bearer TEST.TEST.x", long.as_str()] {
        assert_eq!(parse_token(bad), None, "{bad:?}");
    }
    assert_eq!(parse_token(&format!("A.B.{}", "c".repeat(196))).map(|t| t.len()), Some(200));
}

#[tokio::test]
async fn fake_store_failure_names_the_store() {
    let store = FakeToken::default();
    store.fail.store(true, Ordering::SeqCst);
    let e = store.get().await.unwrap_err();
    assert!(e.starts_with(crate::secrets::store_name()), "{e}");
    assert!(store.set("TEST.TEST.x").await.is_err());
    assert_eq!(store.stored(), None);
}
