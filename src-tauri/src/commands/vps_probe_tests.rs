use super::*;
use crate::runs::ssh_access::probe_agent::AgentRef;
use std::ffi::OsStr;

const SERVICE_PIPE: &str = "//./pipe/openssh-ssh-agent";

fn server(auth_method: &str, key: Option<&str>, has_passphrase: bool) -> VpsServer {
    VpsServer {
        id: "srv-1".into(),
        label: "Prod".into(),
        host: "example.com".into(),
        port: 2222,
        username: "deploy".into(),
        auth_method: auth_method.into(),
        private_key_path: key.map(str::to_string),
        tags: None,
        status: None,
        last_checked_at: None,
        last_error_code: None,
        last_error_detail: None,
        has_passphrase,
        created_at: String::new(),
        protected: false,
    }
}

fn args(cmd: &tokio::process::Command) -> Vec<String> {
    cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect()
}

fn env(cmd: &tokio::process::Command, name: &str) -> Option<Option<String>> {
    cmd.as_std()
        .get_envs()
        .find(|(k, _)| *k == OsStr::new(name))
        .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
}

#[test]
fn probe_loads_an_agent_only_for_a_passphrase_key() {
    let key = "/keys/id_ed25519";
    assert_eq!(probe_key_path(&server("key", Some(key), true)), Some(key));
    assert_eq!(probe_key_path(&server("key", Some(key), false)), None, "no passphrase: as before");
    assert_eq!(probe_key_path(&server("agent", Some(key), true)), None, "agent auth: as before");
    assert_eq!(probe_key_path(&server("key", Some(""), true)), None);
    assert_eq!(probe_key_path(&server("key", None, true)), None);
}

#[test]
fn probe_never_hands_ssh_the_passphrase() {
    let s = server("key", Some("/keys/id_ed25519"), true);
    let sock = AgentRef::Sock(PathBuf::from("/tmp/agent.sock"));
    let config = Path::new("/data/ssh-runs/probe-1/config");
    for agent in [None, Some(&sock), Some(&AgentRef::Pipe(SERVICE_PIPE))] {
        for is_windows in [false, true] {
            let cmd = probe_config::probe_command(config, &s, agent, Some("ssh-ed25519"), is_windows);
            for name in ["PUPPETEER_ASKPASS_PASS", "SSH_ASKPASS"] {
                assert_eq!(env(&cmd, name), None, "{name} on the probe ssh");
            }
            assert!(!args(&cmd).iter().any(|a| a.contains("ASKPASS")));
            let body = probe_config::probe_config_body(&s, agent, Some("/tmp/user.sock"), is_windows);
            assert!(!body.contains("ASKPASS") && !body.contains("Passphrase"), "{body}");
        }
    }

    // The passphrase is set only on `ssh-add` children: `add_key`, and `win_agent::add_one` on Windows.
    let needle = "PUPPETEER_ASKPASS_PASS";
    let non_test = |src: &'static str| src.split("#[cfg(test)]").next().unwrap();
    assert!(!non_test(include_str!("vps_servers.rs")).contains(needle));
    assert!(!non_test(include_str!("../runs/ssh_access/probe_agent.rs")).contains(needle));
    assert!(!non_test(include_str!("../runs/ssh_access/probe_config.rs")).contains(needle));
    let src = include_str!("../runs/ssh_access.rs").replace("\r\n", "\n");
    let set = format!(".env(\"{needle}\"");
    assert_eq!(src.matches(&set).count(), 1);
    let start = src.find("async fn add_key(").unwrap();
    let add_key = &src[start..start + src[start..].find("\n}\n").unwrap()];
    assert!(add_key.contains(&set));
    let win = include_str!("../runs/ssh_access/win_agent.rs").replace("\r\n", "\n");
    assert_eq!(win.matches(&set).count(), 1);
    let start = win.find("async fn add_one(").unwrap();
    assert!(win[start..start + win[start..].find("\n}\n").unwrap()].contains(&set));
}

/// The key path is written into a run's ssh config: a line break or quote there would add a line.
#[test]
fn a_key_path_that_would_change_the_ssh_config_is_refused() {
    let check = |path: &str| validate_payload("Prod", "example.com", "deploy", Some(22), "key", &Some(path.into()), &None);
    for bad in ["/keys/a\nProxyCommand x", "/keys/a\"b", "/keys/a\rb"] {
        let err = check(bad).unwrap_err();
        assert_eq!(err, "private key path must not contain control characters or '\"'", "{bad:?}");
    }
    assert!(check("/Users/me/Library/Application Support/k1").is_ok());
}
