use super::*;
use std::io::Write;

fn temp_log(name: &str, content: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "puppeteer_logpage_{}_{}_{}.log",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut f = fs::File::create(&p).unwrap();
    f.write_all(content.as_bytes()).unwrap();
    p
}

#[test]
fn preamble_finds_the_system_line_past_leading_noise() {
    let p = temp_log(
        "pre",
        "[stderr] starting\n[log:info] warming up\n{\"type\":\"system\",\"model\":\"claude-x\"}\n{\"type\":\"assistant\"}\n",
    );
    let pre = read_preamble(&p).unwrap();
    assert!(pre.contains("\"type\":\"system\""));
    let _ = fs::remove_file(&p);
}

#[test]
fn preamble_falls_back_to_the_first_json_record() {
    let p = temp_log("pre2", "[stderr] noise\n{\"type\":\"assistant\"}\n");
    assert_eq!(read_preamble(&p).unwrap(), "{\"type\":\"assistant\"}");
    let _ = fs::remove_file(&p);
}

fn user_line(text: &str) -> String {
    format!("{}\n", serde_json::json!({ "type": "user", "message": { "content": text } }))
}

fn assistant_line(text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } })
    )
}

/// A long session whose only "needle" sits in turn 3, plus records the
/// search must skip: tool output, thinking, a non-JSON line.
fn sample_session() -> (String, u64) {
    let mut log = String::from("{\"type\":\"system\",\"subtype\":\"init\"}\n[stderr] needle\n");
    let mut needle_at = 0;
    for i in 0..500 {
        if i == 2 {
            needle_at = log.len() as u64;
            log.push_str(&user_line("Turn 3 asks about the Needle in the haystack"));
        } else {
            log.push_str(&user_line(&format!("turn {}", i + 1)));
        }
        log.push_str(&format!(
            "{}\n",
            serde_json::json!({ "type": "assistant", "message": { "content": [
                { "type": "thinking", "thinking": "needle" },
                { "type": "tool_use", "id": "t", "name": "Read", "input": { "file_path": "needle.rs" } },
            ] } })
        ));
        log.push_str(&format!(
            "{}\n",
            serde_json::json!({ "type": "user", "message": { "content": [
                { "type": "tool_result", "tool_use_id": "t", "content": "needle" },
            ] } })
        ));
        log.push_str(&assistant_line(&format!("reply {}", i + 1)));
    }
    (log, needle_at)
}

#[test]
fn search_finds_a_turn_far_outside_the_tail_window() {
    let (log, needle_at) = sample_session();
    let p = temp_log("search", &log);
    let found = search_log_file(&p, "needle", false, 100).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert!(!found.truncated);
    assert_eq!(found.hits[0].offset, needle_at);
    // The offset is a record boundary a forward read can start from.
    let (recs, _) = read_records_forward(&p, needle_at, 1, 1 << 20).unwrap();
    assert!(recs[0].contains("Needle in the haystack"));
    assert_eq!(found.hits[0].snippet, "Turn 3 asks about the Needle in the haystack");
    let _ = fs::remove_file(&p);
}

#[test]
fn search_with_no_match_or_empty_query_returns_nothing() {
    let (log, _) = sample_session();
    let p = temp_log("search_none", &log);
    assert_eq!(
        search_log_file(&p, "absent", false, 100).unwrap(),
        RunLogSearch { hits: Vec::new(), truncated: false }
    );
    assert!(search_log_file(&p, "", false, 100).unwrap().hits.is_empty());
    let _ = fs::remove_file(&p);
}

#[test]
fn search_follows_case_sensitivity() {
    let (log, _) = sample_session();
    let p = temp_log("search_case", &log);
    assert_eq!(search_log_file(&p, "NEEDLE", false, 100).unwrap().hits.len(), 1);
    assert!(search_log_file(&p, "NEEDLE", true, 100).unwrap().hits.is_empty());
    assert!(search_log_file(&p, "needle", true, 100).unwrap().hits.is_empty());
    assert_eq!(search_log_file(&p, "Needle", true, 100).unwrap().hits.len(), 1);
    let _ = fs::remove_file(&p);
}

#[test]
fn search_stops_at_the_hit_limit() {
    let (log, _) = sample_session();
    let p = temp_log("search_limit", &log);
    // "reply" is in all 500 assistant replies.
    let all = search_log_file(&p, "reply", false, 500).unwrap();
    assert_eq!(all.hits.len(), 500);
    assert!(!all.truncated);
    let some = search_log_file(&p, "reply", false, 3).unwrap();
    assert_eq!(some.hits.len(), 3);
    assert!(some.truncated);
    assert_eq!(some.hits[0].snippet, "reply 1");
    let _ = fs::remove_file(&p);
}

#[test]
fn search_keeps_one_hit_per_record() {
    let p = temp_log("search_once", &user_line("abc abc abc"));
    let found = search_log_file(&p, "abc", false, 10).unwrap();
    assert_eq!(found.hits, vec![RunLogHit { offset: 0, snippet: "abc abc abc".into() }]);
    let _ = fs::remove_file(&p);
}

#[test]
fn search_skips_what_the_transcript_hides() {
    let meta = |flag: &str, content: serde_json::Value| {
        let mut v = serde_json::json!({ "type": "user", "message": { "content": content } });
        v[flag] = serde_json::Value::Bool(true);
        format!("{v}\n")
    };
    let skill = meta("isMeta", "Base directory for this skill: /s/needle".into());
    let synthetic = meta("isSynthetic", serde_json::json!([{ "type": "text", "text": "needle body" }]));
    let caveat = meta(
        "isMeta",
        "<local-command-caveat>Caveat: needle, DO NOT respond.</local-command-caveat>".into(),
    );
    let command = user_line(
        "<command-name>/compact</command-name>\n<command-message>compact needle</command-message>\n\
             <command-args>keep the needle</command-args>",
    );
    let typed = user_line("the real needle");
    let log = [skill, synthetic, caveat, command, typed].concat();
    let p = temp_log("search_hidden", &log);
    let found = search_log_file(&p, "needle", false, 10).unwrap();
    let snippets: Vec<_> = found.hits.iter().map(|h| h.snippet.as_str()).collect();
    // A slash command shows as its name and args, never its tags.
    assert_eq!(snippets, vec!["/compact keep the needle", "the real needle"]);
    assert!(search_log_file(&p, "command", false, 10).unwrap().hits.is_empty());
    assert!(search_log_file(&p, "caveat", false, 10).unwrap().hits.is_empty());
    let _ = fs::remove_file(&p);
}

#[test]
fn case_insensitive_match_keeps_original_byte_range() {
    // `İ` lowercases to two chars, so a lowercased copy would shift every
    // later byte offset.
    let hay = "İİ Đường đi";
    let (s, e) = find_match(hay, "đường", false).unwrap();
    assert_eq!(&hay[s..e], "Đường");
    assert_eq!(find_match(hay, "i\u{307}", false), Some((0, "İ".len())));
    assert_eq!(find_match(hay, "x", false), None);
}

#[test]
fn snippet_cuts_long_text_on_char_boundaries() {
    let text = format!("{}\nđích\n{}", "ă".repeat(100), "ơ".repeat(100));
    let (s, e) = find_match(&text, "đích", true).unwrap();
    let snip = match_snippet(&text, s, e);
    assert_eq!(snip, format!("…{} đích {}…", "ă".repeat(59), "ơ".repeat(59)));
}
