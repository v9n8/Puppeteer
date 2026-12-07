//! Pure: the legacy MCP SSE transport's `endpoint` event, mapped onto the
//! proxy. The server tells the client where to POST its messages with an
//! `event: endpoint` whose data is a URI the client resolves against the SSE
//! URL. A root-relative (`/messages?…`) or same-origin absolute URI would send
//! those POSTs past `/mcp/<id>` — straight to the server without its secret
//! headers — so it is rewritten to `/mcp/<id>/…`. A relative URI already
//! resolves under the proxy path; another origin is left alone (the proxy
//! injects nothing there).

/// Events larger than this are passed through unread (an endpoint event is a
/// line of text; a big one is a message, never rewritten).
const MAX_EVENT: usize = 1024 * 1024;

/// The `endpoint` data rewritten for the proxy. `prefix` = `/mcp/<id>`,
/// `origin` = the server's `scheme://host[:port]`.
pub fn rewrite_endpoint(data: &str, prefix: &str, origin: &str) -> String {
    let d = data.trim();
    if d.starts_with('/') && !d.starts_with("//") {
        return format!("{prefix}{d}");
    }
    let absolute = if d.starts_with("//") {
        let scheme = origin.split("://").next().unwrap_or("https");
        reqwest::Url::parse(&format!("{scheme}:{d}")).ok()
    } else {
        reqwest::Url::parse(d).ok()
    };
    match absolute {
        Some(u) if u.origin().ascii_serialization() == origin => {
            let q = u.query().map(|q| format!("?{q}")).unwrap_or_default();
            format!("{prefix}{}{q}", u.path())
        }
        _ => data.to_string(),
    }
}

/// Streaming rewriter for one SSE response: lines are held until their
/// event ends (a blank line), then sent on, with an endpoint event's `data`
/// rewritten. The client only acts on an event at its blank line anyway.
pub struct SseRewriter {
    prefix: String,
    origin: String,
    line: Vec<u8>,
    event: Vec<Vec<u8>>,
    held: usize,
    /// The current event got too big: pass it through until its end.
    passthrough: bool,
}

impl SseRewriter {
    pub fn new(prefix: &str, origin: &str) -> Self {
        Self { prefix: prefix.into(), origin: origin.into(), line: Vec::new(), event: Vec::new(), held: 0, passthrough: false }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut rest = chunk;
        while let Some(i) = rest.iter().position(|&b| b == b'\n') {
            self.line.extend_from_slice(&rest[..=i]);
            rest = &rest[i + 1..];
            let line = std::mem::take(&mut self.line);
            self.on_line(line, &mut out);
        }
        self.line.extend_from_slice(rest);
        if !self.passthrough && self.held + self.line.len() > MAX_EVENT {
            self.flush_raw(&mut out);
            out.append(&mut self.line);
            self.passthrough = true;
        } else if self.passthrough {
            out.append(&mut self.line);
        }
        out
    }

    /// End of the stream: whatever is held goes out as it is.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        self.flush_raw(&mut out);
        out.append(&mut self.line);
        out
    }

    fn on_line(&mut self, line: Vec<u8>, out: &mut Vec<u8>) {
        let blank = line == b"\n" || line == b"\r\n";
        if self.passthrough {
            out.extend_from_slice(&line);
            self.passthrough = !blank;
            return;
        }
        self.held += line.len();
        self.event.push(line);
        if self.held > MAX_EVENT {
            self.flush_raw(out);
            self.passthrough = !blank;
        } else if blank {
            self.flush_event(out);
        }
    }

    fn flush_raw(&mut self, out: &mut Vec<u8>) {
        for l in self.event.drain(..) {
            out.extend_from_slice(&l);
        }
        self.held = 0;
    }

    fn flush_event(&mut self, out: &mut Vec<u8>) {
        let endpoint = self.event.iter().any(|l| field(l).is_some_and(|(k, v)| k == "event" && v == "endpoint"));
        for l in self.event.drain(..) {
            match field(&l) {
                Some(("data", v)) if endpoint => {
                    let eol = if l.ends_with(b"\r\n") { "\r\n" } else { "\n" };
                    out.extend_from_slice(format!("data: {}{eol}", rewrite_endpoint(v, &self.prefix, &self.origin)).as_bytes());
                }
                _ => out.extend_from_slice(&l),
            }
        }
        self.held = 0;
    }
}

