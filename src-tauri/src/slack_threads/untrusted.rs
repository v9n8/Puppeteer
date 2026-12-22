//! Chat text written by other people (Telegram exports, and later bots and
//! Discord) turned into the Slack mrkdwn the job stores. The text is data: it
//! must never become a mention, a channel ping or a link it does not show.
//! Pure; shared by every non-Slack source.

/// Escape `&`, `<` and `>`, so `<!channel>`, `<@U…>` and `<url|label>` typed by
/// someone stay literal text.
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Schemes a stored link may point to: the ones the thread pane opens.
const SAFE_SCHEMES: [&str; 3] = ["http://", "https://", "mailto:"];

/// `href` when it is a link the pane may open; `None` for other schemes
/// (`javascript:`, `tg:`, `file:`, …) and for anything with spaces or control
/// characters.
pub fn safe_href(href: &str) -> Option<&str> {
    let h = href.trim();
    let lower = h.to_ascii_lowercase();
    let ok = SAFE_SCHEMES.iter().any(|s| lower.starts_with(s) && lower.len() > s.len())
        && !h.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then_some(h)
}

/// The target as stored inside `<…|…>`: escaped, and `|` encoded so the label
/// cannot be split off early.
fn target(href: &str) -> String {
    escape(href).replace('|', "%7C")
}

/// Whether `label` reads like a web address (`https://…`, `www.…`, `bank.vn/…`).
fn looks_like_url(label: &str) -> bool {
    let l = label.trim().to_ascii_lowercase();
    if l.contains("://") || l.starts_with("www.") || l.starts_with("mailto:") {
        return true;
    }
    let host = l.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
        && !host.contains(char::is_whitespace)
        && host.contains('.')
        && host.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-'))
}

/// `https://Bank.vn/` and `bank.vn` name the same place.
fn same_place(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.trim().to_lowercase();
        let s = s
            .strip_prefix("https://")
            .or_else(|| s.strip_prefix("http://"))
            .unwrap_or(&s)
            .to_string();
        let s = s.strip_prefix("www.").unwrap_or(&s).to_string();
        s.trim_end_matches('/').to_string()
    };
    norm(a) == norm(b)
}

/// A link whose shown text is `label`. An unsafe target keeps only the label (as
/// text) and shows the target after it, never as a link. A label that looks like
/// a web address but leads somewhere else also shows the real target, so
/// `https://bank.vn` cannot hide `https://evil.example`.
pub fn link(href: &str, label: &str) -> String {
    let label = if label.trim().is_empty() { href } else { label };
    let Some(href) = safe_href(href) else {
        return if label.trim() == href.trim() {
            escape(label)
        } else {
            format!("{} ({})", escape(label), escape(href.trim()))
        };
    };
    if same_place(label, href) {
        return format!("<{}|{}>", target(href), escape(label));
    }
    let shown = format!("<{}|{}>", target(href), escape(label));
    if looks_like_url(label) {
        format!("{shown} (<{}>)", target(href))
    } else {
        shown
    }
}

/// A web address written as text (Telegram's `link` entity): with a scheme as
/// is, a bare domain (`example.com/a`) as `https://`; anything else stays text.
pub fn web_link(text: &str) -> String {
    let t = text.trim();
    if t.to_ascii_lowercase().contains("://") {
        link(t, text)
    } else if looks_like_url(t) && !t.to_ascii_lowercase().starts_with("mailto:") {
        link(&format!("https://{t}"), text)
    } else {
        escape(text)
    }
}

/// Longest name (chat, topic, author) kept from someone else's data, in characters.
pub const NAME_MAX_CHARS: usize = 128;

/// A name as one line: line breaks and other control characters become spaces,
/// runs of spaces collapse, and it is cut at `max` characters. Agents read
/// names on lines of their own (`- workspace: …`, `### author`), so a line
/// break inside a name could forge such a line.
pub fn one_line(s: &str, max: usize) -> String {
    let spaced: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= max {
        return words;
    }
    let mut cut: String = words.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Message text with `\n` as its only line break: `\r\n`, a lone `\r` and the
/// Unicode line / paragraph separators become `\n`, other control characters
/// but tab are dropped. The title is the first line, so it stays one line too.
pub fn text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' | '\u{2028}' | '\u{2029}' | '\u{85}' => Some('\n'),
            '\n' | '\t' => Some(c),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}
