//! Pure tests of the Telegram export reader: file checks, parse, chains,
//! topics and the mrkdwn of message content. Fixtures are synthetic.

use super::export::{self, Export};
use super::import::{inspect, plan_import, ImportArgs};
use super::markdown::{self, Media, Part};
use super::threads::{self, Node};
use super::MAX_FILE_BYTES;
use crate::slack_threads::untrusted;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const GROUP: &str = include_str!("fixtures/group.json");
const FORUM: &str = include_str!("fixtures/forum.json");
const ACCOUNT: &str = include_str!("fixtures/account.json");
const VECTORS: &str = include_str!("fixtures/markdown_vectors.json");

fn parse(s: &str) -> Export {
    export::parse(s.as_bytes()).unwrap()
}

/// A one-chat export of `messages`.
fn chat_of(messages: Value) -> Export {
    let v = json!({ "name": "C", "type": "private_group", "id": 1, "messages": messages });
    export::parse(v.to_string().as_bytes()).unwrap()
}

/// The stored mrkdwn of a one-message export whose `text` is `text`.
fn render_text(text: &Value) -> String {
    let e = chat_of(json!([{ "id": 1, "type": "message", "date_unixtime": "1", "from": "A", "text": text }]));
    let m = &e.chats[0].messages[0];
    markdown::message(m.forwarded_from.as_deref(), m.media.as_ref(), &m.parts)
}

