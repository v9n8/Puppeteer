use super::{clip, render_line, UiErrorReport, MAX_FIELD};

fn report(message: &str) -> UiErrorReport {
    UiErrorReport {
        source: "vue".into(),
        message: message.into(),
        stack: Some("Error: boom\n    at f (a.js:1:1)\r\n    at g (b.js:2:2)".into()),
        component: Some("RunLogPane".into()),
        info: Some("render function".into()),
        route: Some("project-run".into()),
        window: Some("main".into()),
        boundary: Some("log".into()),
    }
}

#[test]
fn clip_keeps_short_strings() {
    assert_eq!(clip("boom"), "boom");
    assert_eq!(clip(""), "");
}

#[test]
fn clip_cuts_long_strings_to_the_field_limit() {
    let long = "x".repeat(10 * 1024);
    assert_eq!(clip(&long).len(), MAX_FIELD);
}

#[test]
fn clip_cuts_multibyte_text_on_a_char_boundary() {
    // "é" is two bytes: 3000 of them (6000 B) must cut to an even length, never mid-char.
    let text = "é".repeat(3000);
    let cut = clip(&text);
    assert!(cut.len() <= MAX_FIELD);
    assert!(cut.len() > MAX_FIELD - 4);
    assert!(cut.chars().all(|c| c == 'é'));
    // Three-byte chars too.
    let text = "日".repeat(2000);
    let cut = clip(&text);
    assert!(cut.len() <= MAX_FIELD && cut.len().is_multiple_of(3));
}

#[test]
fn render_line_is_one_line_with_every_field() {
    let line = render_line(&report("first\nsecond\rthird"));
    assert!(!line.contains('\n') && !line.contains('\r'), "{line}");
    for part in [
        "source=\"vue\"",
        "message=\"first\\nsecond\\rthird\"",
        "component=\"RunLogPane\"",
        "info=\"render function\"",
        "route=\"project-run\"",
        "window=\"main\"",
        "boundary=\"log\"",
        "stack=\"Error: boom\\n    at f (a.js:1:1)\\r\\n",
    ] {
        assert!(line.contains(part), "missing {part} in {line}");
    }
}

#[test]
fn render_line_clips_every_field_and_skips_missing_ones() {
    let mut r = report(&"m".repeat(10_000));
    r.stack = Some("s".repeat(10_000));
    r.component = None;
    r.route = None;
    let line = render_line(&r);
    assert!(line.contains(&format!("message=\"{}\"", "m".repeat(MAX_FIELD))));
    assert!(!line.contains(&"m".repeat(MAX_FIELD + 1)));
    assert!(!line.contains(&"s".repeat(MAX_FIELD + 1)));
    assert!(!line.contains("component=") && !line.contains("route="), "{line}");
}

#[test]
fn log_ui_error_is_not_remote() {
    assert!(!crate::remote::command::is_allowed_action("log_ui_error"));
}

#[test]
fn report_deserializes_from_the_frontend_shape() {
    let json = r#"{"source":"rejection","message":"nope","stack":null,"component":null,"info":null,
        "route":"/odd","window":"file-1a2b","boundary":null}"#;
    let r: UiErrorReport = serde_json::from_str(json).unwrap();
    assert_eq!(r.source, "rejection");
    assert_eq!(r.route.as_deref(), Some("/odd"));
    assert!(r.stack.is_none());
}

#[test]
fn render_line_redacts_credentials_in_every_field() {
    let mut r = report("fatal: unable to access 'https://user:tok123@github.com/x'");
    r.stack = Some("Error: push\n    at p (ghp_abcdefghijklmnopqrstuvwxyz0123456789)".into());
    r.info = Some("Authorization: Bearer abcdefgh.ijkl-1234567890XYZ".into());
    let line = render_line(&r);
    for secret in ["tok123", "ghp_", "1234567890XYZ"] {
        assert!(!line.contains(secret), "{secret} left in {line}");
    }
    assert!(line.contains("https://[redacted]@github.com/x"), "{line}");
    assert!(line.contains("Bearer [redacted]"), "{line}");
}

#[test]
fn render_line_redacts_before_it_clips() {
    // Clipped first, the token would end inside its body as `ghp_abcdefghijklmno`: no digit, so
    // `redact` would no longer see a token there.
    let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let message = format!("{} {token}", "x".repeat(MAX_FIELD - 20));
    let line = render_line(&report(&message));
    assert!(!line.contains("ghp_"), "{line}");
}
