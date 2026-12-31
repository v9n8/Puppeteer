//! Why a server connection test failed: a stable code (the UI explains it and suggests a fix by
//! code), the redacted end of ssh's stderr, and the write of the outcome to the server row.

use super::vps_servers::{TestConnectionResult, VpsServer};
use crate::db::Db;
use crate::runs::ssh_access::probe_agent::ProbeAgentError;
use crate::runs::transcript::redact;

/// Every code the UI knows (kept in step with the classifier by the tests below).
#[cfg(test)]
const CODES: [&str; 10] = [
    "dns",
    "refused",
    "timeout",
    "auth",
    "host_key_changed",
    "key_unreadable",
    "passphrase",
    "agent_unavailable",
    "ssh_missing",
    "unknown",
];

/// OpenSSH stderr phrases by code, highest priority first. A rule matches when one line holds
/// every phrase of one of its sets. Priority beats line order: one stderr often holds a cause and
/// its consequence (`Load key "…": invalid format` then `Permission denied (publickey)` is a key
/// problem, not a wrong user). English only: a localised ssh falls to `unknown`, and the detail
/// still shows its message.
const STDERR_RULES: &[(&str, &[&[&str]])] = &[
    ("host_key_changed", &[&["REMOTE HOST IDENTIFICATION HAS CHANGED"], &["Host key verification failed"]]),
    (
        "key_unreadable",
        &[
            &["Load key", "invalid format"],
            &["Load key", "bad permissions"],
            &["Load key", "No such file"],
            &["Load key", "Permission denied"],
            // A missing `-i` file is only a warning; the "Permission denied" that follows is its effect.
            &["Identity file", "not accessible"],
        ],
    ),
    ("dns", &[&["Could not resolve hostname"]]),
    ("refused", &[&["Connection refused"]]),
    (
        "timeout",
        &[
            &["Operation timed out"],
            &["Connection timed out"],
            &["No route to host"],
            &["Network is unreachable"],
            &["Host is down"],
        ],
    ),
    ("auth", &[&["Permission denied"]]),
];

/// The most of ssh's stderr kept, in bytes: the tail, where ssh puts its verdict.
const DETAIL_MAX_BYTES: usize = 2048;
/// The stderr tail redacted before the cut: bounds the work on a long banner. Redacting first
/// means the cut can never leave half a secret that the redactor no longer recognises.
const DETAIL_WINDOW_BYTES: usize = 16 * 1024;

/// The ssh step's failure code. `_exit_code` is part of the contract but no rule needs it yet:
/// ssh exits 255 for every error of its own, so the code comes from its stderr.
pub(crate) fn classify_ssh_failure(
    _exit_code: Option<i32>,
    stderr: &str,
    timed_out: bool,
    spawn_error: Option<std::io::ErrorKind>,
) -> &'static str {
    if let Some(kind) = spawn_error {
        return if kind == std::io::ErrorKind::NotFound { "ssh_missing" } else { "unknown" };
    }
    if timed_out {
        return "timeout";
    }
    STDERR_RULES
        .iter()
        .find(|(_, sets)| stderr.lines().any(|line| sets.iter().any(|set| set.iter().all(|p| line.contains(p)))))
        .map_or("unknown", |(code, _)| *code)
}

/// The code for a failed key step of the probe, from its typed error: ssh-add's stderr is
/// discarded on purpose, so there is no text to match. `TimedOut` is the local agent or
/// `ssh-add` hanging, not the network, so it is not `timeout`.
pub(crate) fn agent_failure_code(e: &ProbeAgentError) -> &'static str {
    match e {
        ProbeAgentError::KeyNotLoaded(_) => "passphrase",
        ProbeAgentError::NoDataDir
        | ProbeAgentError::AgentUnavailable
        | ProbeAgentError::ServiceUnavailable
        | ProbeAgentError::TimedOut => "agent_unavailable",
    }
}