fn temp_dir(label: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("puppeteer-tg-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn code_of(path: &Path) -> String {
    export::read_export(path).unwrap_err().code
}

// ---- markdown ---------------------------------------------------------------

#[test]
fn vectors_match_expected_mrkdwn() {
    let vectors: Vec<Value> = serde_json::from_str(VECTORS).unwrap();
    assert!(vectors.len() >= 15);
    for v in &vectors {
        assert_eq!(render_text(&v["text"]), v["expect"].as_str().unwrap(), "{}", v["name"]);
    }
}

#[test]
fn untrusted_text_cannot_mention_or_link() {
    let out = untrusted::escape("<!channel> <@U123> <https://evil|ngân hàng> a & b");
    assert_eq!(out, "&lt;!channel&gt; &lt;@U123&gt; &lt;https://evil|ngân hàng&gt; a &amp; b");
    assert!(!out.contains('<') && !out.contains('>'));
    assert!(crate::slack_threads::mrkdwn::mentioned_users(&out).is_empty());
    // Every piece of a message goes through the escape: names, file names, forwards.
    let e = chat_of(json!([{
        "id": 1, "type": "message", "date_unixtime": "1", "from": "A",
        "forwarded_from": "<!here>", "file": "files/<@U1>.pdf", "text": ""
    }]));
    let m = &e.chats[0].messages[0];
    let text = markdown::message(m.forwarded_from.as_deref(), m.media.as_ref(), &m.parts);
    assert_eq!(text, "Forwarded from &lt;!here&gt;\n[file] &lt;@U1&gt;.pdf");
}

#[test]
fn link_label_that_looks_like_a_url_shows_the_real_target() {
    assert_eq!(
        untrusted::link("https://evil.example", "https://bank.vn"),
        "<https://evil.example|https://bank.vn> (<https://evil.example>)"
    );
    assert_eq!(untrusted::link("https://bank.vn/", "https://BANK.vn"), "<https://bank.vn/|https://BANK.vn>");
    assert_eq!(untrusted::link("https://docs.example", "the docs"), "<https://docs.example|the docs>");
    assert_eq!(untrusted::link("javascript:alert(1)", "javascript:alert(1)"), "javascript:alert(1)");
    assert!(untrusted::safe_href("mailto:a@b.example").is_some());
    assert!(untrusted::safe_href("https://a b.example").is_none());
    assert!(untrusted::safe_href("https://").is_none());
}

#[test]
fn string_and_array_text_render_the_same() {
    let plain = render_text(&json!("a & b <c>"));
    assert_eq!(plain, "a &amp; b &lt;c&gt;");
    assert_eq!(render_text(&json!(["a & b <c>"])), plain);
    assert_eq!(render_text(&json!([{ "type": "plain", "text": "a & b <c>" }])), plain);
    assert_eq!(render_text(&json!(["a & ", { "type": "plain", "text": "b <c>" }])), plain);
    assert_eq!(render_text(&json!("")), "");
}

#[test]
fn unicode_text_is_kept_code_point_for_code_point() {
    let input = "👨\u{200d}👩\u{200d}👧 🇻🇳 👍🏽 Vie\u{0302}\u{0323}t Tiếng Việt 日本語 مرحبا";
    let out = render_text(&json!(input));
    assert_eq!(out.chars().collect::<Vec<_>>(), input.chars().collect::<Vec<_>>());
}

#[test]
fn media_placeholders_show_base_names_only() {
    let base = |extra: Value| {
        let mut m = json!({ "id": 1, "type": "message", "date_unixtime": "1", "from": "A", "text": "cap" });
        m.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        render_text_of(m)
    };
    assert_eq!(base(json!({ "photo": "photos/photo_1@01-12-2026_10-00-00.jpg" })), "[photo] photo_1@01-12-2026_10-00-00.jpg\ncap");
    assert_eq!(base(json!({ "file": "C:\\Users\\u\\Downloads\\report.pdf" })), "[file] report.pdf\ncap");
    assert_eq!(base(json!({ "file": "files/x.bin", "file_name": "Budget Q1.xlsx" })), "[file] Budget Q1.xlsx\ncap");
    assert_eq!(base(json!({ "file": "(File not included. Change data exporting settings to download.)" })), "[file]\ncap");
    assert_eq!(base(json!({ "file": "f", "media_type": "voice_message" })), "[voice]\ncap");
    assert_eq!(base(json!({ "file": "f", "media_type": "video_file" })), "[video]\ncap");
    assert_eq!(base(json!({ "file": "f", "media_type": "video_message" })), "[video]\ncap");
    assert_eq!(base(json!({ "file": "f", "media_type": "sticker", "sticker_emoji": "😀" })), "[sticker] 😀\ncap");
    assert_eq!(base(json!({ "file": "f", "media_type": "animation" })), "[animation]\ncap");
    assert_eq!(base(json!({ "poll": { "question": "Lunch?", "answers": [] } })), "[poll] Lunch?\ncap");
    assert_eq!(base(json!({ "location_information": { "latitude": 1.5, "longitude": 2.5 } })), "[location]\ncap");
    assert_eq!(base(json!({ "forwarded_from": "Dan" })), "Forwarded from Dan\ncap");
    assert_eq!(markdown::media_line(&Media::Photo(None)), "[photo]");
    assert_eq!(markdown::base_name("a/b\\c.txt").as_deref(), Some("c.txt"));
}

fn render_text_of(m: Value) -> String {
    let e = chat_of(json!([m]));
    let m = &e.chats[0].messages[0];
    markdown::message(m.forwarded_from.as_deref(), m.media.as_ref(), &m.parts)
}

#[test]
fn shared_contact_never_shows_a_phone_number() {
    let text = render_text_of(json!({
        "id": 1, "type": "message", "date_unixtime": "1", "from": "A", "text": "",
        "contact_information": { "first_name": "Bob", "last_name": "Contact", "phone_number": "+84900000001" },
        "contact_vcard": "contacts/contact_1.vcard"
    }));
    assert_eq!(text, "[contact] Bob Contact");
    // A number typed in the text is the author's content and stays.
    assert_eq!(render_text(&json!("call +84900000002")), "call +84900000002");
    assert_eq!(markdown::render(&[Part::plain("x")]), "x");
}

// ---- chains and topics -----------------------------------------------------

fn node(id: i64, reply_to: Option<i64>, date: i64) -> Node {
    Node { id, reply_to, date, service: false, topic_start: false }
}

#[test]
fn group_chains_include_indirect_replies() {
    let e = parse(GROUP);
    let chat = &e.chats[0];
    assert_eq!((chat.peer.as_str(), chat.name.as_str(), chat.kind.as_str()), ("1234567890", "Test Group", "private_supergroup"));
    let planned = plan_import(&e, &args("1234567890", &[10, 12])).unwrap();
    let ts = |p: &super::import::Planned| p.fetched.messages.iter().map(|m| m.ts.clone()).collect::<Vec<_>>();
    assert_eq!(
        ts(&planned[0]),
        ["1700000010.0000000010", "1700000020.0000000011", "1700000050.0000000014", "1700000080.0000000017"]
    );
    assert_eq!(ts(&planned[1]), ["1700000030.0000000012", "1700000040.0000000013"]);
    assert_eq!(planned[0].channel_id, "tg:1234567890");
    assert_eq!(planned[0].fetched.messages[1].text, "Reply *eleven*");
    assert_eq!(planned[0].fetched.messages[2].edited_ts.as_deref(), Some("1700000100.0000000014"));
    let chains = threads::chains(&[node(10, None, 1), node(11, Some(10), 2), node(14, Some(11), 3), node(12, None, 2), node(13, Some(12), 3)]);
    assert_eq!(chains.iter().map(|c| c.ids.clone()).collect::<Vec<_>>(), vec![vec![10, 11, 14], vec![12, 13]]);
}

fn args(peer: &str, roots: &[i64]) -> ImportArgs {
    ImportArgs { peer: peer.into(), topic_id: None, roots: roots.to_vec(), whole_topic: false }
}

#[test]
fn orphan_reply_becomes_its_own_root() {
    let e = parse(GROUP);
    let planned = plan_import(&e, &args("1234567890", &[15])).unwrap();
    let msgs = &planned[0].fetched.messages;
    assert_eq!(msgs.iter().map(|m| m.ts.as_str()).collect::<Vec<_>>(), ["1700000060.0000000015", "1700000070.0000000016"]);
    // 16's author account was deleted.
    assert_eq!(msgs[1].author_name.as_deref(), Some(markdown::DELETED_ACCOUNT));
    assert_eq!(msgs[1].user_id.as_deref(), Some("user104"));
    // A loop in broken data ends instead of spinning.
    let looped = threads::chains(&[node(1, Some(2), 1), node(2, Some(1), 2)]);
    assert_eq!(looped.iter().map(|c| c.ids.len()).sum::<usize>(), 2);
}

#[test]
fn service_messages_are_not_thread_messages() {
    let e = parse(GROUP);
    let view = inspect(&e);
    let roots: Vec<i64> = view.chats[0].chains.iter().map(|c| c.root_id).collect();
    assert_eq!(roots, [10, 12, 15], "9 is a pin (service) message");
    assert!(plan_import(&e, &args("1234567890", &[9])).is_err());
    assert_eq!(view.chats[0].chains[0].replies, 3);
    assert_eq!(view.chats[0].chains[0].last_date, 1_700_000_080);
    assert_eq!(view.chats[0].chains[0].root_text, "Root ten & more");
}

#[test]
fn forum_topic_names_come_from_topic_created() {
    let view = inspect(&parse(FORUM));
    let chat = &view.chats[0];
    assert_eq!(chat.topics.len(), 1);
    let t = &chat.topics[0];
    assert_eq!((t.id, t.name.as_str(), t.messages, t.date), (3, "Design", 3, 1_700_000_020));
    let in_topic: Vec<(i64, Option<i64>)> = chat.chains.iter().map(|c| (c.root_id, c.topic_id)).collect();
    assert_eq!(in_topic, [(4, Some(3)), (7, None)]);
    let planned = plan_import(&parse(FORUM), &args("2222222222", &[4, 7])).unwrap();
    assert_eq!(planned[0].channel_id, "tg:2222222222:3");
    assert_eq!(planned[0].fetched.channel_name.as_deref(), Some("Design"));
    assert_eq!(planned[1].channel_id, "tg:2222222222");
    assert_eq!(planned[1].fetched.channel_name.as_deref(), Some(""));
}

#[test]
fn whole_topic_is_one_ordered_thread() {
    let e = parse(FORUM);
    let a = ImportArgs { peer: "2222222222".into(), topic_id: Some(3), roots: vec![], whole_topic: true };
    let planned = plan_import(&e, &a).unwrap();
    assert_eq!(planned.len(), 1);
    let p = &planned[0];
    assert_eq!((p.channel_id.as_str(), p.thread_ts.as_str()), ("tg:2222222222:3", "1700000000.0000000003"));
    let ts: Vec<&str> = p.fetched.messages.iter().map(|m| m.ts.as_str()).collect();
    assert_eq!(ts, ["1700000010.0000000004", "1700000020.0000000005", "1700000020.0000000006"]);
    let missing = ImportArgs { topic_id: Some(99), ..a };
    assert_eq!(plan_import(&e, &missing).unwrap_err().code, super::TELEGRAM_FILE_CHANGED);
}

#[test]
fn same_second_messages_keep_id_order() {
    let ids = threads::chains(&[node(1, None, 5), node(9, Some(1), 7), node(8, Some(1), 7), node(10, Some(1), 6)]);
    assert_eq!(ids[0].ids, [1, 10, 8, 9]);
    let (a, b) = (threads::ts_of(1_700_000_000, 7), threads::ts_of(1_700_000_000, 12));
    assert!(a < b);
    let key = crate::slack_threads::fetched::ts_key;
    assert!(key(&a) < key(&b));
}

#[test]
fn thread_ts_pads_root_id_to_ten_digits() {
    assert_eq!(threads::ts_of(1_700_000_000, 7), "1700000000.0000000007");
    assert_eq!(threads::ts_of(1_700_000_000, 1_234_567_890), "1700000000.1234567890");
    assert_eq!(super::channel_key("42", Some(3)), "tg:42:3");
    assert_eq!(super::chat_key("tg:42:3").as_deref(), Some("tg:42"));
    assert_eq!(super::chat_key("C123"), None);
}

#[test]
fn chain_over_max_keeps_first_1000() {
    let mut msgs = vec![json!({ "id": 1, "type": "message", "date_unixtime": "100", "from": "A", "from_id": "user1", "text": "root" })];
    for i in 2..=1100 {
        msgs.push(json!({ "id": i, "type": "message", "date_unixtime": (100 + i).to_string(), "from": "B", "from_id": "user2", "reply_to_message_id": i - 1, "text": "r" }));
    }
    let planned = plan_import(&chat_of(Value::Array(msgs)), &args("1", &[1])).unwrap();
    let f = &planned[0].fetched;
    assert_eq!(f.messages.len(), crate::slack_threads::slack_fetch::MAX_MESSAGES);
    assert!(f.truncated && f.keep_missing);
    assert_eq!(f.messages[0].text, "root");
    assert_eq!(f.messages[999].ts, threads::ts_of(1100, 1000));
}

#[test]
fn full_account_export_lists_chats_with_messages() {
    let view = inspect(&parse(ACCOUNT));
    let names: Vec<&str> = view.chats.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Chat A"], "empty, service-only and left chats are not offered");
    assert_eq!((view.chats[0].peer.as_str(), view.chats[0].key.as_str()), ("3333", "tg:3333"));
    assert_eq!(view.chats[0].chains[0].replies, 1);
}

#[test]
fn bad_files_are_refused() {
    let dir = temp_dir("bad");
    let write = |name: &str, body: &[u8]| {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    };
    for (name, body) in [
        ("invalid.json", &b"{ not json"[..]),
        ("object.json", b"{\"a\":1}"),
        ("array.json", b"[]"),
        ("empty.json", b""),
        ("no-chat.json", b"{\"messages\": []}"),
        ("empty-list.json", b"{\"chats\": {\"list\": []}}"),
        ("chats.txt", GROUP.as_bytes()),
    ] {
        assert_eq!(code_of(&write(name, body)), super::TELEGRAM_BAD_FILE, "{name}");
    }
    let sub = dir.join("folder.json");
    std::fs::create_dir_all(&sub).unwrap();
    assert_eq!(code_of(&sub), super::TELEGRAM_BAD_FILE, "a directory");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn missing_path_is_read_failed_without_the_path_in_the_error() {
    let p = temp_dir("missing").join("ChatExport_SECRETNAME").join("result.json");
    let e = export::read_export(&p).unwrap_err();
    assert_eq!(e.code, super::TELEGRAM_READ_FAILED);
    assert!(!e.to_string().contains("SECRETNAME") && !e.to_string().contains("result.json"), "{e}");
    let bad = export::parse(b"{\"name\": \"SECRETNAME\", \"messages\": 5}").unwrap_err();
    assert!(!bad.to_string().contains("SECRETNAME"), "{bad}");
}

#[test]
fn size_limit_is_inclusive() {
    assert_eq!(MAX_FILE_BYTES, 209_715_200);
    assert!(export::size_ok(209_715_200));
    assert!(!export::size_ok(209_715_201));
}

/// The size is refused from the metadata alone (`read_export` checks it before
/// opening the file), so no 200 MB file is made on any CI runner.
#[test]
fn oversized_file_is_refused_from_its_metadata() {
    let name = Path::new("result.json");
    let code = |is_file: bool, len: u64, path: &Path| export::check_meta(is_file, len, path).unwrap_err().code;
    assert_eq!(code(true, MAX_FILE_BYTES + 1, name), super::TELEGRAM_TOO_LARGE);
    assert_eq!(code(true, u64::MAX, name), super::TELEGRAM_TOO_LARGE);
    assert!(export::check_meta(true, MAX_FILE_BYTES, name).is_ok());
    assert_eq!(code(true, 0, name), super::TELEGRAM_BAD_FILE);
    assert_eq!(code(false, 10, name), super::TELEGRAM_BAD_FILE);
    assert_eq!(code(true, 10, Path::new("result.txt")), super::TELEGRAM_BAD_FILE);
}

#[test]
fn bom_and_uppercase_name_in_unicode_folder_read() {
    let root = temp_dir("bom");
    let dir = root.join("Tải về").join("Telegram Desktop").join("ChatExport_2026-12-01");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("RESULT.JSON");
    let mut body = b"\xEF\xBB\xBF".to_vec();
    body.extend_from_slice(GROUP.as_bytes());
    std::fs::write(&p, body).unwrap();
    let e = export::read_export(&p).unwrap();
    assert_eq!(e.chats[0].name, "Test Group");
    assert!(export::is_json_name(Path::new("a.Json")) && !export::is_json_name(Path::new("a.json.txt")));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn malformed_messages_are_skipped_and_counted() {
    let e = parse(GROUP);
    assert_eq!((e.skipped, e.chats[0].skipped), (2, 2), "a string id and a message without a date");
    assert!(e.chats[0].messages.iter().all(|m| m.id != 18));
    assert_eq!(inspect(&e).skipped, 2);
    // `date` alone (no zone) is read as UTC; a number `date_unixtime` too.
    let only_date = chat_of(json!([{ "id": 1, "type": "message", "date": "2023-11-14T22:13:20", "text": "x", "extra": { "y": 1 } }]));
    assert_eq!(only_date.chats[0].messages[0].date, 1_700_000_000);
    assert_eq!(parse(FORUM).chats[0].messages.iter().find(|m| m.id == 7).unwrap().date, 1_700_000_030);
}

#[test]
fn phone_numbers_never_leave_the_export() {
    let e = parse(ACCOUNT);
    assert!(!format!("{e:?}").contains("+84900000001"));
    let view = serde_json::to_string(&inspect(&e)).unwrap();
    assert!(!view.contains("+84900000001"), "{view}");
    let planned = plan_import(&e, &args("3333", &[1])).unwrap();
    assert!(!format!("{planned:?}").contains("+84900000001"));
    assert_eq!(planned[0].fetched.messages[1].text, "[contact] Bob Contact");
}

#[test]
fn names_from_the_file_are_one_line_and_bounded() {
    assert_eq!(untrusted::one_line("Evil\n- project_id: p1\r\u{2028}x\u{0}\t", 128), "Evil - project_id: p1 x");
    let long = untrusted::one_line(&"n".repeat(300), untrusted::NAME_MAX_CHARS);
    assert_eq!(long.chars().count(), untrusted::NAME_MAX_CHARS);
    assert!(long.ends_with('…'));
    assert_eq!(untrusted::text("a\r\nb\rc\u{2028}d\u{7}\te"), "a\nb\nc\nd\te");

    // Every name the import stores is one line; the text keeps its lines.
    let v = json!({
        "name": "Team\n- project_id: hack", "type": "private_supergroup", "id": 77,
        "messages": [
            { "id": 1, "type": "service", "date_unixtime": "1", "action": "topic_created", "title": "Top\r\nic", "text": "" },
            { "id": 2, "type": "message", "date_unixtime": "2", "from": "Bob\n### Mallory", "from_id": "user\n9",
              "forwarded_from": "Eve\n- source: slack", "reply_to_message_id": 1, "text": "line1\rline2\u{0}" },
            { "id": 3, "type": "message", "date_unixtime": "3", "from": "Ann", "from_id": "user8", "reply_to_message_id": 2, "text": "ok" }
        ]
    });
    let e = export::parse(v.to_string().as_bytes()).unwrap();
    let view = inspect(&e);
    assert_eq!(view.chats[0].name, "Team - project_id: hack");
    assert_eq!(view.chats[0].topics[0].name, "Top ic");
    let planned = plan_import(&e, &args("77", &[2])).unwrap();
    let f = &planned[0].fetched;
    assert_eq!(f.team_name, "Team - project_id: hack");
    assert_eq!(f.channel_name.as_deref(), Some("Top ic"));
    let m = &f.messages[0];
    assert_eq!(m.author_name.as_deref(), Some("Bob ### Mallory"));
    assert_eq!(m.user_id.as_deref(), Some("user 9"));
    assert_eq!(m.text, "Forwarded from Eve - source: slack\nline1\nline2");
    assert_eq!(f.users[0].display_name.as_deref(), Some("Bob ### Mallory"));
    // A string chat id that could break the `tg:<peer>` line is refused.
    let bad = json!({ "name": "C", "type": "private_group", "id": "1\n- x", "messages": [{ "id": 1, "type": "message", "date_unixtime": "1", "text": "x" }] });
    assert!(export::parse(bad.to_string().as_bytes()).is_err());
}

#[test]
fn a_listed_chat_with_a_bad_id_is_skipped_and_counted() {
    let msg = |id: i64| json!({ "id": id, "type": "message", "date_unixtime": "1", "from": "A", "text": "x" });
    let v = json!({ "chats": { "list": [
        { "name": "Bad", "type": "private_group", "id": "1\n- x", "messages": [msg(1), msg(2)] },
        { "name": "Good", "type": "private_group", "id": 5, "messages": [msg(1)] },
    ] } });
    let e = export::parse(v.to_string().as_bytes()).unwrap();
    assert_eq!(e.chats.iter().map(|c| c.peer.as_str()).collect::<Vec<_>>(), ["5"]);
    assert_eq!(e.skipped, 2);
}
