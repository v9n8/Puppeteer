//! Where a secret value ends, for `redact`.

use super::{assignment, assignment_name, bearer, flag, flag_value, is_token_byte, jwt, prefixed_token, MAX_VALUE};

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

/// Whether `redact`'s loop reads a word at `k`: after a byte that is no token byte, or right after
/// a JSON `\n` / `\t` / `\r` escape (`\nsk-…`, `\n--token …`).
pub(super) fn starts_word(s: &[u8], k: usize) -> bool {
    let after_escape = k >= 2 && s[k - 2] == b'\\' && matches!(s[k - 1], b'n' | b't' | b'r');
    !is_token_byte(s[k - 1]) || after_escape
}

/// Whether a value opens at `v`: not at a `"` before `,` `:` `}` `]` or the end, which closes a
/// JSON string (`{"a":"TOKEN=","b":1}`). Reading that `"` as an opener breaks valid JSON, so a name
/// read only inside another hit shows such a value (`TOKEN=a1;--token API_KEY="]Zx9!kQ"`).
fn opens(s: &[u8], v: usize) -> bool {
    s.get(v) != Some(&b'"') || !matches!(s.get(v + 1), None | Some(b',' | b':' | b'}' | b']'))
}

/// Where a bare value `s[start..end]` ends, `end` being where its run stopped. It ends before a hit
/// of `redact`'s loop that starts in the run at a word and goes on past `end`: a secret `NAME=` /
/// `--name=` whose quoted value opens at `end` (`s/PASSWORD=.*/PASSWORD="n3w!"/`), `--token value`
/// or `Bearer token`. Taken into the run, that hit's name would be hidden and its value shown.
/// After a JSON `\n` / `\t` / `\r` escape the cut is on the letter; `secret_value` leaves out the `\`.
pub(super) fn bare_end(s: &[u8], start: usize, end: usize) -> usize {
    let quoted = matches!(s.get(end), Some(b'"' | b'\''));
    // A value from `v` the run does not hold: past it, or opened by the quote it stopped at.
    let spills = |v: usize| opens(s, v) && (v > end || (quoted && (v == end || (v + 1 == end && s[v] == b'\\'))));
    (start..end)
        .find(|&k| {
            starts_word(s, k)
                && (assignment_name(s, k).is_some_and(|e| spills(e + 1))
                    || flag_value(s, k).is_some_and(spills)
                    || bearer(s, k).is_some())
        })
        .map_or(end, |k| if is_token_byte(s[k - 1]) { k - 1 } else { k })
}

/// `end` of a hit from `i`, moved to the end of each later hit that starts in it at a word and runs
/// on past it (`Bearer a.b/TOKEN=x,y`, a `\nBearer …` key, a flag value cut at a backtick, a key the
/// length cap cuts): read on its own, the loop hides that value. A value opening with a `"` that
/// closes a JSON string is not read.
pub(super) fn past_inner_hit(s: &[u8], i: usize, mut end: usize) -> usize {
    let is_quote = |b: Option<&u8>| matches!(b, Some(b'"' | b'\''));
    // A value `secret_value` reads as quoted: `"…`, `'…` or the JSON-escaped `\"…`.
    let quoted = |v: usize| is_quote(s.get(v)) || (s.get(v) == Some(&b'\\') && is_quote(s.get(v + 1)));
    let read = |k: usize| (if s[k] == b'-' { flag(s, k) } else { assignment(s, k) }).map(|(e, _)| e);
    // A byte of a key or JWT: a token byte or a JWT's dot.
    let key_byte = |b: Option<&u8>| b.is_some_and(|&b| is_token_byte(b) || b == b'.');
    // Names whose bare value starts inside and runs on past `end`. Each later one stops where an
    // earlier one of its kind stops, or at its own later length cap, so they are read from the last
    // back until one holds a secret; reading each would scan the rest of the run once per name. A
    // `$` value never holds a secret, so it is never read. Kinds differ: a flag stops at a backtick
    // and leaves out end punctuation, an assignment does not.
    let mut bare = Vec::new();
    let mut k = i + 1;
    loop {
        while k < end {
            // A hit that stopped at a space or quote stops a bare value from inside there too.
            let stop = s.get(end).is_none_or(|b| b.is_ascii_whitespace() || is_quote(Some(b)));
            // A key from inside runs on past `end` only if the bytes on both sides of it are key bytes.
            let key_on = key_byte(s.get(end - 1)) && key_byte(s.get(end));
            if starts_word(s, k) {
                let hit = match assignment_name(s, k).map(|e| e + 1).or_else(|| flag_value(s, k)) {
                    Some(v) if opens(s, v) && (v > end || quoted(v)) => read(k),
                    Some(v) if opens(s, v) && !stop && s[v] != b'$' => {
                        bare.push(k);
                        None
                    }
                    Some(_) => None,
                    None => key_on
                        .then(|| prefixed_token(s, k).or_else(|| jwt(s, k)))
                        .flatten()
                        .or_else(|| bearer(s, k).map(|(e, _)| e)),
                };
                end = end.max(hit.unwrap_or(0));
            }
            k += 1;
        }
        // From the last one back: the first assignment and the first flag that hold a secret.
        let mut reach = end;
        let mut found = [false; 2];
        for j in bare.drain(..).rev() {
            let kind = usize::from(s[j] == b'-');
            if found[kind] {
                continue;
            }
            if let Some(e) = read(j) {
                reach = reach.max(e);
                found[kind] = true;
            }
        }
        if reach == end {
            return end;
        }
        end = reach;
    }
}