/// `(name, value)` of an SSE field line (one leading space of the value
/// dropped, as the spec says).
fn field(line: &[u8]) -> Option<(&str, &str)> {
    let text = std::str::from_utf8(line).ok()?.trim_end_matches(['\r', '\n']);
    let (k, v) = text.split_once(':')?;
    Some((k, v.strip_prefix(' ').unwrap_or(v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "https://mcp.example.com";

    #[test]
    fn endpoint_uris_that_would_skip_the_proxy_are_mapped_onto_it() {
        let rw = |d: &str| rewrite_endpoint(d, "/mcp/s1", ORIGIN);
        assert_eq!(rw("/messages?sessionId=abc"), "/mcp/s1/messages?sessionId=abc");
        assert_eq!(rw(" /messages"), "/mcp/s1/messages");
        assert_eq!(rw("https://mcp.example.com/m?x=1"), "/mcp/s1/m?x=1");
        assert_eq!(rw("https://mcp.example.com:443/m"), "/mcp/s1/m");
        assert_eq!(rw("//mcp.example.com/m"), "/mcp/s1/m");
        // Relative: already under the proxy path. Other origin: no secret goes there.
        assert_eq!(rw("messages?sessionId=abc"), "messages?sessionId=abc");
        assert_eq!(rw("https://other.example.com/m"), "https://other.example.com/m");
        assert_eq!(rw("http://mcp.example.com/m"), "http://mcp.example.com/m");
        assert_eq!(rewrite_endpoint("http://127.0.0.1:8080/m", "/mcp/s1", "http://127.0.0.1:8080"), "/mcp/s1/m");
    }

    fn through(chunks: &[&[u8]]) -> String {
        let mut r = SseRewriter::new("/mcp/s1", ORIGIN);
        let mut out = Vec::new();
        for c in chunks {
            out.extend(r.push(c));
        }
        out.extend(r.finish());
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn only_endpoint_events_are_rewritten_at_any_split() {
        let wire = "event: endpoint\ndata: /messages?sessionId=1\n\nevent: message\ndata: /not-an-endpoint\n\n: ping\n\n";
        let want = "event: endpoint\ndata: /mcp/s1/messages?sessionId=1\n\nevent: message\ndata: /not-an-endpoint\n\n: ping\n\n";
        assert_eq!(through(&[wire.as_bytes()]), want);
        for cut in 1..wire.len() {
            let (a, b) = wire.as_bytes().split_at(cut);
            assert_eq!(through(&[a, b]), want, "cut at {cut}");
        }
        // Field order inside an event does not matter; CRLF is kept.
        assert_eq!(through(&[b"data:/m\r\nevent:endpoint\r\n\r\n"]), "data: /mcp/s1/m\r\nevent:endpoint\r\n\r\n");
    }

    #[test]
    fn a_huge_event_passes_through_untouched() {
        let big = format!("event: endpoint\ndata: /{}\n\nevent: endpoint\ndata: /m\n\n", "x".repeat(MAX_EVENT + 10));
        let out = through(&[big.as_bytes()]);
        assert!(out.starts_with("event: endpoint\ndata: /xxx"));
        assert!(out.ends_with("event: endpoint\ndata: /mcp/s1/m\n\n"));
        let mut r = SseRewriter::new("/mcp/s1", ORIGIN);
        let first = r.push(format!("data: {}", "y".repeat(MAX_EVENT + 1)).as_bytes());
        assert_eq!(first.len(), MAX_EVENT + 7, "an unterminated huge line is not held");
    }
}
