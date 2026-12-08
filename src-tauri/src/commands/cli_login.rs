//! What the Claude and Codex account sign-ins share: reading the CLI's output,
//! finding the CLI, and starting / stopping it.
//!
//! The output is read the same way on every OS (CRLF, `\r` redraws, CSI colours,
//! OSC 8 links ended by BEL or ST), so the reading logic has no `cfg` and its
//! tests run on every CI leg. The only OS switch is at the spawn edge
//! ([`hide_console`]).

use crate::procs::dev_servers::strip_ansi;
use crate::procs::CliTree;
use crate::runs::codex_bin::find_on_path_with;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// One output line without colours, cursor moves or line-ending noise. The
/// trailing `\r` goes first: `strip_ansi` keeps the text after the last `\r`,
/// which for `url\r` would be nothing.
pub(crate) fn clean_line(raw: &str) -> String {
    strip_ansi(raw.trim_end_matches('\r')).trim().to_string()
}

/// The first non-empty target of an OSC 8 link (`ESC ] 8 ; params ; URI`, ended
/// by BEL or `ESC \`). The closing `ESC ] 8 ; ; BEL` has an empty target.
fn osc8_target(raw: &str) -> Option<&str> {
    let mut rest = raw;
    while let Some(start) = rest.find("\x1b]8;") {
        rest = &rest[start + 4..];
        let end = rest.find(['\x07', '\x1b'])?;
        let (body, tail) = rest.split_at(end);
        rest = tail;
        if let Some((_, uri)) = body.split_once(';') {
            if !uri.is_empty() {
                return Some(uri);
            }
        }
    }
    None
}

fn https_only(s: &str) -> Option<String> {
    let ok = s.starts_with("https://") && s.len() > "https://".len() && !s.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| s.to_string())
}

/// The https link a line offers. With an OSC 8 link the target decides (a click
/// opens the target, so visible text that differs is ignored); otherwise the
/// whole cleaned line must be one https URL.
pub(crate) fn https_url(raw: &str) -> Option<String> {
    match osc8_target(raw) {
        Some(target) => https_only(target),
        None => https_only(&clean_line(raw)),
    }
}

/// One line of `claude auth login` output, as the UI needs it.
#[derive(Debug, PartialEq)]
pub(crate) enum ClaudeLine {
    /// The manual sign-in page, for a browser that can't reach the localhost callback.
    Url(String),
    /// Anything else worth showing, with sign-in codes hidden.
    Text(String),
}

/// The prompt has no newline, so the next text on the stream is glued to it.
const PASTE_PROMPT: &str = "paste code here if prompted >";
/// "If the browser didn't open, visit:" and "Sign in at:", each followed by the URL.
const URL_MARKERS: [&str; 2] = ["visit:", "sign in at:"];

fn strip_prompt(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        match text.get(..PASTE_PROMPT.len()) {
            Some(head) if head.eq_ignore_ascii_case(PASTE_PROMPT) => text = &text[PASTE_PROMPT.len()..],
            _ => return text,
        }
    }
}

/// The text after a URL marker, trimmed. ASCII lower-casing keeps byte offsets.
fn after_marker(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    URL_MARKERS
        .iter()
        .find_map(|m| lower.find(m).map(|i| text[i + m.len()..].trim()))
}

/// Reads one `claude auth login` stream line by line. The CLI writes the URL on
/// the line after its marker (CLI 2.1.x, wrapped in an OSC 8 link) or, in older
/// versions, on the marker line itself. One parser per stream: marker and URL
/// come from a single write, so they never land on different streams.
#[derive(Default)]
pub(crate) struct ClaudeLoginParser {
    url_next: bool,
}

impl ClaudeLoginParser {
    pub(crate) fn line(&mut self, raw: &str) -> Option<ClaudeLine> {
        let cleaned = clean_line(raw);
        let text = strip_prompt(&cleaned);
        if text.is_empty() && osc8_target(raw).is_none() {
            // A blank line between the marker and the URL keeps waiting.
            return None;
        }
        if let Some(rest) = after_marker(text) {
            if rest.is_empty() {
                self.url_next = true;
                return None;
            }
            let url = osc8_target(raw).map_or_else(|| rest.split_whitespace().next().and_then(https_only), https_only);
            if let Some(url) = url {
                return Some(ClaudeLine::Url(url));
            }
        } else if std::mem::take(&mut self.url_next) {
            if let Some(url) = https_url(raw) {
                return Some(ClaudeLine::Url(url));
            }
        }
        (!text.is_empty()).then(|| ClaudeLine::Text(redact_codes(text)))
    }
}

/// A word shaped like the `code#state` the sign-in page shows: two runs of at
/// least 16 URL-safe characters around one `#`. A URL with a `#fragment` has
/// `:` and `/`, so it never matches.
fn is_sign_in_code(word: &str) -> bool {
    let part = |s: &str| s.len() >= 16 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    word.split_once('#').is_some_and(|(code, state)| part(code) && part(state))
}

