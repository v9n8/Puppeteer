//! Where a quoted secret value ends, for `redact`.

use super::MAX_VALUE;

/// Where a quoted value from `start` ends: its `close` (the opener) on the line, if the next byte
/// ends the word; else `None`, as that quote opens the next value. A quote after an odd run of `\`
/// is escaped; a bare `"` or a newline ends the search (the value must not leave its JSON string).
pub(super) fn closing_quote(s: &[u8], start: usize, close: &[u8]) -> Option<usize> {
    let mut slashes = 0;
    for i in start..s.len().min(start + MAX_VALUE) {
        let even = slashes % 2 == 0;
        if even && s[i..].starts_with(close) {
            let j = i + close.len();
            let ends = match s.get(j) {
                None | Some(b'"' | b'\'' | b'`') => true,
                Some(b'\\') => matches!(s.get(j + 1), Some(b'n' | b't' | b'r' | b'"' | b'\'')),
                Some(b) => b.is_ascii_whitespace(),
            };
            return ends.then_some(i);
        }
        if s[i] == b'\n' || (s[i] == b'"' && even) {
            return None;
        }
        slashes = if s[i] == b'\\' { slashes + 1 } else { 0 };
    }
    None
}
