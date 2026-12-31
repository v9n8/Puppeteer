// Host-key parsing, the trust guard, and `ssh-keygen` on a temp known_hosts (never the
// user's ~/.ssh). No connection to any server: `ssh-keyscan` never runs. The shared-entry
// tests do a DNS lookup (`a.example.com`, `localhost`) whose answer does not change the outcome.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

// Throwaway public keys (public halves only).
const ED_A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPgaHbxXlr93atDyDTyobtej+rTgwIPGB41bhOqJrqFH";
const ED_B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILG/0Rc+n0Vn31WbZDxFFxlbHaH7k1cpQy9ZiCS3SvSK";
const ECDSA: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBOGyIrBeQaWPNSv0HwrGoiIrd/9KXklMhUNdoOxL98irJoO1iwFNMKtI7tkQTi3uFn5QkdMHXb/XlW7rd3XfSxw=";
const FP_A: &str = "SHA256:5nHn7iJkTiehGmEPOQAT6iFIW7s5rX67Rsik3/BL5mQ";
const FP_B: &str = "SHA256:M6O2HR5yevb6KZVOnKGPjjuK95e2YqnUxEvDkiMCvjk";
const FP_ECDSA: &str = "SHA256:EymSw0vkwoDzgnScA7q+SGXiK4YCFCmn/o/2bm7I6+o";
/// `example.com` + ED_A, hashed by `ssh-keygen -H`.
const HASHED_EXAMPLE_COM: &str = "|1|5C+u9F9m0wun8tnOhIk4uY4ObkQ=|K2akN2nc8zGX+ZsFZubpFGdM5x0= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPgaHbxXlr93atDyDTyobtej+rTgwIPGB41bhOqJrqFH";

fn kp(key_type: &str, hash: &str) -> KeyPrint {
    KeyPrint { key_type: key_type.into(), hash: hash.into() }
}

/// A temp folder holding one known_hosts file, removed on drop (also when an assert fails).
struct TempKnownHosts {
    dir: PathBuf,
    file: PathBuf,
}

impl TempKnownHosts {
    fn new(lines: &[String]) -> Self {
        let dir = std::env::temp_dir().join(format!("puppeteer-hostkey-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("known_hosts");
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        Self { dir, file }
    }

    fn hosts(&self) -> Vec<String> {
        std::fs::read_to_string(&self.file)
            .unwrap()
            .lines()
            .map(|l| l.split_whitespace().next().unwrap_or("").to_string())
            .collect()
    }
}

impl Drop for TempKnownHosts {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            eprintln!("couldn't remove {}: {e}", self.dir.display());
        }
    }
}

fn fixture() -> TempKnownHosts {
    TempKnownHosts::new(&[
        format!("example.com {ED_A}"),
        format!("[example.com]:2222 {ED_B}"),
        format!("other.org {ED_A}"),
        format!("example.com {ECDSA}"),
    ])
}

#[test]
fn target_is_bare_host_on_22_and_bracketed_otherwise() {
    assert_eq!(known_hosts_target("example.com", 22), "example.com");
    assert_eq!(known_hosts_target("example.com", 2222), "[example.com]:2222");
    assert_eq!(known_hosts_target("10.0.0.5", 2200), "[10.0.0.5]:2200");
    assert_eq!(known_hosts_target("::1", 22), "::1");
    assert_eq!(known_hosts_target("2001:db8::1", 2222), "[2001:db8::1]:2222");
    assert_eq!(known_hosts_target("h", 1), "[h]:1");
    assert_eq!(known_hosts_target("h", 65535), "[h]:65535");
    // ssh looks the lowercase name up.
    assert_eq!(known_hosts_target("Example.COM", 22), "example.com");
}

#[test]
fn host_target_refuses_option_like_pattern_and_out_of_range_values() {
    assert_eq!(host_target("Example.com", 2222).unwrap().known_hosts_name(), "[example.com]:2222");
    assert!(host_target("::1", 22).is_ok());
    for host in ["", "-oProxyCommand=x", "a b", "host\nname", "*", "a?b", "!a", "a,b", "[a]", "*.example.com"] {
        assert!(host_target(host, 22).is_err(), "{host:?}");
    }
    for port in [0, -1, 65536, 70000] {
        assert!(host_target("example.com", port).is_err(), "{port}");
    }
    assert!(host_target("example.com", 65535).is_ok());
}

#[test]
fn known_hosts_file_is_under_dot_ssh() {
    let home = Path::new("/home/x");
    assert_eq!(known_hosts_file(home), home.join(".ssh").join("known_hosts"));
}

