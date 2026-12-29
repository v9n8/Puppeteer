//! Test-only source scan: where in a Rust file a given lock guard is alive, so a test can assert that
//! no slow call (e.g. a Keychain read behind a prompt) runs while the lock is held.
//!
//! Text-level, not a parser. Comments and string / char literals are blanked first, then for every
//! `lock` match the held region is:
//! - `let g = <lock>;` (a named guard): up to the `}` that closes the enclosing block;
//! - inside an `if let` / `while let` / `match` / `for` head: up to the end of that block and its
//!   `else` chain (edition 2021 keeps those temporaries alive there);
//! - inside a plain `if` / `while` condition: up to the `{` that opens the body;
//! - anything else (a temporary guard): up to the end of the statement.
//!
//! The lock text matches across whitespace before each `.` (a rustfmt-split `state\n.bound\n.lock()`).
//!
//! Limits:
//! - an explicit `drop(guard)` is not seen, so a region can be longer than the real one (a false
//!   positive, never a miss);
//! - a guard taken inside a helper, or a `&Mutex` handed to one (`refuse_outdated(.., &deps.bound)`),
//!   is not seen: such a helper needs its own scan (as `session_store.rs` has);
//! - the needles are plain text: a Keychain call behind another name is not seen, so
//!   [`KEYCHAIN_CALLS`] lists the wrappers too.

/// Text of a Keychain call: the `secrets` module itself and the `session_store` wrappers around it.
pub(crate) const KEYCHAIN_CALLS: &[&str] =
    &["secrets::", "session_store::load", "session_store::persist", "session_store::forget", "keychain::"];

/// One held region: the 1-based line of the lock and the (blanked) source it covers.
pub(crate) struct Held {
    pub line: usize,
    pub text: String,
}

/// Every region of `src` where the guard taken by `lock` (e.g. `"bound.lock().await"`) is alive.
pub(crate) fn held_regions(src: &str, lock: &str) -> Vec<Held> {
    let code = blank(src);
    let mut out = Vec::new();
    let mut at = 0;
    while at < code.len() {
        let Some(after) = match_at(&code, at, lock.as_bytes()) else {
            at += 1;
            continue;
        };
        let end = region_end(&code, at, after);
        out.push(Held {
            line: code[..at].iter().filter(|&&c| c == b'\n').count() + 1,
            text: String::from_utf8_lossy(&code[at..end.min(code.len())]).into_owned(),
        });
        at = after;
    }
    out
}

/// The held regions of `lock` in `src` that contain any of [`KEYCHAIN_CALLS`].
pub(crate) fn keychain_calls_under(src: &str, lock: &str) -> Vec<String> {
    KEYCHAIN_CALLS.iter().flat_map(|needle| regions_containing(src, lock, needle)).collect()
}

/// The held regions of `lock` that contain `needle`, formatted for an assertion message.
pub(crate) fn regions_containing(src: &str, lock: &str, needle: &str) -> Vec<String> {
    held_regions(src, lock)
        .into_iter()
        .filter(|h| h.text.contains(needle))
        .map(|h| format!("line {}: {}", h.line, h.text))
        .collect()
}

/// Every `secrets::` call inside an `async fn` body of `src` that is not handed to `spawn_blocking`
/// on the same line, formatted for an assertion message. A Keychain call there blocks the async
/// worker (and every task queued on it) while a macOS prompt is open.
pub(crate) fn secrets_calls_in_async_fns(src: &str) -> Vec<String> {
    async_fn_lines(src)
        .into_iter()
        .filter(|l| l.text.contains("secrets::") && !l.text.contains("spawn_blocking("))
        .map(|l| format!("line {}: {}", l.line, l.text.trim()))
        .collect()
}

/// One line of an `async fn` body (comments and literals blanked), with that fn's name.
pub(crate) struct AsyncLine {
    pub fn_name: String,
    pub line: usize,
    pub text: String,
}

