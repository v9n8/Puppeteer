use super::*;
use base64::engine::general_purpose::STANDARD;

// `ssh-add -L` results copied from Win32-OpenSSH 9.5p2 (probe run 48049643017).
const ERR_CONNECT: &str = "Error connecting to agent: No such file or directory";
const NO_IDS: &str = "The agent has no identities.";
const ONE_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIQ0pm2fHvMCpPz09TJEsP9jYIQx+ruLMEJ7kbVi5164 r2-nopass\r\n";
const NOPASS_BLOB: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIQ0pm2fHvMCpPz09TJEsP9jYIQx+ruLMEJ7kbVi5164";

// ---- AC-9: ssh-agent output (FR-11) ----

#[test]
fn agent_exit_zero_without_a_pid_is_a_failure_with_a_reason() {
    let err = classify_agent_output(true, None).unwrap_err();
    assert!(err.contains("SSH_AGENT_PID"), "{err}");
}

#[test]
fn agent_exit_zero_with_a_pid_gives_the_pid() {
    assert_eq!(classify_agent_output(true, Some(4242)), Ok(4242));
}

#[test]
fn agent_nonzero_exit_is_a_failure() {
    assert!(classify_agent_output(false, Some(1)).is_err());
    assert!(classify_agent_output(false, None).is_err());
}

// ---- AC-10: availability from real ssh-add -L results (FR-1) ----

#[test]
fn service_stopped_or_disabled_is_unavailable() {
    // Disabled and Manual+Stopped gave the same: exit 2 + this stderr.
    let a = classify_list(Some(2), "", ERR_CONNECT);
    assert!(matches!(a, Availability::Unavailable(ref r) if r.contains("not running")), "{a:?}");
}

#[test]
fn running_and_empty_is_available_with_no_keys() {
    // Win32 prints this on stdout, with exit 1.
    assert_eq!(classify_list(Some(1), NO_IDS, ""), Availability::Available(Vec::new()));
}

#[test]
fn running_with_keys_lists_their_blobs_without_comments() {
    assert_eq!(
        classify_list(Some(0), ONE_KEY, ""),
        Availability::Available(vec![NOPASS_BLOB.to_string()])
    );
}

#[test]
fn git_for_windows_message_and_unknown_results_are_unavailable() {
    let git = classify_list(Some(2), "", "Could not open a connection to your authentication agent.");
    assert!(matches!(git, Availability::Unavailable(_)));
    let odd = classify_list(Some(1), "", "something else");
    assert_eq!(odd, Availability::Unavailable("unexpected ssh-add result (exit 1)".into()));
    assert!(matches!(classify_list(None, "", ""), Availability::Unavailable(_)));
}

#[test]
fn identities_skip_lines_that_are_not_keys() {
    let out = format!("{ONE_KEY}\nnot a key\nssh-rsa short\n");
    assert_eq!(parse_identities(&out), vec![NOPASS_BLOB.to_string()]);
}

// ---- AC-8: pipe values (FR-4) ----

#[test]
fn a_windows_pipe_is_written_with_forward_slashes() {
    assert_eq!(agent_value(r"\\.\pipe\openssh-ssh-agent"), "//./pipe/openssh-ssh-agent");
    assert_eq!(agent_value(r"\\.\pipe\my\agent"), "//./pipe/my/agent");
}

#[test]
fn unix_socket_paths_are_unchanged() {
    for v in ["/tmp/ssh-x/agent.1", "/Users/u/Library/Application Support/agent.sock", "//./pipe/a"] {
        assert_eq!(agent_value(v), v);
    }
}

#[test]
fn on_windows_only_a_pipe_user_agent_is_kept() {
    assert_eq!(
        user_agent_value(Some(r"\\.\pipe\openssh-ssh-agent"), true),
        Some(SERVICE_PIPE.to_string())
    );
    assert_eq!(user_agent_value(Some(r"C:\Users\u\agent.sock"), true), None);
    assert_eq!(user_agent_value(Some(""), true), None);
    assert_eq!(user_agent_value(Some("/tmp/a.sock"), false), Some("/tmp/a.sock".into()));
    assert_eq!(user_agent_value(None, false), None);
}

// ---- AC-13: the Windows plan never sets SSH_AUTH_SOCK nor a non-pipe agent ----

#[test]
fn windows_plan_pins_the_service_only_when_it_answered() {
    for (avail, user) in [(true, Some(r"C:\x.sock")), (false, Some(r"\\.\pipe\p")), (true, None), (false, None)] {
        let p = AgentPlan::decide(true, avail, user);
        assert!(!p.set_auth_sock);
        assert_eq!(p.key_agent.is_some(), avail);
        for v in p.key_agent.iter().chain(p.user_agent.iter()) {
            assert!(v.starts_with("//./pipe/"), "{v}");
        }
    }
}