#[test]
#[allow(non_snake_case)]
fn parses_known_fingerprints_from_keygen_dash_F() {
    let out = format!(
        "# Host example.com found: line 1 \nexample.com ED25519 {FP_A}\n\n# Host example.com found: line 4 \nexample.com ECDSA {FP_ECDSA}\n"
    );
    assert_eq!(parse_known_fingerprints(&out), vec![kp("ED25519", FP_A), kp("ECDSA", FP_ECDSA)]);
    assert!(parse_known_fingerprints("").is_empty());
    // A CA or revoked entry is not the server's own key.
    let marked = format!(
        "# Host x.corp found: line 3 CA\nx.corp ED25519 {FP_A}\n# Host x.corp found: line 4 REVOKED\nx.corp ED25519 {FP_B}\n# Host x.corp found: line 5 \nx.corp ECDSA {FP_ECDSA}\n"
    );
    assert_eq!(parse_known_fingerprints(&marked), vec![kp("ECDSA", FP_ECDSA)]);
}

#[test]
fn parses_scanned_fingerprints_from_keygen_lf() {
    let out = format!(
        "256 {FP_A} example.com (ED25519)\n256 {FP_ECDSA} example.com (ECDSA)\ngarbage line\n3072 MD5:aa:bb example.com (RSA)\n"
    );
    assert_eq!(parse_scanned_fingerprints(&out), vec![kp("ED25519", FP_A), kp("ECDSA", FP_ECDSA)]);
    // Banner comments never reach the list.
    assert!(parse_scanned_fingerprints("# example.com:22 SSH-2.0-OpenSSH_9.6\n").is_empty());
    assert!(parse_scanned_fingerprints("").is_empty());
}

#[test]
fn picks_ed25519_before_ecdsa_and_rsa() {
    let keys = vec![kp("RSA", "SHA256:r"), kp("ECDSA", "SHA256:e"), kp("ED25519", "SHA256:d")];
    assert_eq!(pick(&keys, None).map(KeyPrint::label), Some("SHA256:d (ED25519)".into()));
    let odd = vec![kp("DSA", "SHA256:x")];
    assert_eq!(pick(&odd, None).map(KeyPrint::label), Some("SHA256:x (DSA)".into()));
    assert_eq!(pick(&[], None), None);
}

#[test]
fn picks_the_known_type_first_so_old_and_new_compare_like_with_like() {
    let scanned = vec![kp("ED25519", "SHA256:d"), kp("ECDSA", "SHA256:e")];
    assert_eq!(pick(&scanned, Some("ECDSA")).map(KeyPrint::label), Some("SHA256:e (ECDSA)".into()));
    // The server no longer offers the known type: back to the preference.
    assert_eq!(pick(&scanned, Some("RSA")).map(KeyPrint::label), Some("SHA256:d (ED25519)".into()));
}

#[test]
fn expected_fingerprint_is_trimmed_and_bounded() {
    assert!(check_expected("").is_err());
    assert!(check_expected("   ").is_err());
    assert!(check_expected(&"x".repeat(129)).is_err());
    assert!(check_expected(&"x".repeat(128)).is_ok());
    assert_eq!(check_expected(" SHA256:x (ED25519) \n"), Ok("SHA256:x (ED25519)"));
    // Odd input is only compared, so it is simply a mismatch later.
    assert_eq!(check_expected("-R x"), Ok("-R x"));
}

async fn trust_outcome(expected: &str, scanned: Result<String, String>) -> (Result<(), String>, bool) {
    let removed = AtomicBool::new(false);
    let outcome = trust_with(
        expected,
        || async move { scanned },
        || async {
            removed.store(true, Ordering::SeqCst);
            Ok(())
        },
    )
    .await;
    (outcome, removed.load(Ordering::SeqCst))
}

#[tokio::test]
async fn mismatch_never_calls_remove() {
    let (outcome, removed) = trust_outcome("SHA256:A (ED25519)", Ok("SHA256:B (ED25519)".into())).await;
    assert_eq!(outcome, Err(CHANGED_AGAIN.to_string()));
    assert!(!removed);
}

#[tokio::test]
async fn scan_error_never_calls_remove() {
    let (outcome, removed) = trust_outcome("SHA256:A (ED25519)", Err("No host key received from h:22".into())).await;
    assert_eq!(outcome, Err("No host key received from h:22".to_string()));
    assert!(!removed);
}