/// Every body line of every `async fn` in `src`. A nested `async fn` counts as its outer one's; a
/// signature without a body (a trait method) is skipped, so the next item is not read as its body.
pub(crate) fn async_fn_lines(src: &str) -> Vec<AsyncLine> {
    let code = blank(src);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(start) = find(&code, b"async fn ", at) {
        let name_at = start + "async fn ".len();
        let name_at = name_at + code[name_at..].iter().take_while(|c| c.is_ascii_whitespace()).count();
        let name_len = code[name_at..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
        let fn_name = String::from_utf8_lossy(&code[name_at..name_at + name_len]).into_owned();
        let Some(open) = body_open(&code, start) else {
            at = start + 1;
            continue;
        };
        let end = block_close(&code, open + 1);
        let first_line = code[..open].iter().filter(|&&c| c == b'\n').count() + 1;
        let body = String::from_utf8_lossy(&code[open..end.min(code.len())]).into_owned();
        for (n, line) in body.lines().enumerate() {
            out.push(AsyncLine { fn_name: fn_name.clone(), line: first_line + n, text: line.to_string() });
        }
        at = end.max(start + 1);
    }
    out
}

/// The `{` opening the body of the fn whose signature starts at `from`, or `None` when a `;` outside
/// parentheses / brackets ends the signature first.
fn body_open(code: &[u8], from: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, &c) in code.iter().enumerate().skip(from) {
        match c {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' if depth <= 0 => return Some(i),
            b';' if depth <= 0 => return None,
            _ => {}
        }
    }
    None
}

fn region_end(code: &[u8], at: usize, after: usize) -> usize {
    let start = code[..at].iter().rposition(|c| b";{}".contains(c)).map_or(0, |i| i + 1);
    let head = String::from_utf8_lossy(&code[start..at]).into_owned();
    let words: Vec<&str> = head.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect();
    let has = |w: &str| words.contains(&w);
    if words.first() == Some(&"let") && next_byte(code, after) == Some(b';') {
        return block_close(code, after);
    }
    if has("match") || has("for") || ((has("if") || has("while")) && has("let")) {
        return body_end(code, after);
    }
    if has("if") || has("while") {
        return open_brace(code, after);
    }
    statement_end(code, after)
}

/// The `}` closing the block that `from` sits in.
fn block_close(code: &[u8], from: usize) -> usize {
    let mut depth = 0i32;
    for (i, &c) in code.iter().enumerate().skip(from) {
        match c {
            b'{' => depth += 1,
            b'}' if depth == 0 => return i + 1,
            b'}' => depth -= 1,
            _ => {}
        }
    }
    code.len()
}

/// The first `{` after `from` outside parentheses / brackets (the body of an `if` / `match` head).
/// Depth goes below 0 when the lock sits inside a call (`if f(lock, ..) {`).
fn open_brace(code: &[u8], from: usize) -> usize {
    let mut depth = 0i32;
    for (i, &c) in code.iter().enumerate().skip(from) {
        match c {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' if depth <= 0 => return i,
            _ => {}
        }
    }
    code.len()
}

/// The end of the body opened after `from`, including any `else` / `else if` chain.
fn body_end(code: &[u8], from: usize) -> usize {
    let mut end = block_close(code, open_brace(code, from) + 1);
    while code[end..].trim_ascii_start().starts_with(b"else") {
        end = block_close(code, open_brace(code, end) + 1);
    }
    end
}

/// The `;` ending the statement at `from`, or the `}` of the block when it is a tail expression.
/// A temporary lives to the end of the whole statement, past the `)` of a call it is passed to.
fn statement_end(code: &[u8], from: usize) -> usize {
    let (mut braces, mut parens) = (0i32, 0i32);
    for (i, &c) in code.iter().enumerate().skip(from) {
        match c {
            b'(' | b'[' => parens += 1,
            b')' | b']' => parens -= 1,
            b'{' => braces += 1,
            b'}' if braces == 0 => return i,
            b'}' => braces -= 1,
            b';' if braces == 0 && parens <= 0 => return i + 1,
            _ => {}
        }
    }
    code.len()
}