/// What the UI may show of ssh's stderr: terminal escapes and control characters dropped except
/// `\n` (a tab reads as a space), redacted, at most the last [`DETAIL_MAX_BYTES`]. `None` when
/// nothing is left. Escapes and controls go first: a colour code or a `\0` inside a token would
/// hide it from the redactor, and dropping only the `ESC` would leave `[1m` splitting the token.
pub(crate) fn failure_detail(stderr: &str) -> Option<String> {
    let clean: String = strip_escapes(tail(stderr, DETAIL_WINDOW_BYTES))
        .chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            '\n' => Some('\n'),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let red = redact(&clean);
    let red = red.trim();
    (!red.is_empty()).then(|| tail(red, DETAIL_MAX_BYTES).to_string())
}

/// `s` without ECMA-48 escape sequences, in one pass: CSI (`ESC [`, parameters, intermediates,
/// one final byte), OSC (`ESC ]` up to BEL or `ESC \\`, or the end) and the short `ESC`
/// sequences with an intermediate (`ESC ( B`). Any other `ESC` is left for the control filter,
/// which drops only the `ESC`: eating the char after it could cut a secret's name.
fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('[') => {
                it.next();
                while it.next_if(|c| ('0'..='?').contains(c)).is_some() {}
                while it.next_if(|c| (' '..='/').contains(c)).is_some() {}
                it.next_if(|c| ('@'..='~').contains(c));
            }
            Some(']') => {
                it.next();
                while let Some(c) = it.next() {
                    if c == '\x07' || (c == '\x1b' && it.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            Some('!'..='/') => {
                while it.next_if(|c| ('!'..='/').contains(c)).is_some() {}
                it.next_if(|c| ('0'..='~').contains(c));
            }
            _ => out.push(c),
        }
    }
    out
}

