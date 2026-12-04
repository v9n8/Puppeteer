//! Exact-value redaction of a child's relayed output (defence in depth): the
//! secrets the app injected (a PAT, an AWS secret key or session token) are
//! replaced with `****` before the bytes leave the app. It catches a child
//! that prints its own env (an agent-written aws CLI alias `x = !env`); it
//! cannot stop a child that sends the value elsewhere.

const MASK: &[u8] = b"****";
/// Shorter values are not treated as secrets: masking them would garble
/// ordinary output, and no credential the app injects is that short.
const MIN_SECRET_LEN: usize = 8;

/// One output stream's redactor. Bytes that could still be the start of a
/// secret split across reads are held back until the next chunk shows
/// whether they are.
pub struct Redactor {
    secrets: Vec<Vec<u8>>,
    held: Vec<u8>,
}

impl Redactor {
    pub fn new<S: AsRef<[u8]>>(secrets: impl IntoIterator<Item = S>) -> Self {
        let mut secrets: Vec<Vec<u8>> = secrets
            .into_iter()
            .map(|s| s.as_ref().to_vec())
            .filter(|s| s.len() >= MIN_SECRET_LEN)
            .collect();
        // Longest first, so a secret that contains another is masked whole.
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        secrets.dedup();
        Self { secrets, held: Vec::new() }
    }

    /// Redact `chunk`; returns the bytes safe to send now.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut data = std::mem::take(&mut self.held);
        data.extend_from_slice(chunk);
        self.scan(data, false)
    }

    /// End of stream: whatever was held back cannot complete a secret any more.
    pub fn finish(&mut self) -> Vec<u8> {
        let data = std::mem::take(&mut self.held);
        self.scan(data, true)
    }

    fn scan(&mut self, data: Vec<u8>, last: bool) -> Vec<u8> {
        if self.secrets.is_empty() {
            return data;
        }
        let mut out = Vec::with_capacity(data.len());
        let mut i = 0;
        while i < data.len() {
            let rest = &data[i..];
            if let Some(s) = self.secrets.iter().find(|s| rest.starts_with(s)) {
                out.extend_from_slice(MASK);
                i += s.len();
                continue;
            }
            if !last && self.secrets.iter().any(|s| s.len() > rest.len() && s.starts_with(rest)) {
                self.held = rest.to_vec();
                return out;
            }
            out.push(data[i]);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAT: &str = "ghp_FIXTURE0123456789";

    fn run(secrets: &[&str], chunks: &[&[u8]]) -> Vec<u8> {
        let mut r = Redactor::new(secrets);
        let mut out = Vec::new();
        for c in chunks {
            out.extend(r.push(c));
        }
        out.extend(r.finish());
        out
    }

    #[test]
    fn masks_a_value_in_one_chunk() {
        assert_eq!(run(&[PAT], &[format!("GH_TOKEN={PAT}\n").as_bytes()]), b"GH_TOKEN=****\n");
    }

    #[test]
    fn masks_a_value_split_across_chunks() {
        let text = format!("a{PAT}b{PAT}");
        let bytes = text.as_bytes();
        // Every split point, and byte-by-byte.
        for cut in 0..bytes.len() {
            assert_eq!(run(&[PAT], &[&bytes[..cut], &bytes[cut..]]), b"a****b****", "cut={cut}");
        }
        let singles: Vec<&[u8]> = bytes.chunks(1).collect();
        assert_eq!(run(&[PAT], &singles), b"a****b****");
    }

    #[test]
    fn a_held_prefix_that_never_completes_is_sent_at_the_end() {
        assert_eq!(run(&[PAT], &[b"x ghp_FIX"]), b"x ghp_FIX");
        let mut r = Redactor::new([PAT]);
        assert_eq!(r.push(b"ok ghp_"), b"ok ");
        assert_eq!(r.push(b"no"), b"ghp_no");
    }

    #[test]
    fn short_or_no_secrets_pass_output_through() {
        assert_eq!(run(&["abc", ""], &[b"abc abc"]), b"abc abc");
        assert_eq!(run(&[], &[b"plain"]), b"plain");
    }

    #[test]
    fn several_secrets_and_overlap() {
        let secret_key = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
        let session = "IQoJb3JpZ2luX2VjEXAMPLESESSION";
        let out = run(&[secret_key, session, "wJalrXUt"], &[format!("{session}|{secret_key}").as_bytes()]);
        assert_eq!(out, b"****|****");
    }
}
