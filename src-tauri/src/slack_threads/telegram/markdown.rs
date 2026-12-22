//! Telegram message content → the Slack mrkdwn the job stores. A source maps its
//! own input to [`Part`]s (the export already splits text into typed parts; the
//! Bot API gives offsets); this file renders them. Every piece of text goes
//! through `untrusted`, so nothing in a message becomes a mention or a hidden
//! link. Placeholders are fixed English text: thread content reaches agents
//! over MCP and must not change with the UI language.

use crate::slack_threads::untrusted::{escape, link, one_line, web_link, NAME_MAX_CHARS};

/// One typed piece of a message's text (`text_entities[]` of an export).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// `plain`, `bold`, `text_link`, … (unknown kinds render as text).
    pub kind: String,
    pub text: String,
    /// Target of a `text_link`.
    pub href: Option<String>,
}

impl Part {
    pub fn plain(text: &str) -> Part {
        Part {
            kind: "plain".into(),
            text: text.into(),
            href: None,
        }
    }
}

/// What a message carries besides text. Names are data from the file: only a
/// base name is ever shown, and a shared contact never keeps its phone number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Media {
    Photo(Option<String>),
    File(Option<String>),
    Voice,
    Video,
    Sticker(Option<String>),
    Animation,
    Poll(String),
    Location,
    Contact(String),
}

/// The author line of a message whose account was deleted.
pub const DELETED_ACCOUNT: &str = "Deleted Account";

/// `a`, `x`, ` y ` → `x` wrapped in `mark`, the spaces around it kept outside
/// (mrkdwn ignores a mark next to a space).
fn wrap(text: &str, mark: &str) -> String {
    let core = text.trim();
    if core.is_empty() {
        return escape(text);
    }
    let start = text.len() - text.trim_start().len();
    let end = start + core.len();
    format!("{}{mark}{}{mark}{}", &text[..start], escape(core), &text[end..])
}

fn render_part(p: &Part) -> String {
    match p.kind.as_str() {
        "bold" => wrap(&p.text, "*"),
        "italic" => wrap(&p.text, "_"),
        "strikethrough" => wrap(&p.text, "~"),
        // A backtick inside would close the mark (a triple one, the fence) early.
        // The text stays exact (agents copy code), so it goes unmarked instead.
        "code" if p.text.contains('`') => escape(&p.text),
        "code" => wrap(&p.text, "`"),
        "pre" if p.text.contains("```") => format!("\n{}\n", escape(p.text.trim_matches('\n'))),
        "pre" => format!("\n```\n{}\n```\n", escape(p.text.trim_matches('\n'))),
        "text_link" => link(p.href.as_deref().unwrap_or(&p.text), &p.text),
        "link" | "url" => web_link(&p.text),
        "mention" | "mention_name" if !p.text.starts_with('@') => escape(&format!("@{}", p.text)),
        _ => escape(&p.text),
    }
}

/// Parts → mrkdwn, code point for code point apart from the escaping.
pub fn render(parts: &[Part]) -> String {
    let out: String = parts.iter().map(render_part).collect();
    // A `pre` part adds its own line breaks; never start or end on them.
    out.trim_matches('\n').to_string()
}

/// The text of the parts, unescaped (previews, poll questions).
pub fn plain(parts: &[Part]) -> String {
    parts.iter().map(|p| p.text.as_str()).collect()
}

/// `photos/photo_1@01-12-2026.jpg` or `C:\x\a.pdf` → the last segment; the
/// export's "(File not included. …)" notes are not names.
pub fn base_name(path: &str) -> Option<String> {
    let p = path.trim();
    if p.is_empty() || p.starts_with('(') {
        return None;
    }
    let name = p.rsplit(['/', '\\']).next().unwrap_or(p).trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The placeholder line of a message's media.
pub fn media_line(m: &Media) -> String {
    let named = |tag: &str, name: &Option<String>| match name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => format!("[{tag}] {}", escape(n)),
        _ => format!("[{tag}]"),
    };
    match m {
        Media::Photo(n) => named("photo", n),
        Media::File(n) => named("file", n),
        Media::Voice => "[voice]".into(),
        Media::Video => "[video]".into(),
        Media::Sticker(e) => named("sticker", e),
        Media::Animation => "[animation]".into(),
        Media::Poll(q) => named("poll", &Some(q.clone())),
        Media::Location => "[location]".into(),
        Media::Contact(n) => named("contact", &Some(n.clone())),
    }
}

/// `Forwarded from X`, X escaped like any text.
pub fn forwarded_line(name: &str) -> String {
    format!("Forwarded from {}", escape(&one_line(name, NAME_MAX_CHARS)))
}

/// A whole message: forward line, media placeholder, then the text (caption).
pub fn message(forwarded: Option<&str>, media: Option<&Media>, parts: &[Part]) -> String {
    let text = render(parts);
    let lines = [
        forwarded.filter(|f| !f.trim().is_empty()).map(forwarded_line),
        media.map(media_line),
        (!text.is_empty()).then_some(text),
    ];
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}