#[tokio::test]
async fn match_calls_remove_once() {
    let (outcome, removed) = trust_outcome("SHA256:A (ED25519)", Ok("SHA256:A (ED25519)".into())).await;
    assert_eq!(outcome, Ok(()));
    assert!(removed);
}

// The tests below run the real `ssh-keygen` (CI images ship OpenSSH): a missing one fails them.

#[tokio::test]
async fn remove_known_host_drops_only_the_target_lines() {
    let kh = fixture();
    remove_known_host(&kh.file, "[example.com]:2222").await.unwrap();
    assert_eq!(kh.hosts(), ["example.com", "other.org", "example.com"]);
    remove_known_host(&kh.file, "example.com").await.unwrap();
    assert_eq!(kh.hosts(), ["other.org"]);
    // ssh-keygen keeps its own backup.
    assert!(kh.dir.join("known_hosts.old").exists());

    assert_eq!(
        pick(&known_fingerprints(&kh.file, "other.org").await.unwrap(), None).map(KeyPrint::label),
        Some(format!("{FP_A} (ED25519)"))
    );
    assert!(known_fingerprints(&kh.file, "example.com").await.unwrap().is_empty());
    // A name with no entry: nothing changes.
    remove_known_host(&kh.file, "nope.net").await.unwrap();
    assert_eq!(kh.hosts(), ["other.org"]);
    // No file yet: nothing known, nothing to remove, nothing created.
    let missing = kh.dir.join("missing");
    assert!(known_fingerprints(&missing, "other.org").await.unwrap().is_empty());
    remove_known_host(&missing, "other.org").await.unwrap();
    assert!(!missing.exists());
}

#[tokio::test]
async fn known_fingerprint_reads_bracketed_target() {
    let kh = fixture();
    let bracketed = known_fingerprints(&kh.file, "[example.com]:2222").await.unwrap();
    assert_eq!(bracketed, vec![kp("ED25519", FP_B)]);
    let both = known_fingerprints(&kh.file, "example.com").await.unwrap();
    assert_eq!(both, vec![kp("ED25519", FP_A), kp("ECDSA", FP_ECDSA)]);
}

#[tokio::test]
async fn hashed_entries_are_found_and_removed() {
    let kh = TempKnownHosts::new(&[HASHED_EXAMPLE_COM.to_string(), format!("other.org {ED_B}")]);
    assert_eq!(known_fingerprints(&kh.file, "example.com").await.unwrap(), vec![kp("ED25519", FP_A)]);
    remove_known_host(&kh.file, "example.com").await.unwrap();
    assert_eq!(kh.hosts(), ["other.org"]);
}

#[tokio::test]
async fn empty_known_hosts_knows_nothing() {
    let kh = TempKnownHosts::new(&["# only a comment".to_string()]);
    assert!(known_fingerprints(&kh.file, "example.com").await.unwrap().is_empty());
}

#[test]
fn parses_raw_found_entries_and_skips_markers() {
    let out = format!(
        "# Host example.com found: line 2 \nExample.com,10.0.0.5 {ED_A}\n# Host example.com found: line 4 REVOKED\n@revoked example.com {ED_A}\n# Host example.com found: line 3 CA\n@cert-authority *.com {ED_A}\n# Host example.com found: line 5 \n{HASHED_EXAMPLE_COM}\n"
    );
    let entries = parse_found_entries(&out);
    let hosts: Vec<(&str, &str)> = entries.iter().map(|e| (e.line.as_str(), e.hosts.as_str())).collect();
    assert_eq!(hosts, [("2", "Example.com,10.0.0.5"), ("5", "|1|5C+u9F9m0wun8tnOhIk4uY4ObkQ=|K2akN2nc8zGX+ZsFZubpFGdM5x0=")]);
    assert!(parse_found_entries("").is_empty());
    // A host called `line`: the number is the one after the last `line` word.
    let named_line = format!("# Host line found: line 7 \nline {ED_A}\n");
    assert_eq!(parse_found_entries(&named_line), vec![FoundEntry { line: "7".into(), hosts: "line".into() }]);
}

#[test]
fn an_entry_covering_other_hosts_is_foreign() {
    let entry = |hosts: &str| FoundEntry { line: "1".into(), hosts: hosts.into() };
    let name = "a.example.com";
    for own in [entry("a.example.com"), entry("A.Example.COM"), entry("|1|salt|hash"), entry("a.example.com,10.0.0.5")] {
        let own_ips = ["10.0.0.5".to_string()];
        assert!(foreign_entry(&[own], name, &own_ips).is_none());
    }
    for other in [entry("*.example.com"), entry("a.example.com,b.example.com"), entry("a.example.com,10.0.0.6"), entry("!b.example.com,a.example.com")] {
        let hosts = other.hosts.clone();
        assert!(foreign_entry(&[other], name, &["10.0.0.5".to_string()]).is_some(), "{hosts}");
    }
}