/// The end of `pat` when it starts at `i`, allowing whitespace before each `.`.
fn match_at(code: &[u8], mut i: usize, pat: &[u8]) -> Option<usize> {
    for &p in pat {
        if p == b'.' {
            i += code.get(i..)?.iter().take_while(|c| c.is_ascii_whitespace()).count();
        }
        if code.get(i) != Some(&p) {
            return None;
        }
        i += 1;
    }
    Some(i)
}

fn next_byte(code: &[u8], from: usize) -> Option<u8> {
    code[from..].iter().copied().find(|c| !c.is_ascii_whitespace())
}

fn find(hay: &[u8], pat: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(pat.len()).position(|w| w == pat).map(|i| i + from)
}

/// `src` with comments and the contents of string / char literals replaced by spaces (newlines
/// kept), so braces or names inside them never count.
fn blank(src: &str) -> Vec<u8> {
    let s = src.as_bytes();
    let mut out = s.to_vec();
    let ident = |i: usize| i > 0 && (s[i - 1].is_ascii_alphanumeric() || s[i - 1] == b'_');
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with(b"//") {
            let end = find(s, b"\n", i).unwrap_or(s.len());
            wipe(&mut out, i, end);
            i = end;
        } else if rest.starts_with(b"/*") {
            let end = block_comment_end(s, i);
            wipe(&mut out, i, end);
            i = end;
        } else if s[i] == b'r' && (!ident(i) || (s[i - 1] == b'b' && !ident(i - 1))) && raw_hashes(rest).is_some() {
            let hashes = raw_hashes(rest).unwrap_or(0);
            let close: Vec<u8> = std::iter::once(b'"').chain(std::iter::repeat_n(b'#', hashes)).collect();
            let body = i + 2 + hashes;
            let end = find(s, &close, body).map_or(s.len(), |e| e + close.len());
            wipe(&mut out, body, end);
            i = end;
        } else if s[i] == b'"' {
            let mut j = i + 1;
            while j < s.len() && s[j] != b'"' {
                j += if s[j] == b'\\' { 2 } else { 1 };
            }
            wipe(&mut out, i + 1, j);
            i = j + 1;
        } else if s[i] == b'\'' {
            i = match char_literal_end(s, i) {
                Some(end) => {
                    wipe(&mut out, i + 1, end - 1);
                    end
                }
                None => i + 1, // a lifetime
            };
        } else {
            i += 1;
        }
    }
    out
}

/// The byte after the `*/` closing the block comment at `i` (block comments nest in Rust).
fn block_comment_end(s: &[u8], i: usize) -> usize {
    let (mut depth, mut j) = (0usize, i);
    while j + 1 < s.len() {
        match &s[j..j + 2] {
            b"/*" => (depth, j) = (depth + 1, j + 2),
            b"*/" if depth == 1 => return j + 2,
            b"*/" => (depth, j) = (depth - 1, j + 2),
            _ => j += 1,
        }
    }
    s.len()
}

fn wipe(out: &mut [u8], from: usize, to: usize) {
    let to = to.min(out.len());
    for c in out.iter_mut().take(to).skip(from) {
        if *c != b'\n' {
            *c = b' ';
        }
    }
}

/// `Some(n)` when `rest` opens a raw string `r` + n `#` + `"`.
fn raw_hashes(rest: &[u8]) -> Option<usize> {
    let n = rest[1..].iter().take_while(|&&c| c == b'#').count();
    (rest.get(1 + n) == Some(&b'"')).then_some(n)
}

/// The byte after the closing `'` of a char literal opening at `i`; `None` for a lifetime.
fn char_literal_end(s: &[u8], i: usize) -> Option<usize> {
    let first = *s.get(i + 1)?;
    if first == b'\\' {
        return find(s, b"'", i + 3).filter(|&e| e - i <= 12).map(|e| e + 1);
    }
    let len = match first {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    };
    (s.get(i + 1 + len) == Some(&b'\'')).then_some(i + 2 + len)
}

#[cfg(test)]
mod tests {
    use super::{held_regions, keychain_calls_under, regions_containing};

    const LOCK: &str = "bound.lock().await";

    fn flagged(src: &str) -> bool {
        !regions_containing(src, LOCK, "secrets::").is_empty()
    }

