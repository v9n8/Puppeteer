//! Pure: the command section of a `git-receive-pack` request (the refs a push
//! updates, shown in the push prompt), and the answers a denial is sent as: an
//! `ERR` packet for fetch / ref advertisements, a push status git shows as
//! `[remote rejected]` (or a side-band error) for a push.

/// Largest pkt-line git sends (`LARGE_PACKET_MAX`).
const MAX_PKT: usize = 65520;
/// Refs listed in a prompt; the rest are counted.
const MAX_SHOWN: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefUpdate {
    pub old: String,
    pub new: String,
    pub name: String,
}

impl RefUpdate {
    /// `refs/heads/x`, `refs/heads/x (new)` or `refs/heads/x (delete)`.
    pub fn display(&self) -> String {
        if is_zero(&self.new) {
            format!("{} (delete)", self.name)
        } else if is_zero(&self.old) {
            format!("{} (new)", self.name)
        } else {
            self.name.clone()
        }
    }

    /// A zero new oid: the push deletes this ref.
    pub fn is_delete(&self) -> bool {
        is_zero(&self.new)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Commands {
    /// The whole body is one flush packet: git's auth probe before a big push.
    Probe,
    /// The ref updates, read up to the flush packet that ends them, and the
    /// capabilities the first one asked for.
    Refs(Vec<RefUpdate>, Vec<String>),
    /// Not complete yet: read more of the body.
    NeedMore,
    /// Not a command section this parser shows (push certificate, bad
    /// packet): the push is still asked, without refs.
    Unreadable,
}

/// Read the command section at the start of `buf`. `complete`: `buf` is the
/// whole body.
pub fn parse_commands(buf: &[u8], complete: bool) -> Commands {
    if buf == b"0000" {
        return if complete { Commands::Probe } else { Commands::NeedMore };
    }
    let mut refs = Vec::new();
    let mut caps = Vec::new();
    let mut at = 0;
    loop {
        let Some(head) = buf.get(at..at + 4) else {
            return if complete { Commands::Unreadable } else { Commands::NeedMore };
        };
        let Some(len) = std::str::from_utf8(head).ok().and_then(|h| usize::from_str_radix(h, 16).ok()) else {
            return Commands::Unreadable;
        };
        if len == 0 {
            return if refs.is_empty() { Commands::Unreadable } else { Commands::Refs(refs, caps) };
        }
        if !(5..=MAX_PKT).contains(&len) {
            return Commands::Unreadable;
        }
        let Some(payload) = buf.get(at + 4..at + len) else {
            return if complete { Commands::Unreadable } else { Commands::NeedMore };
        };
        at += len;
        let line = payload.strip_suffix(b"\n").unwrap_or(payload);
        // The first command carries the capabilities after a NUL.
        let mut parts = line.splitn(2, |&b| b == 0);
        let line = parts.next().unwrap_or_default();
        if let Some(c) = parts.next() {
            caps = String::from_utf8_lossy(c).split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect();
        }
        if line.starts_with(b"shallow ") {
            continue;
        }
        match parse_update(line) {
            Some(u) => refs.push(u),
            None => return Commands::Unreadable,
        }
    }
}

fn parse_update(line: &[u8]) -> Option<RefUpdate> {
    let line = std::str::from_utf8(line).ok()?;
    let mut it = line.splitn(3, ' ');
    let (old, new, name) = (it.next()?, it.next()?, it.next()?);
    let oid = |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    let name_ok = name.starts_with("refs/") && name.len() <= 1024 && name.bytes().all(|b| b.is_ascii_graphic());
    (oid(old) && oid(new) && name_ok).then(|| RefUpdate { old: old.into(), new: new.into(), name: name.into() })
}

fn is_zero(oid: &str) -> bool {
    oid.bytes().all(|b| b == b'0')
}

/// The refs as prompt / audit words: at most [`MAX_SHOWN`], then a count.
pub fn shown_refs(refs: &[RefUpdate]) -> Vec<String> {
    let mut out: Vec<String> = refs.iter().take(MAX_SHOWN).map(RefUpdate::display).collect();
    if refs.len() > MAX_SHOWN {
        out.push(format!("(+{} more refs)", refs.len() - MAX_SHOWN));
    }
    out
}

fn pkt(payload: &[u8]) -> Vec<u8> {
    let mut out = format!("{:04x}", payload.len() + 4).into_bytes();
    out.extend_from_slice(payload);
    out
}

fn one_line(reason: &str) -> String {
    reason.chars().map(|c| if c.is_control() { ' ' } else { c }).take(1000).collect()
}

/// The answer to a denied push. With `report-status` (or `-v2`, the same
/// lines here) and the refs known: an
/// `unpack ok` + `ng <ref> <reason>` status, so git prints
/// ` ! [remote rejected] <ref> (<reason>)` and fails; with side-band it is
/// carried on band 1. Otherwise a band-3 (fatal) message git prints as
/// `remote: <reason>`. Never an `ERR` packet: git demultiplexes a push answer
/// that asked for side-band and would only say "bad band".
pub fn push_denial(refs: &[RefUpdate], caps: &[String], reason: &str) -> Vec<u8> {
    let reason = one_line(reason);
    let has = |c: &str| caps.iter().any(|x| x == c);
    let band_max = if has("side-band-64k") { Some(MAX_PKT - 5) } else if has("side-band") { Some(995) } else { None };
    if refs.is_empty() || !(has("report-status") || has("report-status-v2")) {
        return [pkt(format!("\x03{reason}\n").as_bytes()), b"0000".to_vec()].concat();
    }
    let mut status = pkt(b"unpack ok\n");
    for r in refs {
        status.extend(pkt(format!("ng {} {reason}\n", r.name).as_bytes()));
    }
    status.extend_from_slice(b"0000");
    let Some(max) = band_max else { return status };
    let mut out = Vec::new();
    for chunk in status.chunks(max) {
        out.extend(pkt(&[&[1u8][..], chunk].concat()));
    }
    out.extend_from_slice(b"0000");
    out
}

/// A denial before the push's refs are read: a band-3 message (git asks for
/// side-band whenever the server offers it, as GitHub and GitLab do).
pub fn push_error(reason: &str) -> Vec<u8> {
    push_denial(&[], &[], reason)
}

/// One `ERR <reason>` pkt-line; git prints it as `remote error: <reason>`.
/// Control characters in the reason become spaces, and it is cut to fit.
pub fn err_packet(reason: &str) -> Vec<u8> {
    // Length prefix + "ERR " + "\n" around the reason.
    const MAX_REASON: usize = MAX_PKT - 9;
    let mut clean: String = reason.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if clean.len() > MAX_REASON {
        let mut cut = MAX_REASON;
        while !clean.is_char_boundary(cut) {
            cut -= 1;
        }
        clean.truncate(cut);
    }
    let payload = format!("ERR {clean}\n").into_bytes();
    let mut out = format!("{:04x}", payload.len() + 4).into_bytes();
    out.extend_from_slice(&payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const Z: &str = "0000000000000000000000000000000000000000";

    fn pkt(s: &str) -> Vec<u8> {
        let mut v = format!("{:04x}", s.len() + 4).into_bytes();
        v.extend_from_slice(s.as_bytes());
        v
    }

    fn body(lines: &[String], pack: bool) -> Vec<u8> {
        let mut v: Vec<u8> = lines.iter().flat_map(|l| pkt(l)).collect();
        v.extend_from_slice(b"0000");
        if pack {
            v.extend_from_slice(b"PACK\0\0\0\x02rest-of-pack");
        }
        v
    }

    #[test]
    fn refs_are_read_up_to_the_flush() {
        let b = body(
            &[
                format!("{A} {B} refs/heads/main\0 report-status side-band-64k agent=git/2.53\n"),
                format!("{Z} {B} refs/heads/new\n"),
                format!("{A} {Z} refs/tags/old\n"),
            ],
            true,
        );
        let Commands::Refs(refs, caps) = parse_commands(&b, false) else { panic!("refs") };
        assert_eq!(caps, ["report-status", "side-band-64k", "agent=git/2.53"]);
        assert_eq!(refs.len(), 3);
        assert_eq!(refs[0], RefUpdate { old: A.into(), new: B.into(), name: "refs/heads/main".into() });
        assert_eq!(shown_refs(&refs), ["refs/heads/main", "refs/heads/new (new)", "refs/tags/old (delete)"]);
    }

    #[test]
    fn a_lone_flush_is_the_probe_only_when_it_is_the_whole_body() {
        assert_eq!(parse_commands(b"0000", true), Commands::Probe);
        assert_eq!(parse_commands(b"0000", false), Commands::NeedMore);
        assert_eq!(parse_commands(b"0000PACK", true), Commands::Unreadable);
    }

    #[test]
    fn a_partial_section_needs_more_unless_the_body_ended() {
        let b = body(&[format!("{A} {B} refs/heads/main\0 report-status\n")], false);
        for cut in [0, 2, 4, 10, b.len() - 1] {
            assert_eq!(parse_commands(&b[..cut], false), Commands::NeedMore, "cut {cut}");
            assert_eq!(parse_commands(&b[..cut], true), Commands::Unreadable, "cut {cut}");
        }
    }

    #[test]
    fn shallow_lines_are_skipped_and_sha256_oids_read() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let body = body(&[format!("shallow {A}\n"), format!("{a} {b} refs/heads/x\0caps\n")], false);
        let Commands::Refs(refs, _) = parse_commands(&body, false) else { panic!() };
        assert_eq!(refs[0].name, "refs/heads/x");
    }

    #[test]
    fn what_cannot_be_shown_is_unreadable() {
        for b in [
            b"zzzz".to_vec(),
            b"0003".to_vec(),
            body(&["push-cert\0caps\n".to_string()], false),
            body(&[format!("{A} {B} HEAD\n")], false),
            body(&[format!("{A} {B} refs/heads/a b\n")], false),
            body(&[format!("{A} nothex refs/heads/a\n")], false),
            body(&[format!("{A} {B} refs/heads/\x1b[31m\n")], false),
            b"\x1f\x8b\x08\x00gzip".to_vec(),
        ] {
            assert_eq!(parse_commands(&b, true), Commands::Unreadable, "{b:?}");
        }
    }

    #[test]
    fn many_refs_are_counted_after_twenty() {
        let refs: Vec<RefUpdate> =
            (0..25).map(|i| RefUpdate { old: A.into(), new: B.into(), name: format!("refs/heads/b{i}") }).collect();
        let shown = shown_refs(&refs);
        assert_eq!(shown.len(), 21);
        assert_eq!(shown[20], "(+5 more refs)");
    }

    fn caps(c: &[&str]) -> Vec<String> {
        c.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_push_denial_is_a_rejected_status_on_band_one() {
        let refs = [RefUpdate { old: A.into(), new: B.into(), name: "refs/heads/main".into() }];
        let status = b"000eunpack ok\n0025ng refs/heads/main push denied x\n0000".to_vec();
        let plain = push_denial(&refs, &caps(&["report-status"]), "push denied\nx");
        assert_eq!(plain, status);
        let banded = push_denial(&refs, &caps(&["report-status", "side-band-64k"]), "push denied\nx");
        assert_eq!(&banded[4..5], &[1u8]);
        assert_eq!(&banded[5..banded.len() - 4], &status[..]);
        assert_eq!(&banded[banded.len() - 4..], b"0000");
        let len = usize::from_str_radix(std::str::from_utf8(&banded[..4]).unwrap(), 16).unwrap();
        assert_eq!(len, banded.len() - 4);
    }

    #[test]
    fn without_refs_or_report_status_a_push_denial_is_a_band_three_error() {
        assert_eq!(push_error("no account"), b"0010\x03no account\n0000");
        let refs = [RefUpdate { old: A.into(), new: B.into(), name: "refs/heads/main".into() }];
        assert_eq!(push_denial(&refs, &caps(&["side-band-64k"]), "no"), b"0008\x03no\n0000");
    }

    #[test]
    fn err_packet_is_one_pkt_line() {
        assert_eq!(err_packet("push denied"), b"0014ERR push denied\n");
        assert_eq!(err_packet("a\nb\rc"), b"000eERR a b c\n");
        let long = err_packet(&"é".repeat(40_000));
        let len = usize::from_str_radix(std::str::from_utf8(&long[..4]).unwrap(), 16).unwrap();
        assert_eq!(len, long.len());
        assert!(len <= MAX_PKT);
        assert!(std::str::from_utf8(&long[4..]).is_ok());
    }
}
