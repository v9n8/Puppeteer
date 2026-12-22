//! Discord markdown → the Slack mrkdwn the job stores. Everything is someone else's text: every
//! literal run is escaped (`untrusted::escape`), so no Slack mention, broadcast, link or command
//! token can come out of it; the only `<…>` produced are links to `http` / `https` targets,
//! built by `untrusted::link` (a label that looks like another address shows the real one).
//! Pure.
//!
//! Blocks: code blocks (body literal), `> ` / `>>> ` quotes, `#` / `##` / `###` / `-#` markers
//! dropped, list markers kept as typed. Inline: `***x***` → `*_x_*`, `**x**` → `*x*`,
//! `*x*` / `_x_` → `_x_`, `~~x~~` → `~x~`; underline `__x__` and spoiler `||x||` keep their text
//! (mrkdwn has neither); `` `x` ``; masked links, `<url>`, bare URLs; `<@id>` / `<@!id>` /
//! `<@&id>` / `<#id>` → names (`@<id>` / `#<id>` when unknown); `<:n:id>` → `:n:`;
//! `<t:unix[:s]>` → UTC date-time; `</cmd:id>` → `/cmd`; `\*` escapes honoured.

use crate::slack_threads::untrusted::{escape, link, one_line, text as clean_text, NAME_MAX_CHARS};
use std::collections::HashMap;

/// Names the mentions of a thread resolve to.
#[derive(Debug, Clone, Default)]
pub struct Names {
    pub users: HashMap<u64, String>,
    pub roles: HashMap<u64, String>,
    pub channels: HashMap<u64, String>,
}

pub fn to_mrkdwn(src: &str, names: &Names) -> String {
    let src = clean_text(src);
    let parts: Vec<&str> = src.split("```").collect();
    let n = parts.len();
    let mut out = String::new();
    let mut quote_all = false;
    for (i, part) in parts.iter().enumerate() {
        // Odd parts sit between two fences; an unclosed last fence is plain text.
        let closed = i % 2 == 1 && (n % 2 == 1 || i + 1 < n);
        if closed {
            out.push_str(&code_block(part));
        } else if i % 2 == 1 {
            out.push_str(&escape("```"));
            out.push_str(&lines(part, names, false, &mut quote_all));
        } else {
            out.push_str(&lines(part, names, i == 0, &mut quote_all));
        }
    }
    out.trim_matches('\n').to_string()
}

fn code_block(body: &str) -> String {
    // "```rust\ncode```": a first line that is one word names the language.
    let body = match body.split_once('\n') {
        Some((first, rest))
            if !first.is_empty()
                && first.len() <= 20
                && first.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'#' | b'.' | b'-')) =>
        {
            rest
        }
        _ => body,
    };
    let body = body.trim_matches('\n');
    if body.is_empty() {
        return String::new();
    }
    format!("```{}```", escape(body))
}