    #[test]
    fn a_named_guard_is_held_to_the_end_of_its_block() {
        assert!(flagged("fn f() { let mut bound = deps.bound.lock().await; if x { crate::secrets::get(); } }"));
        assert!(!flagged("fn f() { let v = { let bound = deps.bound.lock().await; bound.x }; crate::secrets::get(); }"));
    }

    #[test]
    fn a_temporary_guard_ends_with_its_statement() {
        assert!(!flagged("fn f() { let x = deps.bound.lock().await.clone(); crate::secrets::get(); }"));
        assert!(!flagged("fn f() { *deps.bound.lock().await = Some(fresh); secrets::forget(); }"));
        assert!(flagged("fn f() { let x = g(deps.bound.lock().await.as_ref().map(|b| secrets::get(b))); }"));
        assert!(flagged("fn f() { let x = g(deps.bound.lock().await.len()).then(secrets::get()); }"));
        assert!(!flagged("fn f() { g(deps.bound.lock().await.len()); secrets::get(); }"));
        let tail = "fn f() -> X { deps.bound.lock().await.take() }\nfn g() { secrets::get(); }";
        assert!(!flagged(tail));
    }

    #[test]
    fn an_if_let_or_match_head_holds_the_guard_through_the_block() {
        assert!(flagged("fn f() { if let Some(b) = deps.bound.lock().await.as_mut() { secrets::set(b); } }"));
        assert!(flagged("fn f() { if let Some(b) = deps.bound.lock().await.as_mut() { } else { secrets::set(); } }"));
        assert!(flagged("fn f() { match deps.bound.lock().await.as_ref() { Some(b) => secrets::set(b), None => {} } }"));
        assert!(flagged("fn f() { while let Some(b) = deps.bound.lock().await.take() { secrets::set(b); } }"));
        assert!(!flagged("fn f() { if let Some(b) = deps.bound.lock().await.as_mut() { b.x = 1; } secrets::set(); }"));
    }

    #[test]
    fn a_plain_if_condition_drops_the_guard_before_the_body() {
        assert!(!flagged("fn f() { if deps.bound.lock().await.is_some() { secrets::forget(); } }"));
        assert!(!flagged("fn f() { if same(deps.bound.lock().await.as_ref(), &c) { secrets::forget(); } }"));
    }

    #[test]
    fn comments_strings_and_chars_are_ignored() {
        let src = "fn f() { let bound = deps.bound.lock().await; let s = \"}\"; let c = '}'; }\n\
                   fn g() { crate::secrets::get(); }";
        assert!(!flagged(src));
        assert!(!flagged("fn f() { let bound = deps.bound.lock().await; // crate::secrets::get()\n}"));
        assert!(!flagged("fn f() { let bound = deps.bound.lock().await; let s = r#\"secrets::\"#; }"));
        assert!(held_regions("// deps.bound.lock().await;\nfn f<'a>(x: &'a str) {}", LOCK).is_empty());
    }

    #[test]
    fn a_split_chain_nested_comment_and_byte_raw_string_are_handled() {
        assert!(flagged("fn f() { let bound = state\n        .bound\n        .lock()\n        .await;\n secrets::get(); }"));
        assert!(!flagged("fn f() { let bound = deps.bound.lock().await; /* a /* } */ } */ }\nfn g() { secrets::get(); }"));
        assert!(!flagged("fn f() { let bound = deps.bound.lock().await; let b = br\"}\"; }\nfn g() { secrets::get(); }"));
    }

    #[test]
    fn the_session_store_wrappers_count_as_keychain_calls() {
        let src = "fn f() { let bound = deps.bound.lock().await; session_store::persist_if_still_bound(&x, c).await; }";
        assert_eq!(keychain_calls_under(src, LOCK).len(), 1);
        let src = "fn f() { *deps.bound.lock().await = None; session_store::forget().await; }";
        assert!(keychain_calls_under(src, LOCK).is_empty());
    }

    #[test]
    fn regions_carry_the_line_of_the_lock() {
        let held = held_regions("fn f() {\n    let bound = deps.bound.lock().await;\n}\n", LOCK);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].line, 2);
    }
}
