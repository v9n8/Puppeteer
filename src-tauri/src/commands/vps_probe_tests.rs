use super::*;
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

/// `--` must stay right before `user@host`, so a stored username is never read as an option.
fn assert_safe_shape(args: &[String]) -> usize {
    assert!(args.windows(2).any(|w| w == ["-o", "BatchMode=yes"]), "{args:?}");
    let dd = args.iter().position(|a| a == "--").expect("`--` present");
    assert_eq!(args[dd + 1], "deploy@example.com");
    dd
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
fn probe_command_points_ssh_at_the_loaded_key() {
    let s = server("key", Some("/keys/id_ed25519"), true);
    let sock = PathBuf::from("/data/ssh-runs/probe-1/agent.sock");

    let cmd = probe_command(&s, Some(&AgentRef::Sock(sock.clone())));
    assert_eq!(env(&cmd, "SSH_AUTH_SOCK"), Some(Some(sock.to_string_lossy().into_owned())));
    let a = args(&cmd);
    let dd = assert_safe_shape(&a);
    // A user `IdentityAgent` must not send ssh to another agent.
    let at = a.iter().position(|x| x == "IdentityAgent=SSH_AUTH_SOCK").expect("IdentityAgent pinned to the env");
    assert!(at < dd && a[at - 1] == "-o", "{a:?}");

    let cmd = probe_command(&s, None);
    assert_eq!(env(&cmd, "SSH_AUTH_SOCK"), None, "no loaded key: ssh keeps the inherited agent");
    assert!(!args(&cmd).iter().any(|a| a.starts_with("IdentityAgent=")));
    assert_safe_shape(&args(&cmd));

    let cmd = probe_command(&s, Some(&AgentRef::Pipe(SERVICE_PIPE)));
    let a = args(&cmd);
    let dd = assert_safe_shape(&a);
    let pinned = format!("IdentityAgent={SERVICE_PIPE}");
    let at = a.iter().position(|x| *x == pinned).expect("IdentityAgent option present");
    assert!(at < dd && a[at - 1] == "-o", "{a:?}");
    assert_eq!(env(&cmd, "SSH_AUTH_SOCK"), None);
}

#[test]
fn probe_never_hands_ssh_the_passphrase() {
    let s = server("key", Some("/keys/id_ed25519"), true);
    let sock = AgentRef::Sock(PathBuf::from("/tmp/agent.sock"));
    for agent in [None, Some(&sock), Some(&AgentRef::Pipe(SERVICE_PIPE))] {
        let cmd = probe_command(&s, agent);
        for name in ["PUPPETEER_ASKPASS_PASS", "SSH_ASKPASS"] {
            assert_eq!(env(&cmd, name), None, "{name} on the probe ssh");
        }
        assert!(!args(&cmd).iter().any(|a| a.contains("ASKPASS")));
    }

    // The passphrase is set only on `ssh-add` children: `add_key`, and `win_agent::add_one` on Windows.
    let needle = "PUPPETEER_ASKPASS_PASS";
    let non_test = |src: &'static str| src.split("#[cfg(test)]").next().unwrap();
    assert!(!non_test(include_str!("vps_servers.rs")).contains(needle));
    assert!(!non_test(include_str!("../runs/ssh_access/probe_agent.rs")).contains(needle));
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