/// Trusting `target` against a temp known_hosts: the outcome and the file afterwards.
async fn remove_outcome(lines: &[String], host: &str) -> (Result<(), String>, String, String) {
    let kh = TempKnownHosts::new(lines);
    let before = std::fs::read_to_string(&kh.file).unwrap();
    let outcome = remove_this_host(&kh.file, &host_target(host, 22).unwrap()).await;
    (outcome, before, std::fs::read_to_string(&kh.file).unwrap())
}

#[tokio::test]
async fn a_wildcard_or_list_line_is_never_removed() {
    for line in [format!("*.example.com {ED_A}"), format!("a.example.com,b.example.com {ED_A}"), format!("localhost,10.9.9.9 {ED_A}")] {
        let host = if line.starts_with("localhost") { "localhost" } else { "a.example.com" };
        let (outcome, before, after) = remove_outcome(&[line.clone(), format!("other.org {ED_B}")], host).await;
        let err = outcome.unwrap_err();
        assert!(err.starts_with("known_hosts line 1 also covers other hosts"), "{line}: {err}");
        assert_eq!(before, after, "{line}");
    }
}

#[tokio::test]
async fn own_plain_hashed_and_address_lines_are_removed_and_markers_kept() {
    let (outcome, _, after) = remove_outcome(&[format!("a.example.com {ED_A}"), format!("other.org {ED_B}")], "a.example.com").await;
    assert_eq!(outcome, Ok(()));
    assert_eq!(after.lines().collect::<Vec<_>>(), [format!("other.org {ED_B}")]);

    let (outcome, _, after) = remove_outcome(&[HASHED_EXAMPLE_COM.to_string(), format!("other.org {ED_B}")], "example.com").await;
    assert_eq!(outcome, Ok(()));
    assert_eq!(after.lines().collect::<Vec<_>>(), [format!("other.org {ED_B}")]);

    let ca = format!("@cert-authority *.example.com {ED_B}");
    let (outcome, _, after) = remove_outcome(&[ca.clone(), format!("a.example.com {ED_A}")], "a.example.com").await;
    assert_eq!(outcome, Ok(()));
    assert_eq!(after.lines().collect::<Vec<_>>(), [ca]);

    // `localhost` resolves without a network: its own address may share the line.
    let ip = tokio::net::lookup_host(("localhost", 22)).await.unwrap().next().unwrap().ip();
    let (outcome, _, after) = remove_outcome(&[format!("localhost,{ip} {ED_A}"), format!("other.org {ED_B}")], "localhost").await;
    assert_eq!(outcome, Ok(()));
    assert_eq!(after.lines().collect::<Vec<_>>(), [format!("other.org {ED_B}")]);
}

#[tokio::test]
async fn a_missing_tool_says_to_install_openssh() {
    let err = run_tool(tool("puppeteer-no-such-ssh-tool"), None, KEYGEN_TIMEOUT).await.unwrap_err();
    assert_eq!(err, "puppeteer-no-such-ssh-tool not found (install the OpenSSH client)");
}

#[cfg(unix)]
#[tokio::test]
async fn a_slow_tool_is_cut_at_its_limit() {
    let mut cmd = tool("sleep");
    cmd.arg("5");
    let err = run_tool(cmd, None, Duration::from_millis(200)).await.unwrap_err();
    assert_eq!(err, "sleep timed out after 0s");
}