/// A run of text between code blocks; `at_line_start`: its first line starts a line.
fn lines(part: &str, names: &Names, at_line_start: bool, quote_all: &mut bool) -> String {
    let mut out = Vec::new();
    for (j, line) in part.split('\n').enumerate() {
        if j == 0 && !at_line_start {
            out.push(inline(line, names));
            continue;
        }
        let mut rest = line;
        let mut quoted = *quote_all;
        if !quoted {
            if let Some(r) = rest.strip_prefix(">>> ") {
                *quote_all = true;
                quoted = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("> ") {
                quoted = true;
                rest = r;
            }
        }
        for marker in ["### ", "## ", "# ", "-# "] {
            if let Some(r) = rest.strip_prefix(marker) {
                rest = r;
                break;
            }
        }
        let body = inline(rest, names);
        out.push(if quoted { format!("&gt; {body}") } else { body });
    }
    out.join("\n")
}

/// One line of inline markdown.
pub fn inline(s: &str, names: &Names) -> String {
    let mut out = String::new();
    let mut lit = String::new();
    let mut i = 0;
    while i < s.len() {
        let prev = s[..i].chars().next_back();
        if let Some((rendered, used)) = token(&s[i..], prev, names) {
            out.push_str(&escape(&lit));
            lit.clear();
            out.push_str(&rendered);
            i += used;
            continue;
        }
        let c = s[i..].chars().next().unwrap_or(' ');
        lit.push(c);
        i += c.len_utf8();
    }
    out.push_str(&escape(&lit));
    out
}

/// What starts `rest`, rendered, and how many bytes it used; `None`: a literal character.
fn token(rest: &str, prev: Option<char>, names: &Names) -> Option<(String, usize)> {
    let first = rest.chars().next()?;
    match first {
        '\\' => {
            let c = rest[1..].chars().next().filter(|c| c.is_ascii_punctuation())?;
            Some((escape(&c.to_string()), 1 + c.len_utf8()))
        }
        '`' => code_span(rest),
        '<' => angle(rest, names),
        '[' => masked_link(rest),
        'h' | 'H' => bare_url(rest, prev),
        '*' | '_' | '~' | '|' => emphasis(rest, prev, names),
        _ => None,
    }
}

fn code_span(rest: &str) -> Option<(String, usize)> {
    let run = rest.bytes().take_while(|b| *b == b'`').count();
    if run > 2 {
        // Not a span (a fence inside a line): keep the run as text.
        return Some((escape(&rest[..run]), run));
    }
    let fence = &rest[..run];
    let close = rest[run..].find(fence)? + run;
    let body = &rest[run..close];
    if body.trim().is_empty() || rest[close + run..].starts_with('`') {
        return None;
    }
    // A backtick inside would close the mrkdwn span early: such code stays plain, exact text.
    let shown = if body.contains('`') { escape(body) } else { format!("`{}`", escape(body)) };
    Some((shown, close + run))
}

fn digits(s: &str) -> Option<u64> {
    (!s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

fn name(s: &str) -> String {
    escape(&one_line(s, NAME_MAX_CHARS))
}

fn is_http(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    (l.starts_with("https://") || l.starts_with("http://")) && url.len() > 8
}

/// `<@id>`, `<@!id>`, `<@&id>`, `<#id>`, `<:n:id>`, `<a:n:id>`, `<t:unix[:s]>`, `</cmd:id>`, `<url>`.
fn angle(rest: &str, names: &Names) -> Option<(String, usize)> {
    let end = rest.find('>')?;
    let inner = &rest[1..end];
    let used = end + 1;
    if inner.contains(['<', '\n']) {
        return None;
    }
    let shown = if let Some(id) = inner.strip_prefix("@&").and_then(digits) {
        let role = names.roles.get(&id).map(|n| n.trim_start_matches('@').to_string());
        format!("@{}", role.map(|r| name(&r)).unwrap_or_else(|| id.to_string()))
    } else if let Some(id) = inner.strip_prefix("@!").or_else(|| inner.strip_prefix('@')).and_then(digits) {
        format!("@{}", names.users.get(&id).map(|n| name(n)).unwrap_or_else(|| id.to_string()))
    } else if let Some(id) = inner.strip_prefix('#').and_then(digits) {
        format!("#{}", names.channels.get(&id).map(|n| name(n)).unwrap_or_else(|| id.to_string()))
    } else if let Some(t) = inner.strip_prefix("t:") {
        let (secs, style) = t.split_once(':').unwrap_or((t, ""));
        if style.len() > 1 {
            return None;
        }
        let secs: i64 = secs.parse().ok().filter(|_| !secs.is_empty() && secs.bytes().all(|b| b.is_ascii_digit() || b == b'-'))?;
        chrono::DateTime::from_timestamp(secs, 0)?.format("%Y-%m-%d %H:%M UTC").to_string()
    } else if let Some(cmd) = inner.strip_prefix('/') {
        let (cmd, id) = cmd.rsplit_once(':')?;
        digits(id)?;
        if cmd.is_empty() {
            return None;
        }
        format!("/{}", escape(cmd))
    } else if let Some(emoji) = inner.strip_prefix("a:").or_else(|| inner.strip_prefix(':')) {
        let (n, id) = emoji.rsplit_once(':')?;
        digits(id)?;
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        format!(":{n}:")
    } else if is_http(inner) && !inner.contains(|c: char| c.is_whitespace() || c == '|') {
        link(inner, inner)
    } else {
        return None;
    };
    Some((shown, used))
}

/// `[label](url)`: a web target is a link (the real target shown when the label looks like
/// another address); any other target stays text.
fn masked_link(rest: &str) -> Option<(String, usize)> {
    let mid = rest.find("](")?;
    let label = &rest[1..mid];
    if label.is_empty() || label.contains(['[', ']']) {
        return None;
    }
    let close = rest[mid + 2..].find(')')? + mid + 2;
    let href = rest[mid + 2..close].trim();
    let href = href.strip_prefix('<').and_then(|h| h.strip_suffix('>')).unwrap_or(href);
    if href.is_empty() || href.contains(char::is_whitespace) {
        return None;
    }
    let shown = if is_http(href) {
        link(href, label)
    } else {
        format!("{} ({})", escape(label), escape(href))
    };
    Some((shown, close + 1))
}

/// `https://…` written as text, after a space, the line start or an opening bracket.
fn bare_url(rest: &str, prev: Option<char>) -> Option<(String, usize)> {
    if prev.is_some_and(|c| !(c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\''))) || !is_http(rest) {
        return None;
    }
    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '|' | '"')).unwrap_or(rest.len());
    let mut url = &rest[..end];
    loop {
        let trimmed = url.trim_end_matches(['.', ',', ':', ';', '!', '?', '\'']);
        let trimmed = match trimmed.strip_suffix(')') {
            Some(t) if !t.contains('(') => t,
            _ => trimmed,
        };
        if trimmed.len() == url.len() {
            break;
        }
        url = trimmed;
    }
    if !is_http(url) || url.find("://").is_some_and(|i| url.len() <= i + 3) {
        return None;
    }
    Some((link(url, url), url.len()))
}

