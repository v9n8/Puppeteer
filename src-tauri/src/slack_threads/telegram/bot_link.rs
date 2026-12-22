//! Telegram message links, strictly: host exactly `t.me` / `telegram.me` (no port, no user
//! info), `/c/<chat>/<id>`, `/c/<chat>/<topic>/<id>`, `/<username>/<id>`, optional
//! `?thread=<topic>` / `?comment=<id>`. Numbers are digits without a leading zero, above 0 and
//! at most 2^53 − 1 (Telegram ids fit; the FE parser reads them as JS numbers). Anything else
//! is refused. `src/lib/telegramLink.ts` follows the same rules over `fixtures/link_vectors.json`.

use serde::Serialize;

/// Largest id accepted (`Number.MAX_SAFE_INTEGER`).
const MAX_ID: i64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TgLink {
    /// `t.me/c/<chat>`: the id a private group's links use (the thread key's peer).
    pub chat_id: Option<i64>,
    /// `t.me/<username>`: a public group.
    pub username: Option<String>,
    pub topic: Option<i64>,
    pub message: i64,
}

fn number(s: &str) -> Option<i64> {
    if s.is_empty() || s.len() > 16 || !s.bytes().all(|b| b.is_ascii_digit()) || s.starts_with('0') {
        return None;
    }
    s.parse::<i64>().ok().filter(|n| *n > 0 && *n <= MAX_ID)
}

fn is_username(s: &str) -> bool {
    let b = s.as_bytes();
    (4..=32).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

pub fn parse(input: &str) -> Option<TgLink> {
    let s = input.trim();
    let lower = s.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &s[8..]
    } else if lower.starts_with("http://") {
        &s[7..]
    } else if s.contains("://") {
        return None;
    } else {
        s
    };
    if rest.contains('#') {
        return None;
    }
    let host_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let host = rest[..host_end].to_ascii_lowercase();
    if host != "t.me" && host != "telegram.me" {
        return None;
    }
    let after = &rest[host_end..];
    let (path, query) = match after.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (after, None),
    };
    let path = path.strip_prefix('/')?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let segs: Vec<&str> = path.split('/').collect();
    if segs.iter().any(|x| x.is_empty()) {
        return None;
    }
    let mut link = match segs.as_slice() {
        ["c", chat, id] => TgLink { chat_id: Some(number(chat)?), username: None, topic: None, message: number(id)? },
        ["c", chat, topic, id] => {
            TgLink { chat_id: Some(number(chat)?), username: None, topic: Some(number(topic)?), message: number(id)? }
        }
        [name, id] if is_username(name) => {
            TgLink { chat_id: None, username: Some(name.to_string()), topic: None, message: number(id)? }
        }
        _ => return None,
    };
    if let Some(q) = query {
        let (mut thread, mut comment) = (None, None);
        for pair in q.split('&') {
            let (k, v) = pair.split_once('=')?;
            let slot = match k {
                "thread" => &mut thread,
                "comment" => &mut comment,
                _ => return None,
            };
            if slot.replace(number(v)?).is_some() {
                return None;
            }
        }
        if let Some(t) = thread {
            if link.topic.is_some_and(|x| x != t) {
                return None;
            }
            link.topic = Some(t);
        }
        if let Some(c) = comment {
            link.message = c;
        }
    }
    Some(link)
}
