//! Keeps every webview on the app. A link the webview would follow to a web or mail address opens
//! in the OS default browser / mail app instead; any other scheme is refused. Registered as a
//! plugin so it covers the config window and every window the frontend creates.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime, Url};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Nav {
    Allow,
    OpenExternal,
    Block,
}

// App-served schemes (macOS / Linux form) and their Windows `http(s)://<name>.localhost` form.
// `asset:` must stay: the HTML preview iframe (FileViewer.vue) navigates through this hook on
// macOS / Linux.
const APP_SCHEMES: &[&str] = &["tauri", "asset", "ipc", "about", "data", "blob"];
const APP_HOSTS: &[&str] = &["tauri.localhost", "asset.localhost", "ipc.localhost"];

// The hook cannot tell a click from a script: a previewed HTML file (sandboxed iframe, scripts on)
// can navigate in a loop or by meta refresh. A quiet gap between opens keeps that from flooding
// the OS browser while a person's clicks, seconds apart, still go through.
const OPEN_GAP: Duration = Duration::from_secs(1);
static LAST_OPEN_ATTEMPT: Mutex<Option<Instant>> = Mutex::new(None);

/// Where a navigation may go. Pure and without `#[cfg]`, so every OS's form of the app URL is
/// tested on any machine. `dev_url` is the dev server, only passed while it serves the app.
pub(crate) fn decide(raw: &str, dev_url: Option<&Url>) -> Nav {
    // Defensive only: tauri-runtime-wry lets an unparsable URL through before calling the hook.
    let Ok(url) = Url::parse(raw) else {
        return Nav::Block;
    };
    let scheme = url.scheme();
    if APP_SCHEMES.contains(&scheme) {
        return Nav::Allow;
    }
    let web = matches!(scheme, "http" | "https");
    // Exact host, no port: `tauri.localhost.evil.com` or `tauri.localhost:8080` is not the app.
    if web && url.port().is_none() && url.host_str().is_some_and(|h| APP_HOSTS.contains(&h)) {
        return Nav::Allow;
    }
    if web && dev_url.is_some_and(|d| d.origin() == url.origin()) {
        return Nav::Allow;
    }
    if web || scheme == "mailto" {
        Nav::OpenExternal
    } else {
        Nav::Block
    }
}

/// Whether an external open may go now. `last` is the previous attempt, opened or dropped, so a
/// loop faster than the gap opens only its first URL.
pub(crate) fn may_open(now: Instant, last: Option<Instant>) -> bool {
    last.is_none_or(|l| now.saturating_duration_since(l) >= OPEN_GAP)
}

fn take_open_slot() -> bool {
    let now = Instant::now();
    let mut last = LAST_OPEN_ATTEMPT.lock().unwrap_or_else(|e| e.into_inner());
    let allowed = may_open(now, *last);
    *last = Some(now);
    allowed
}

/// What the log may say about a URL: scheme + host only (no user:pass, path, query, fragment;
/// for `mailto:` not even the address).
pub(crate) fn log_target(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(u) => match u.host_str() {
            Some(h) if !h.is_empty() && u.scheme() != "mailto" => format!("{}://{h}", u.scheme()),
            _ => format!("{}:", u.scheme()),
        },
        Err(_) => "<invalid>".into(),
    }
}