#[tokio::test]
async fn stdin_reaches_the_tool() {
    let mut cmd = tool("ssh-keygen");
    cmd.args(["-l", "-E", "sha256", "-f", "-"]);
    let output = run_tool(cmd, Some(format!("example.com {ED_A}\n").into_bytes()), KEYGEN_TIMEOUT).await.unwrap();
    let keys = parse_scanned_fingerprints(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(keys, vec![kp("ED25519", FP_A)]);
}

#[test]
fn host_key_pin_maps_types_and_refuses_others() {
    assert_eq!(host_key_pin(&format!("{FP_A} (ED25519)")), Ok((FP_A, "ssh-ed25519")));
    let ecdsa = "ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521";
    assert_eq!(host_key_pin(&format!("{FP_ECDSA} (ECDSA)")), Ok((FP_ECDSA, ecdsa)));
    assert_eq!(host_key_pin("SHA256:abc (RSA)"), Ok(("SHA256:abc", "rsa-sha2-512,rsa-sha2-256")));
    for label in ["SHA256:abc (DSA)", "SHA256:abc (ED25519-SK)", "SHA256:abc (ECDSA-SK)", "SHA256:abc ED25519", "SHA256: (ED25519)", "MD5:ab (RSA)", "SHA256:abc", ""] {
        assert_eq!(host_key_pin(label), Err(NOT_PINNABLE.to_string()), "{label}");
    }

    // Refused before `trust_with`, so a type that can't be pinned removes nothing.
    let src = include_str!("vps_server_host_key.rs");
    let cmd = &src[src.find("pub async fn trust_new_host_key(").unwrap()..];
    let cmd = &cmd[..cmd.find("\n}\n").unwrap()];
    assert!(cmd.find("host_key_pin(expected)?").unwrap() < cmd.find("trust_with(").unwrap(), "{cmd}");
    let check = cmd.find("keep_only_confirmed(").unwrap();
    assert!(cmd.find("run_ssh_probe(").unwrap() < check, "{cmd}");
    assert!(cmd[check..].contains("save_test_result(db.inner(), &server, result)") && !cmd.contains("let _ ="), "{cmd}");
}

fn passed() -> TestConnectionResult {
    TestConnectionResult::passed()
}

#[tokio::test]
async fn retest_keeps_the_confirmed_key() {
    let kh = TempKnownHosts::new(&[format!("[example.com]:2222 {ED_B}"), format!("other.org {ED_A}")]);
    let before = std::fs::read_to_string(&kh.file).unwrap();
    let result = keep_only_confirmed(&kh.file, "[example.com]:2222", FP_B, passed()).await;
    assert!(result.ok && result.code.is_none(), "{result:?}");
    assert_eq!(std::fs::read_to_string(&kh.file).unwrap(), before);
}

#[tokio::test]
async fn retest_drops_a_different_key_and_fails() {
    // Another type next to the confirmed key, and the confirmed type with another key.
    for lines in [vec![format!("example.com {ED_A}"), format!("example.com {ECDSA}")], vec![format!("example.com {ED_B}")]] {
        let kh = TempKnownHosts::new(&[lines, vec![format!("other.org {ED_B}")]].concat());
        let result = keep_only_confirmed(&kh.file, "example.com", FP_A, passed()).await;
        assert!(!result.ok, "{result:?}");
        assert_eq!(result.code.as_deref(), Some("host_key_changed"));
        assert_eq!(result.message, OTHER_KEY_KEPT);
        assert_eq!(kh.hosts(), ["other.org"]);
    }
}

#[tokio::test]
async fn retest_without_a_stored_key_keeps_the_result() {
    let kh = TempKnownHosts::new(&[format!("other.org {ED_A}")]);
    let result = keep_only_confirmed(&kh.file, "example.com", FP_A, passed()).await;
    assert!(result.ok, "{result:?}");
    let failed = TestConnectionResult::failed("Connection failed or host unreachable", "timeout", None);
    let result = keep_only_confirmed(&kh.file, "example.com", FP_A, failed).await;
    assert_eq!((result.message.as_str(), result.code.as_deref()), ("Connection failed or host unreachable", Some("timeout")));
    assert_eq!(kh.hosts(), ["other.org"]);
    let missing = kh.dir.join("missing");
    assert!(keep_only_confirmed(&missing, "example.com", FP_A, passed()).await.ok);
    assert!(!missing.exists());
}

/// Unreadable after the retest: whatever `accept-new` stored is dropped, never trusted.
#[cfg(unix)]
#[tokio::test]
async fn retest_that_cant_read_known_hosts_fails_closed() {
    use std::os::unix::fs::PermissionsExt;
    let kh = TempKnownHosts::new(&[format!("example.com {ED_B}")]);
    let set_mode = |mode| std::fs::set_permissions(&kh.file, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::read(&kh.file).is_ok() {
        set_mode(0o600);
        eprintln!("skipped: a mode-000 file is still readable here (root)");
        return;
    }
    let result = keep_only_confirmed(&kh.file, "example.com", FP_A, passed()).await;
    set_mode(0o600);
    assert!(!result.ok, "{result:?}");
    assert_eq!(result.code.as_deref(), Some("unknown"));
    assert!(result.message.starts_with(UNCHECKED_KEY), "{}", result.message);
}