#[test]
fn off_windows_the_plan_keeps_the_per_run_agent_and_the_user_socket() {
    let p = AgentPlan::decide(false, true, Some("/tmp/a.sock"));
    assert_eq!(
        p,
        AgentPlan { set_auth_sock: true, key_agent: None, user_agent: Some("/tmp/a.sock".into()) }
    );
}

// ---- AC-11: askpass name, ssh-add program ----

#[test]
fn askpass_name_per_os() {
    assert_eq!(askpass_name(true), "puppeteer-askpass.cmd");
    assert_eq!(askpass_name(false), "puppeteer-askpass");
}

#[test]
fn windows_prefers_the_system_ssh_add() {
    let sys = Path::new(r"C:\Windows").join("System32").join("OpenSSH").join("ssh-add.exe");
    assert_eq!(ssh_add_program(true, Some(r"C:\Windows"), |p| p == sys), sys);
    assert_eq!(ssh_add_program(true, Some(r"C:\Windows"), |_| false), PathBuf::from("ssh-add"));
    assert_eq!(ssh_add_program(true, None, |_| true), PathBuf::from("ssh-add"));
    assert_eq!(ssh_add_program(false, Some(r"C:\Windows"), |_| true), PathBuf::from("ssh-add"));
}

// ---- T-D4: public key from the private key file ----

fn ssh_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s);
}

/// An `openssh-key-v1` file built in code (no real key in the repo).
fn key_file(cipher: &str, nkeys: u32) -> (String, String) {
    let mut public = Vec::new();
    ssh_string(&mut public, b"ssh-ed25519");
    ssh_string(&mut public, &[7u8; 32]);
    let mut raw = b"openssh-key-v1\0".to_vec();
    ssh_string(&mut raw, cipher.as_bytes());
    ssh_string(&mut raw, if cipher == "none" { b"none" } else { b"bcrypt" });
    ssh_string(&mut raw, if cipher == "none" { b"" } else { b"0123456789abcdefghij" });
    raw.extend_from_slice(&nkeys.to_be_bytes());
    ssh_string(&mut raw, &public);
    ssh_string(&mut raw, &[9u8; 48]); // private section, opaque here
    let b64 = STANDARD.encode(&raw);
    let lines: Vec<&str> = b64.as_bytes().chunks(70).map(|c| std::str::from_utf8(c).unwrap()).collect();
    let text = format!(
        "-----BEGIN OPENSSH PRIVATE KEY-----\r\n{}\r\n-----END OPENSSH PRIVATE KEY-----\r\n",
        lines.join("\r\n")
    );
    (text, format!("ssh-ed25519 {}", STANDARD.encode(&public)))
}

#[test]
fn public_blob_is_read_from_plain_and_encrypted_key_files() {
    for cipher in ["none", "aes256-ctr"] {
        let (text, blob) = key_file(cipher, 1);
        assert_eq!(openssh_public_blob(&text), Some(blob), "{cipher}");
    }
}

#[test]
fn public_blob_is_none_for_other_formats() {
    let (text, _) = key_file("none", 2);
    assert_eq!(openssh_public_blob(&text), None);
    assert_eq!(openssh_public_blob("-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----\n"), None);
    assert_eq!(openssh_public_blob("-----BEGIN OPENSSH PRIVATE KEY-----\nb3Blbn\n-----END"), None);
    assert_eq!(openssh_public_blob(""), None);
}

// ---- FR-7: record ----

#[test]
fn record_round_trip_keeps_only_blobs() {
    let mut text = format!("{RECORD_HEADER}\n");
    text.push_str(&record_line(NOPASS_BLOB).unwrap());
    text.push_str(&record_line(&format!("{NOPASS_BLOB} a-comment")).unwrap());
    assert!(record_line(r"C:\Users\u\key").is_none());
    assert!(record_line("hunter2").is_none());
    text.push_str("garbage line\n");
    assert_eq!(parse_record(&text), vec![NOPASS_BLOB.to_string()]);
    assert!(parse_record(&format!("other header\n{NOPASS_BLOB}\n")).is_empty());
}

#[test]
fn pending_blobs_held_by_a_live_run_stay() {
    let live: HashSet<String> = ["b".to_string()].into();
    assert_eq!(pending_to_remove(&["a".into(), "b".into()], &live), vec!["a".to_string()]);
}