/// The last `max` bytes of `s` at most, starting on a char boundary.
fn tail(s: &str, max: usize) -> &str {
    let mut start = s.len().saturating_sub(max);
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

impl TestConnectionResult {
    pub(crate) fn passed() -> Self {
        Self { ok: true, message: "Connection succeeded".into(), code: None, detail: None }
    }

    pub(crate) fn failed(message: impl Into<String>, code: &str, detail: Option<String>) -> Self {
        Self { ok: false, message: message.into(), code: Some(code.into()), detail }
    }
}

/// Writes the outcome to the server row in one UPDATE (a pass clears the stored reason). A failed
/// write is logged and the result still returned: the user must see the outcome even when the
/// DB is busy. The row is only written while it still points at the target `server` held when the
/// probe started: an edit meanwhile cleared the old reason, and a late result would describe a
/// host the server no longer has.
pub(crate) async fn save_test_result(db: &Db, server: &VpsServer, result: TestConnectionResult) -> TestConnectionResult {
    let status = if result.ok { "online" } else { "offline" };
    let written = sqlx::query(
        "UPDATE servers SET status = ?, last_checked_at = ?, last_error_code = ?, last_error_detail = ? \
         WHERE id = ? AND host = ? AND port = ? AND username = ? AND auth_method = ? AND private_key_path IS ?",
    )
    .bind(status)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(&result.code)
    .bind(&result.detail)
    .bind(&server.id)
    .bind(&server.host)
    .bind(server.port)
    .bind(&server.username)
    .bind(&server.auth_method)
    .bind(&server.private_key_path)
    .execute(db)
    .await;
    if let Err(e) = written {
        tracing::warn!(event = "server_test_result_write_failed", server_id = %server.id, error = %e);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::ssh_access::KeyLoadError;
    use sqlx::Row;
    use std::io::ErrorKind;

    const HOST_KEY_BLOCK: &str = "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\n\
        @    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n\
        @@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\n\
        IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\n\
        Host key for 1.2.3.4 has changed and you have requested strict checking.\n\
        Host key verification failed.\n";

    fn code_of(stderr: &str) -> &'static str {
        classify_ssh_failure(Some(255), stderr, false, None)
    }

    #[test]
    fn each_code_has_a_real_stderr_sample() {
        let samples: &[(&str, &str)] = &[
            ("ssh: Could not resolve hostname nope.invalid: nodename nor servname provided, or not known\r\n", "dns"),
            ("ssh: Could not resolve hostname nope.invalid: Name or service not known\n", "dns"),
            ("ssh: connect to host 10.0.0.1 port 2222: Connection refused\n", "refused"),
            ("ssh: connect to host 10.0.0.1 port 22: Operation timed out\n", "timeout"),
            ("ssh: connect to host 10.0.0.1 port 22: Connection timed out\n", "timeout"),
            ("ssh: connect to host 10.0.0.1 port 22: No route to host\n", "timeout"),
            ("ssh: connect to host 10.0.0.1 port 22: Network is unreachable\n", "timeout"),
            ("ssh: connect to host 10.0.0.1 port 22: Host is down\n", "timeout"),
            ("root@1.2.3.4: Permission denied (publickey,password).\n", "auth"),
            (HOST_KEY_BLOCK, "host_key_changed"),
            ("Host key verification failed.\n", "host_key_changed"),
            ("Load key \"/k\": invalid format\n", "key_unreadable"),
            ("Load key \"/k\": bad permissions\n", "key_unreadable"),
            ("Load key \"/k\": No such file or directory\n", "key_unreadable"),
            ("Load key \"/k\": Permission denied\n", "key_unreadable"),
            ("Warning: Identity file /k not accessible: No such file or directory.\n", "key_unreadable"),
            ("Connexion refusée\n", "unknown"),
        ];
        for (stderr, want) in samples {
            assert_eq!(code_of(stderr), *want, "{stderr:?}");
        }
        assert_eq!(classify_ssh_failure(None, "", false, Some(ErrorKind::NotFound)), "ssh_missing");
        assert_eq!(classify_ssh_failure(None, "", false, Some(ErrorKind::PermissionDenied)), "unknown");
        assert_eq!(classify_ssh_failure(None, "", true, None), "timeout");

        // Every code but the key step's two (typed, see below) comes from some ssh signal.
        let mut seen: Vec<&str> = samples.iter().map(|(_, c)| *c).collect();
        seen.push("ssh_missing");
        for code in CODES.iter().filter(|c| !["passphrase", "agent_unavailable"].contains(c)) {
            assert!(seen.contains(code), "no sample gives {code}");
        }
    }

    #[test]
    fn agent_step_failures_map_without_text() {
        for (e, want) in [
            (ProbeAgentError::NoDataDir, "agent_unavailable"),
            (ProbeAgentError::AgentUnavailable, "agent_unavailable"),
            (ProbeAgentError::ServiceUnavailable, "agent_unavailable"),
            (ProbeAgentError::TimedOut, "agent_unavailable"),
            (ProbeAgentError::KeyNotLoaded(KeyLoadError::NoStoredPassphrase), "passphrase"),
            (ProbeAgentError::KeyNotLoaded(KeyLoadError::AskpassMissing), "passphrase"),
            (ProbeAgentError::KeyNotLoaded(KeyLoadError::Rejected), "passphrase"),
        ] {
            assert_eq!(agent_failure_code(&e), want, "{e:?}");
            assert!(CODES.contains(&want));
        }
    }

    #[test]
    fn empty_stderr_and_exit_255_is_unknown() {
        assert_eq!(classify_ssh_failure(Some(255), "", false, None), "unknown");
        assert_eq!(classify_ssh_failure(Some(0), "", false, None), "unknown", "exit 0 without the marker");
        assert_eq!(code_of("Welcome! access Permission denied to /foo\nssh: connect to host h port 22: Connection refused\n"), "refused");
    }

    /// Pattern order wins over line order: one stderr often holds a cause and its consequence.
    #[test]
    fn key_problem_wins_over_permission_denied() {
        let pairs: &[(&str, &str, &str)] = &[
            ("Load key \"/k\": invalid format", "root@h: Permission denied (publickey).", "key_unreadable"),
            (HOST_KEY_BLOCK, "root@h: Permission denied (publickey).", "host_key_changed"),
            (HOST_KEY_BLOCK, "ssh: connect to host h port 22: Connection refused", "host_key_changed"),
            ("Load key \"/k\": invalid format", "ssh: Could not resolve hostname h: not known", "key_unreadable"),
            ("ssh: Could not resolve hostname h: not known", "ssh: connect to host h port 22: No route to host", "dns"),
            ("ssh: connect to host h port 22: Connection refused", "root@h: Permission denied (publickey).", "refused"),
            ("ssh: connect to host h port 22: Connection timed out", "root@h: Permission denied (publickey).", "timeout"),
        ];
        for (a, b, want) in pairs {
            assert_eq!(code_of(&format!("{a}\n{b}\n")), *want, "{a} / {b}");
            assert_eq!(code_of(&format!("{b}\n{a}\n")), *want, "{b} / {a}");
        }
        // The process signals beat any text.
        assert_eq!(classify_ssh_failure(Some(255), "root@h: Permission denied", true, None), "timeout");
        assert_eq!(classify_ssh_failure(None, "", true, Some(ErrorKind::NotFound)), "ssh_missing");
    }

    #[test]
    fn detail_is_redacted_cut_and_clean() {
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let stderr = format!(
            "{}\r\nbell\x07 \x1b[31mred\x1b[0m\ttab\0nul\u{85}\nuse {token} or password=hunter2\r\nroot@1.2.3.4: Permission denied (publickey).\r\n",
            "x".repeat(5000)
        );
        let d = failure_detail(&stderr).expect("detail");
        assert!(d.len() <= 2048, "{} bytes", d.len());
        assert!(!d.chars().any(|c| c.is_control() && c != '\n'), "{d:?}");
        assert!(d.contains("[redacted]"), "{d}");
        assert!(!d.contains("hunter2") && !d.contains(&token[4..]), "{d}");
        assert!(d.contains(" red tab"), "tab is a space, colour codes dropped: {d}");
        assert!(d.ends_with("root@1.2.3.4: Permission denied (publickey)."), "keeps the last line: {d}");

        // A control char inside a secret must not hide it from the redactor.
        let split_token = format!("use ghp_a1B2\0{}\n", "a1B2".repeat(8));
        let d = failure_detail(&split_token).expect("detail");
        assert!(d.contains("[redacted]") && !d.contains("a1B2a1B2"), "{d}");
        let split_pem = "-----BEGIN\0 OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
        let d = failure_detail(split_pem).expect("detail");
        assert!(d.contains("[redacted private key]") && !d.contains("b3BlbnNzaC1rZXktdjEAAAAA"), "{d}");

        // A terminal escape inside a secret must not hide it either: `ESC [1m` would leave `[1m`.
        let d = failure_detail("use pass\x1b[1mword=hunter2\x1b(B\x1b[38;5;1m\x1b[0m").expect("detail");
        assert_eq!(d, "use password=[redacted]");
        let split_ghp = format!("use \x1b[31mghp_a1B2\x1b]8;;\x1b\\{}\x1b[0m\n", "a1B2".repeat(8));
        let d = failure_detail(&split_ghp).expect("detail");
        assert!(d.contains("[redacted]") && !d.contains("a1B2a1B2"), "{d}");
        // A lone `ESC` drops alone, so the text around it is glued back for the redactor.
        for split in ["pass\x1bword=hunter2", "password\x1b=hunter2"] {
            assert_eq!(failure_detail(split).as_deref(), Some("password=[redacted]"), "{split:?}");
        }
        for pem in [" OPENSSH \x1bPRIVATE KEY", "\x1b OPENSSH PRIVATE KEY"] {
            let d = failure_detail(&format!("-----BEGIN{pem}-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n")).expect("detail");
            assert!(d.contains("[redacted private key]") && !d.contains("b3BlbnNzaC1rZXktdjEAAAAA"), "{d}");
        }
        assert_eq!(failure_detail("\x1bé").as_deref(), Some("é"));
        assert_eq!(failure_detail("ok \x1b]52;c;c2VjcmV0").as_deref(), Some("ok"), "an unterminated OSC drops the rest");

        for empty in ["", "\r\n", "  \n\t", "\x1b", "\x07\0", "\x1b[31m\x1b[0m", "\x1b]0;title\x07"] {
            assert_eq!(failure_detail(empty), None, "{empty:?}");
        }
        assert_eq!(
            failure_detail("ssh: connect to host h port 22: Connection refused\r\n").as_deref(),
            Some("ssh: connect to host h port 22: Connection refused")
        );
    }

    /// "≤ 2 KB" is bytes, cut on a char boundary from the end.
    #[test]
    fn detail_cut_is_bytes_on_a_char_boundary() {
        for unit in ["é", "日本語", "🙂"] {
            let d = failure_detail(&unit.repeat(9000)).expect("detail");
            assert!(d.len() <= 2048 && d.len() > 2040, "{unit}: {} bytes", d.len());
            assert!(d.chars().all(|c| unit.contains(c)), "{unit}: no broken char");
        }
        let d = failure_detail(&format!("{}\nend password=hunter2", "A".repeat(10_000_000))).expect("detail");
        assert!(d.len() <= 2048 && d.ends_with("end password=[redacted]"), "{}", &d[d.len() - 40..]);
    }

    /// The probe reads stderr with `from_utf8_lossy`: broken bytes still classify and show.
    #[test]
    fn non_utf8_stderr_is_classified_and_shown() {
        let stderr = String::from_utf8_lossy(b"root@h: Permission denied \xff\xfe (publickey).\r\n");
        assert_eq!(code_of(&stderr), "auth");
        let d = failure_detail(&stderr).expect("detail");
        assert_eq!(d, "root@h: Permission denied \u{FFFD}\u{FFFD} (publickey).");
    }

    #[test]
    fn detail_keeps_host_names() {
        for line in [
            "ssh: connect to host db.example.com port 22: Connection refused",
            "root@1.2.3.4: Permission denied (publickey).",
            "ssh: Could not resolve hostname nope.invalid: Name or service not known",
        ] {
            assert_eq!(failure_detail(line).as_deref(), Some(line));
        }
    }

    async fn db_with_failed_server() -> Db {
        let db = crate::db::test_support::memory_db().await;
        sqlx::query(
            "INSERT INTO servers (id, label, host, port, username, auth_method, created_at, status, \
             last_checked_at, last_error_code, last_error_detail) \
             VALUES ('v1', 'prod', 'example.com', 22, 'root', 'agent', 'c', 'offline', 'old', 'dns', 'old detail')",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn stored(db: &Db) -> (String, String, Option<String>, Option<String>) {
        let row = sqlx::query("SELECT status, last_checked_at, last_error_code, last_error_detail FROM servers WHERE id = 'v1'")
            .fetch_one(db)
            .await
            .unwrap();
        (row.get(0), row.get(1), row.get(2), row.get(3))
    }

    /// The server as `db_with_failed_server` stores it, read before the probe.
    fn probed(id: &str) -> VpsServer {
        VpsServer {
            id: id.into(),
            label: "prod".into(),
            host: "example.com".into(),
            port: 22,
            username: "root".into(),
            auth_method: "agent".into(),
            private_key_path: None,
            tags: None,
            status: Some("offline".into()),
            last_checked_at: Some("old".into()),
            last_error_code: Some("dns".into()),
            last_error_detail: Some("old detail".into()),
            has_passphrase: false,
            created_at: "c".into(),
            protected: false,
        }
    }

    #[tokio::test]
    async fn saving_a_pass_clears_the_stored_error() {
        let db = db_with_failed_server().await;
        let got = save_test_result(&db, &probed("v1"), TestConnectionResult::passed()).await;
        assert!(got.ok && got.code.is_none() && got.detail.is_none());
        let (status, checked, code, detail) = stored(&db).await;
        assert_eq!((status.as_str(), code, detail), ("online", None, None));
        assert_ne!(checked, "old");

        let detail = "é".repeat(1024);
        save_test_result(&db, &probed("v1"), TestConnectionResult::failed("x", "auth", Some(detail.clone()))).await;
        let (status, _, code, stored_detail) = stored(&db).await;
        assert_eq!((status.as_str(), code.as_deref()), ("offline", Some("auth")));
        assert_eq!(stored_detail.as_deref(), Some(detail.as_str()), "round trip, no cut by the DB");

        save_test_result(&db, &probed("v1"), TestConnectionResult::failed("x", "unknown", None)).await;
        let (_, _, code, stored_detail) = stored(&db).await;
        assert_eq!((code.as_deref(), stored_detail), (Some("unknown"), None), "overwritten, NULL not ''");
    }

    #[tokio::test]
    async fn a_result_for_a_target_edited_meanwhile_is_dropped() {
        let db = db_with_failed_server().await;
        let untouched = ("offline".to_string(), "old".to_string(), Some("dns".to_string()), Some("old detail".to_string()));
        let edits: [(&str, fn(&mut VpsServer)); 5] = [
            ("host", |s| s.host = "old.example.com".into()),
            ("port", |s| s.port = 2222),
            ("username", |s| s.username = "admin".into()),
            ("auth_method", |s| s.auth_method = "key".into()),
            ("key path NULL vs set", |s| s.private_key_path = Some("/k".into())),
        ];
        for (what, edit) in edits {
            let mut old = probed("v1");
            edit(&mut old);
            let got = save_test_result(&db, &old, TestConnectionResult::passed()).await;
            assert!(got.ok, "{what}: the result still comes back");
            assert_eq!(stored(&db).await, untouched, "{what}: nothing written for the old target");
        }

        // Nullable key path compared both ways once the row holds one.
        sqlx::query("UPDATE servers SET auth_method = 'key', private_key_path = '/k2' WHERE id = 'v1'")
            .execute(&db)
            .await
            .unwrap();
        let mut old = probed("v1");
        old.auth_method = "key".into();
        for key in [None, Some("/k1".to_string())] {
            old.private_key_path = key.clone();
            save_test_result(&db, &old, TestConnectionResult::passed()).await;
            assert_eq!(stored(&db).await, untouched, "{key:?} vs '/k2': nothing written");
        }
        old.private_key_path = Some("/k2".into());
        save_test_result(&db, &old, TestConnectionResult::passed()).await;
        let (status, checked, code, detail) = stored(&db).await;
        assert_eq!((status.as_str(), code, detail), ("online", None, None), "same key path: written");
        assert_ne!(checked, "old");
    }

    #[tokio::test]
    async fn a_failed_write_still_returns_the_result() {
        let db = db_with_failed_server().await;
        // A server purged mid-test: nothing to update, the result still comes back.
        let got = save_test_result(&db, &probed("gone"), TestConnectionResult::failed("m", "refused", Some("d".into()))).await;
        assert_eq!((got.ok, got.message.as_str(), got.code.as_deref(), got.detail.as_deref()), (false, "m", Some("refused"), Some("d")));

        db.close().await;
        let got = save_test_result(&db, &probed("v1"), TestConnectionResult::failed("m", "auth", Some("d".into()))).await;
        assert_eq!((got.ok, got.message.as_str(), got.code.as_deref(), got.detail.as_deref()), (false, "m", Some("auth"), Some("d")));
        let src = include_str!("vps_ssh_diagnosis.rs");
        let save = &src[src.find("pub(crate) async fn save_test_result(").unwrap()..];
        let save = &save[..save.find("\n}\n").unwrap()];
        assert!(save.contains("event = \"server_test_result_write_failed\", server_id = %server.id"), "the failed write is logged");
        assert!(!save.contains("let _ ="), "the write error is not swallowed");
    }
}