pub(crate) fn plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("nav-guard")
        .on_navigation(|webview, url| {
            // Same switch tauri uses to load devUrl (`tauri::is_dev`), not debug_assertions:
            // `tauri build --debug` serves the bundled app, so localhost:1420 is a web site there.
            let dev_url = if tauri::is_dev() { webview.config().build.dev_url.as_ref() } else { None };
            match decide(url.as_str(), dev_url) {
                Nav::Allow => true,
                Nav::OpenExternal => {
                    let dest = log_target(url.as_str());
                    if !take_open_slot() {
                        tracing::warn!(event = "nav_guard_open_throttled", %dest);
                        return false;
                    }
                    tracing::info!(event = "nav_guard_open_external", %dest);
                    // A detached spawn that needs no app state: safe on the UI thread running
                    // this hook, which holds the plugin store lock.
                    if let Err(error) = tauri_plugin_opener::open_url(url.as_str(), None::<&str>) {
                        tracing::warn!(event = "nav_guard_open_failed", %dest, %error);
                    }
                    false
                }
                Nav::Block => {
                    tracing::warn!(event = "nav_guard_blocked", dest = %log_target(url.as_str()));
                    false
                }
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::{decide, log_target, may_open, Nav, OPEN_GAP};
    use std::time::{Duration, Instant};
    use tauri::Url;

    fn check(cases: &[(&str, Option<&str>, Nav)]) {
        for (raw, dev, want) in cases {
            let dev = dev.map(|d| Url::parse(d).unwrap());
            assert_eq!(&decide(raw, dev.as_ref()), want, "{raw} (dev {dev:?})");
        }
    }

    #[test]
    fn web_links_open_outside() {
        check(&[
            ("https://github.com/o/r/pull/1", None, Nav::OpenExternal),
            ("http://example.com/x", None, Nav::OpenExternal),
            ("HTTPS://GITHUB.COM/a", None, Nav::OpenExternal),
            ("mailto:a@b.example", None, Nav::OpenExternal),
        ]);
    }

    #[test]
    fn spoofed_hosts_are_external() {
        check(&[
            ("https://tauri.localhost.evil.com/", None, Nav::OpenExternal),
            ("https://evil.com/tauri.localhost", None, Nav::OpenExternal),
            ("http://asset.localhost.evil.com/x", None, Nav::OpenExternal),
            ("http://tauri.localhost:8080/", None, Nav::OpenExternal),
            ("https://tauri.localhost:8443/x", None, Nav::OpenExternal),
            ("http://asset.localhost:1/x", None, Nav::OpenExternal),
            ("http://ipc.localhost:9000/x", None, Nav::OpenExternal),
        ]);
    }

    #[test]
    fn app_urls_stay() {
        check(&[
            ("tauri://localhost/", None, Nav::Allow),
            ("tauri://localhost/index.html#/runs/1", None, Nav::Allow),
            ("http://tauri.localhost/", None, Nav::Allow),
            ("https://tauri.localhost/x", None, Nav::Allow),
            ("asset://localhost/%2FUsers%2Fa%2Fi.html", None, Nav::Allow),
            ("http://asset.localhost/x", None, Nav::Allow),
            ("ipc://localhost/plugin%3Aopener%7Copen_url", None, Nav::Allow),
            ("http://ipc.localhost/x", None, Nav::Allow),
            ("about:blank", None, Nav::Allow),
            ("about:srcdoc", None, Nav::Allow),
            ("data:text/html,hi", None, Nav::Allow),
            ("blob:tauri://localhost/0b7c1d2e", None, Nav::Allow),
        ]);
    }

    #[test]
    fn dev_url_stays_in_dev() {
        let dev = Some("http://localhost:1420");
        check(&[
            ("http://localhost:1420/", dev, Nav::Allow),
            ("http://localhost:1420/#/settings", dev, Nav::Allow),
        ]);
    }

    #[test]
    fn dev_url_is_external_in_release() {
        check(&[
            ("http://localhost:1420/", None, Nav::OpenExternal),
            ("http://localhost:3000/", Some("http://localhost:1420"), Nav::OpenExternal),
        ]);
    }

    #[test]
    fn other_schemes_blocked() {
        check(&[
            ("file:///etc/passwd", None, Nav::Block),
            ("javascript:alert(1)", None, Nav::Block),
            ("vscode://file/x", None, Nav::Block),
            ("ftp://h/x", None, Nav::Block),
            ("tel:123", None, Nav::Block),
        ]);
    }

    #[test]
    fn invalid_is_blocked() {
        check(&[("", None, Nav::Block), ("not a url", None, Nav::Block), ("http://[::1", None, Nav::Block)]);
    }

    #[test]
    fn external_opens_need_a_quiet_gap() {
        let t0 = Instant::now();
        assert!(may_open(t0, None));
        assert!(may_open(t0 + OPEN_GAP, Some(t0)));
        assert!(may_open(t0 + Duration::from_secs(5), Some(t0)));
        assert!(!may_open(t0, Some(t0)));
        assert!(!may_open(t0 + Duration::from_millis(300), Some(t0)));
        assert!(!may_open(t0 + OPEN_GAP - Duration::from_millis(1), Some(t0)));
        // A clock that reads earlier than the last attempt counts as no gap.
        assert!(!may_open(t0, Some(t0 + Duration::from_millis(10))));
    }

    #[test]
    fn log_shows_scheme_and_host_only() {
        let cases = [
            ("https://user:pw@github.com/o/r?token=abc#f", "https://github.com"),
            ("mailto:a@b.example", "mailto:"),
            ("file:///Users/x/secret", "file:"),
            ("javascript:alert(document.cookie)", "javascript:"),
            ("not a url", "<invalid>"),
        ];
        for (raw, want) in cases {
            let got = log_target(raw);
            assert_eq!(got, want, "{raw}");
            for secret in ["token", "pw", "/o/r", "a@b", "secret", "cookie"] {
                assert!(!got.contains(secret), "{raw} leaks {secret} in {got}");
            }
        }
    }
}