#[test]
fn removal_is_done_when_removed_or_absent_but_not_when_unreachable() {
    assert!(removal_done(Some(0), "Identity removed: x"));
    // Observed for a key the agent does not hold.
    assert!(removal_done(Some(1), r#"Could not remove identity "D:\k.pub": agent refused operation"#));
    assert!(!removal_done(Some(2), ERR_CONNECT));
    assert!(!removal_done(Some(1), "Bad key file x: No such file or directory"));
    assert!(!removal_done(None, ""));
}

// ---- FR-5: run-log line ----

#[test]
fn notice_names_aliases_and_the_fix_only() {
    let n = unavailable_notice(&["web".into(), "db".into()], "the OpenSSH Authentication Agent service is not running");
    assert!(n.starts_with("[stderr] "));
    assert!(n.ends_with('\n'));
    assert!(n.contains("web, db"));
    assert!(n.contains("OpenSSH Authentication Agent"));
    assert!(n.contains("Start-Service ssh-agent"));
    assert!(!n.contains('\\') && !n.contains('/'), "{n}");
}

/// S-4: the service fix only when the service is the cause.
#[test]
fn notice_gives_the_fix_for_its_reason() {
    let a = ["web".to_string()];
    let not_running = unavailable_notice(&a, SERVICE_NOT_RUNNING);
    assert!(not_running.contains("Start-Service ssh-agent"), "{not_running}");
    for reason in ["ssh-add could not be started", "unexpected ssh-add result (exit 3)", "ssh-add was stopped by a signal"] {
        let n = unavailable_notice(&a, reason);
        assert!(!n.contains("Start-Service"), "{n}");
        assert!(n.contains("OpenSSH Client") && n.contains(reason), "{n}");
    }
    let slow = unavailable_notice(&a, SSH_ADD_NO_ANSWER);
    assert!(!slow.contains("Start-Service") && slow.contains("try the run again"), "{slow}");
    for n in [not_running, slow] {
        assert!(n.starts_with("[stderr] ") && n.ends_with('\n') && n.contains("web"));
    }
}

// ---- AC-8 / AC-13 through the real config writer ----

use crate::runs::ssh_access::{build_ssh_config, MappedServer};

fn server(alias: &str, auth: &str, key: Option<&str>) -> MappedServer {
    MappedServer {
        alias: alias.into(),
        host: "203.0.113.7".into(),
        port: 22,
        username: "deploy".into(),
        auth_method: auth.into(),
        private_key_path: key.map(str::to_string),
        has_passphrase: key.is_some(),
    }
}

#[test]
fn a_pipe_agent_is_written_with_forward_slashes_in_the_config() {
    let servers = [server("k", "key", Some(r"C:\Users\u\AppData\Roaming\p\server-keys\a\k")), server("a", "agent", None)];
    let cfg = build_ssh_config(&servers, Some(r"\\.\pipe\openssh-ssh-agent"), Some(r"\\.\pipe\openssh-ssh-agent"));
    assert_eq!(cfg.matches("    IdentityAgent //./pipe/openssh-ssh-agent\n").count(), 2, "{cfg}");
    assert!(!cfg.contains(r"\.\pipe"), "{cfg}");
}

#[test]
fn the_windows_plan_writes_no_agent_that_is_not_a_pipe() {
    let servers = [server("k", "key", Some(r"C:\k")), server("a", "agent", None)];
    for avail in [true, false] {
        let p = AgentPlan::decide(true, avail, Some(r"C:\Users\u\agent.sock"));
        let cfg = build_ssh_config(&servers, p.user_agent.as_deref(), p.key_agent.as_deref());
        for line in cfg.lines().filter(|l| l.contains("IdentityAgent")) {
            assert_eq!(line, "    IdentityAgent //./pipe/openssh-ssh-agent");
        }
        assert_eq!(cfg.contains("IdentityAgent"), avail, "{cfg}");
    }
}

#[test]
fn unix_config_bytes_are_unchanged() {
    // Same inputs as before AU-30 → the same bytes (NFR-2).
    let servers = [server("k", "key", Some("/Users/u/Library/Application Support/p/k")), server("a", "agent", None)];
    let cfg = build_ssh_config(&servers, Some("/private/tmp/com.apple.launchd.x/Listeners"), Some("/Users/u/Library/Application Support/p/ssh-runs/r/agent.sock"));
    let block = |alias: &str, extra: &str| {
        format!(
            "Host {alias}\n    HostName 203.0.113.7\n    User deploy\n    Port 22\n    IdentitiesOnly yes\n    \
             StrictHostKeyChecking accept-new\n    BatchMode yes\n{extra}\n"
        )
    };
    let expected = block(
        "k",
        "    IdentityFile \"/Users/u/Library/Application Support/p/k\"\n    \
         IdentityAgent \"/Users/u/Library/Application Support/p/ssh-runs/r/agent.sock\"\n",
    ) + &block("a", "    IdentityAgent /private/tmp/com.apple.launchd.x/Listeners\n");
    assert_eq!(cfg, expected);
}

// ---- S-2: what stays pending after a sweep / prepare tried to remove ----

#[test]
fn only_blobs_whose_removal_failed_stay_pending() {
    let tried = [("a".to_string(), true), ("b".to_string(), false), ("c".to_string(), false), ("b".to_string(), false)];
    assert_eq!(still_pending(&tried), vec!["b".to_string(), "c".to_string()]);
    assert!(still_pending(&[("a".to_string(), true)]).is_empty());
}