/// `text` with every sign-in code replaced, so a CLI message that quotes the
/// pasted code never reaches the screen or an error string. The CLI does not
/// echo a piped line; this is the second fence.
pub(crate) fn redact_codes(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let core = word.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '#')));
            if is_sign_in_code(core) {
                word.replacen(core, "[code hidden]", 1)
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why a sign-in failed, from text already redacted: the CLI writes its reason
/// to stderr and only progress to stdout, so stdout is the fallback.
pub(crate) fn failure_detail(stderr: &str, stdout: &str) -> String {
    let stderr = stderr.trim();
    if stderr.is_empty() { stdout.trim() } else { stderr }.to_string()
}

/// The program to start for a CLI setting. A path (absolute, or with a folder)
/// is used as given; a bare name is looked up on `path_var` with `exts` (PATHEXT
/// on Windows, so an npm `claude.cmd` and a native `claude.exe` are both found),
/// absolute entries only. Not found → the bare name, so the spawn error says so.
pub(crate) fn program_on_path(setting: &str, path_var: Option<&OsStr>, exts: &[String]) -> PathBuf {
    let given = Path::new(setting);
    if given.is_absolute() || given.components().count() > 1 {
        return given.to_path_buf();
    }
    path_var
        .and_then(|p| find_on_path_with(setting, p, exts))
        .unwrap_or_else(|| given.to_path_buf())
}

/// A CLI started by the GUI app would open its own console window on Windows
/// (a `.cmd` shim runs under `cmd.exe`).
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn hide_console(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Ends a sign-in CLI and its own helpers when the sign-in stops before the
/// CLI exits (cancel, timeout, screen closed). On Windows `Child::kill` ends
/// only the `cmd.exe` of a `.cmd` shim, not the `node` running the CLI, so the
/// CLI chain is walked and ended by image name. The browser the CLI opened is
/// spared: there is no job, which would hold a cold-started browser too
/// ([`CliTree`]). A no-op elsewhere, where `kill_on_drop` suffices.
pub(crate) struct TreeGuard(Option<CliTree>);

impl TreeGuard {
    pub(crate) fn adopt(pid: Option<u32>) -> Self {
        Self(Some(CliTree::pin(pid)))
    }

    /// The CLI exited on its own: leave what it started (a browser opened for
    /// the sign-in) alone, as a run's leftovers are.
    pub(crate) fn exited(&mut self) {
        self.0 = None;
    }
}

impl Drop for TreeGuard {
    fn drop(&mut self) {
        if let Some(tree) = &self.0 {
            tree.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::bin_locations::{path_exts, Os};

    // Shapes from the CLI 2.1.332 probe; query strings invented.
    const URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=x&state=y";

    fn osc8(target: &str, visible: &str, st: &str) -> String {
        format!("\x1b]8;;{target}{st}{visible}\x1b]8;;{st}")
    }

    fn url(s: &str) -> Option<ClaudeLine> {
        Some(ClaudeLine::Url(s.to_string()))
    }

    fn text(s: &str) -> Option<ClaudeLine> {
        Some(ClaudeLine::Text(s.to_string()))
    }

    #[test]
    fn reads_the_current_cli_output() {
        let mut p = ClaudeLoginParser::default();
        assert_eq!(p.line("Opening browser to sign in…"), text("Opening browser to sign in…"));
        assert_eq!(p.line("If the browser didn't open, visit:"), None);
        assert_eq!(p.line(&osc8(URL, URL, "\x07")), url(URL));
        assert_eq!(p.line("Paste code here if prompted > "), None);
    }

    #[test]
    fn reads_every_url_variant() {
        let cases = [
            vec!["If the browser didn't open, visit:".to_string(), osc8(URL, URL, "\x1b\\")],
            vec!["visit:".to_string(), osc8(URL, "https://example.com/other", "\x07")],
            vec!["visit:".to_string(), format!("  \x1b[4m\x1b[36m{URL}\x1b[0m  ")],
            vec!["If the browser didn't open, visit:\r".to_string(), format!("{URL}\r")],
            vec!["visit:".to_string(), String::new(), "   \r".to_string(), URL.to_string()],
            vec!["Sign in at:".to_string(), URL.to_string()],
            vec!["SIGN IN AT:".to_string(), osc8(URL, URL, "\x07")],
        ];
        for lines in cases {
            let mut p = ClaudeLoginParser::default();
            let urls: Vec<_> = lines.iter().filter_map(|l| p.line(l)).collect();
            assert_eq!(urls, vec![ClaudeLine::Url(URL.into())], "{lines:?}");
        }
    }

    #[test]
    fn reads_the_old_same_line_format() {
        let mut p = ClaudeLoginParser::default();
        assert_eq!(
            p.line("If the browser didn't open, visit: https://claude.com/cai/oauth/authorize?code=true&x=1"),
            url("https://claude.com/cai/oauth/authorize?code=true&x=1")
        );
        assert!(!matches!(p.line("visit: javascript:alert(1)"), Some(ClaudeLine::Url(_))));
        assert_eq!(p.line(&format!("visit: {}", osc8(URL, URL, "\x07"))), url(URL));
    }

    #[test]
    fn offers_no_unsafe_or_unannounced_link() {
        let not_url = |lines: &[&str]| {
            let mut p = ClaudeLoginParser::default();
            lines.iter().filter_map(|l| p.line(l)).all(|l| !matches!(l, ClaudeLine::Url(_)))
        };
        assert!(not_url(&["visit:", "http://claude.ai/oauth/authorize"]));
        assert!(not_url(&["visit:", "javascript:alert(1)"]));
        assert!(not_url(&["visit:", &osc8("javascript:alert(1)", URL, "\x07")]));
        assert!(not_url(&["visit:", "https://"]));
        assert!(not_url(&[URL]));

        // A non-URL line after the marker is text, and the marker is used up.
        let mut p = ClaudeLoginParser::default();
        p.line("visit:");
        assert_eq!(p.line("Something else"), text("Something else"));
        assert_eq!(p.line(URL), text(URL));
    }

    #[test]
    fn keeps_cli_messages_and_drops_the_prompt() {
        let mut p = ClaudeLoginParser::default();
        let bad = "That doesn't look like the full code. Copy all of it, including the # in the middle.";
        assert_eq!(p.line(bad), text(bad));
        assert_eq!(p.line("Paste code here if prompted > Signing in…"), text("Signing in…"));
        assert_eq!(p.line("Paste code here if prompted > Paste code here if prompted > Done\r"), text("Done"));
    }

    #[test]
    fn failure_detail_prefers_stderr() {
        assert_eq!(
            failure_detail("Couldn't log in: Invalid authorization code\n", "Opening browser to sign in…\n"),
            "Couldn't log in: Invalid authorization code"
        );
        assert_eq!(failure_detail(" \n", "Opening browser to sign in…\n"), "Opening browser to sign in…");
        assert_eq!(failure_detail("", ""), "");
    }

    #[test]
    fn hides_sign_in_codes() {
        assert_eq!(
            redact_codes("Couldn't log in: bad 'AbCdEf0123456789xyz#StAtE0123456789abc'."),
            "Couldn't log in: bad '[code hidden]'."
        );
        assert_eq!(redact_codes("AbCd_f0123456789-yz#StAtE0123456789abc"), "[code hidden]");
        let kept = [
            "See https://claude.ai/docs/page#AbCdEf0123456789xyz",
            "a#b",
            "short#StAtE0123456789abc",
            "That doesn't look like the full code. Copy all of it, including the # in the middle.",
        ];
        for s in kept {
            assert_eq!(redact_codes(s), s);
        }
        let mut p = ClaudeLoginParser::default();
        assert_eq!(
            p.line("Couldn't log in: AbCdEf0123456789xyz#StAtE0123456789abc\r"),
            text("Couldn't log in: [code hidden]")
        );
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    #[test]
    fn finds_the_cli_on_path() {
        let root = std::env::temp_dir().join(format!("puppeteer_cli_login_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (npm, both, unix) = (root.join("npm"), root.join("both"), root.join("unix"));
        let cmd = touch(&npm, "claude.cmd");
        touch(&both, "claude.cmd");
        let exe = touch(&both, "claude.exe");
        let plain = touch(&unix, "claude");
        let win = path_exts(Os::Windows, None);
        let path = |dirs: &[&Path]| std::env::join_paths(dirs).unwrap();

        assert_eq!(program_on_path("claude", Some(&path(&[&npm])), &win), cmd);
        assert_eq!(program_on_path("claude", Some(&path(&[&both])), &win), exe);
        assert_eq!(program_on_path("claude", Some(&path(&[&unix])), &[String::new()]), plain);
        // A relative entry would read the working folder: skipped.
        assert_eq!(program_on_path("claude", Some(&path(&[Path::new("npm")])), &win), PathBuf::from("claude"));
        assert_eq!(program_on_path("claude", None, &win), PathBuf::from("claude"));
        assert_eq!(program_on_path("claude", Some(&path(&[&root])), &win), PathBuf::from("claude"));
        // A path setting is used as given, found or not.
        assert_eq!(program_on_path(cmd.to_str().unwrap(), Some(&path(&[&both])), &win), cmd);
        assert_eq!(program_on_path("tools/claude", Some(&path(&[&unix])), &win), PathBuf::from("tools/claude"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn https_url_reads_plain_and_linked_lines() {
        assert_eq!(https_url(&format!("  {URL}\r")).as_deref(), Some(URL));
        assert_eq!(https_url(&osc8(URL, "click here", "\x1b\\")).as_deref(), Some(URL));
        assert_eq!(https_url(&format!("open {URL}")), None);
        assert_eq!(osc8_target("\x1b]8;id=1;https://a.example/x\x07t\x1b]8;;\x07"), Some("https://a.example/x"));
        assert_eq!(osc8_target("\x1b]8;;https://a.example/x"), None);
    }
}