/// `mark` around `inner` (already rendered).
fn wrap(inner: &str, mark: &str) -> String {
    format!("{mark}{inner}{mark}")
}

/// The content of `rest` between `fence` and its next copy: not blank, no space and no fence
/// character at either end (`** x **` and `****` stay text).
fn closed_by<'a>(rest: &'a str, fence: &str, word_edge: bool) -> Option<(&'a str, usize)> {
    let body = &rest[fence.len()..];
    let mark = fence.chars().next()?;
    let mut from = 0;
    while let Some(k) = body[from..].find(fence) {
        let at = from + k;
        let inner = &body[..at];
        let after = body[at + fence.len()..].chars().next();
        let edges_ok = !inner.is_empty()
            && !inner.starts_with(|c: char| c.is_whitespace() || c == mark)
            && !inner.ends_with(|c: char| c.is_whitespace() || c == mark);
        let word_ok = !word_edge || !after.is_some_and(char::is_alphanumeric);
        if edges_ok && word_ok {
            return Some((inner, fence.len() * 2 + at));
        }
        from = at + fence.len();
    }
    None
}

fn emphasis(rest: &str, prev: Option<char>, names: &Names) -> Option<(String, usize)> {
    const RULES: [(&str, &str); 7] =
        [("***", "*_"), ("**", "*"), ("__", ""), ("~~", "~"), ("||", ""), ("*", "_"), ("_", "_")];
    for (fence, mark) in RULES {
        if !rest.starts_with(fence) {
            continue;
        }
        // `snake_case` and `2*3*4` stay as typed: a single mark needs a word edge on both sides
        // (mrkdwn would not render it inside a word anyway).
        let word_edge = fence == "_" || fence == "*";
        if word_edge && prev.is_some_and(char::is_alphanumeric) {
            return None;
        }
        let Some((inner, used)) = closed_by(rest, fence, word_edge) else {
            continue;
        };
        let body = inline(inner, names);
        let shown = match mark {
            "" => body,
            "*_" => wrap(&wrap(&body, "_"), "*"),
            m => wrap(&body, m),
        };
        return Some((shown, used));
    }
    None
}
