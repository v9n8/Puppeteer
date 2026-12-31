//! The connection test's ssh config. The probe runs `ssh -F <config> probe`, where the config
//! is `build_ssh_config` for this one server with the agents a run pins, so a Test reads what a
//! run's ssh reads: nothing from the user's own ssh config (`-F` replaces it and the system
//! one), and known_hosts under the same default file and name.

use super::probe_agent::{probe_dir, AgentRef, ProbeAgent, ProbeAgentError};
use super::{agent_core, build_ssh_config, MappedServer, MappedServerWithId, SshAccessGuard};
use crate::commands::vps_servers::{ssh_word_ok, TestConnectionResult, VpsServer};
use crate::commands::vps_ssh_diagnosis::agent_failure_code;
use crate::procs::HideConsole;
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// The probe config's only `Host`.
const PROBE_ALIAS: &str = "probe";
const UNSAFE_ROW: &str = "This server's host, user or key path can't be written to an ssh config";

/// The probe's config file. When it got its own dir, dropping this removes it.
pub(crate) struct ProbeConfig {
    path: PathBuf,
    _guard: Option<SshAccessGuard>,
}

impl ProbeConfig {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// The run's config for `server` alone: key Hosts pinned at the agent holding the loaded key,
/// agent Hosts at the user's own agent (Windows: only a pipe), as `prepare_ssh_access` does.
pub(crate) fn probe_config_body(
    server: &VpsServer,
    agent: Option<&AgentRef>,
    user_sock: Option<&str>,
    is_windows: bool,
) -> String {
    let one = MappedServer {
        alias: PROBE_ALIAS.into(),
        host: server.host.clone(),
        port: server.port,
        username: server.username.clone(),
        auth_method: server.auth_method.clone(),
        private_key_path: server.private_key_path.clone(),
        has_passphrase: server.has_passphrase,
    };
    let key_agent = match agent {
        Some(AgentRef::Sock(sock)) => Some(sock.to_string_lossy().into_owned()),
        Some(AgentRef::Pipe(pipe)) => Some(pipe.to_string()),
        None => None,
    };
    let user_agent = agent_core::user_agent_value(user_sock, is_windows);
    build_ssh_config(&[one], user_agent.as_deref(), key_agent.as_deref())
}

/// A key path ssh_config can hold: a line break would add a line, a `"` end the quoting.
pub(crate) fn key_path_ok(path: &str) -> bool {
    !path.chars().any(|c| c.is_control() || c == '"')
}

/// A row from an older build or another writer is checked again: a line break or quote would
/// change the config, a leading `-` or `@` the login.
fn config_safe(host: &str, username: &str, key_path: Option<&str>) -> bool {
    ssh_word_ok(host) && ssh_word_ok(username) && !username.contains('@') && key_path.is_none_or(key_path_ok)
}

/// The probe's result for a row its config can't hold; checked before any key is loaded.
pub(crate) fn refuse_unsafe(server: &VpsServer) -> Option<TestConnectionResult> {
    let safe = config_safe(&server.host, &server.username, server.private_key_path.as_deref());
    (!safe).then(|| TestConnectionResult::failed(UNSAFE_ROW, "unknown", None))
}

/// A run's servers less those whose row would add lines to its ssh config, which every
/// server of the run shares. Logged by id only: the value may be hostile.
pub(super) fn config_safe_servers(mapped: Vec<MappedServerWithId>) -> Vec<MappedServerWithId> {
    mapped
        .into_iter()
        .filter(|m| {
            let s = &m.server;
            let safe = config_safe(&s.host, &s.username, s.private_key_path.as_deref());
            if !safe {
                tracing::warn!(event = "ssh_server_row_skipped", server_id = %m.server_id, "a mapped server can't be written to the run's ssh config; left out");
            }
            safe
        })
        .collect()
}

/// Writes the probe config: into the loaded agent's dir when a key was loaded, else into a
/// fresh `ssh-runs/probe-*` dir owned by the result. A failure is the probe's result.
pub(crate) fn write(server: &VpsServer, loaded: Option<&ProbeAgent>) -> Result<ProbeConfig, TestConnectionResult> {
    if let Some(refused) = refuse_unsafe(server) {
        return Err(refused);
    }
    // The user's own agent, read here like `prepare_ssh_access` reads it for a run.
    let user_sock = std::env::var("SSH_AUTH_SOCK").ok().filter(|s| !s.is_empty());
    let body = probe_config_body(server, loaded.map(|a| &a.agent), user_sock.as_deref(), cfg!(windows));
    let written = match loaded {
        Some(agent) => write_config_file(agent.dir(), &body).map(|path| ProbeConfig { path, _guard: None }),
        None => crate::data_root::root_dir()
            .map_err(|e| std::io::Error::other(e.to_string()))
            .and_then(|root| fresh_config(&root, &body)),
    };
    written.map_err(|e| {
        tracing::warn!(event = "ssh_probe_config_failed", error = %e, "could not write the connection test's ssh config");
        let why = ProbeAgentError::NoDataDir;
        TestConnectionResult::failed(why.message(), agent_failure_code(&why), None)
    })
}

/// A new private `probe-*` dir under `root` holding the config; removed when the result drops.
fn fresh_config(root: &Path, body: &str) -> std::io::Result<ProbeConfig> {
    let dir = probe_dir(root);
    std::fs::create_dir_all(&dir)?;
    // Owns the dir from here, so a failed write below removes it.
    let guard = SshAccessGuard::of_dir(dir.clone());
    make_private(&dir, 0o700)?;
    let path = write_config_file(&dir, body)?;
    Ok(ProbeConfig { path, _guard: Some(guard) })
}

fn write_config_file(dir: &Path, body: &str) -> std::io::Result<PathBuf> {
    let path = dir.join("config");
    std::fs::write(&path, body)?;
    make_private(&path, 0o600)?;
    Ok(path)
}

/// Owner-only, as the run's dir and config: the mode on macOS / Linux, the ACL on Windows.
fn make_private(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
        super::win_agent::restrict(path);
    }
    Ok(())
}

/// The probe's ssh: everything about the server comes from `config`. `host_key_algorithms`
/// pins the key type for the check after trusting a new host key; `UpdateHostKeys=no` and
/// `CheckHostIP=no` then keep ssh from storing other keys or names than the one checked.
pub(crate) fn probe_command(
    config: &Path,
    server: &VpsServer,
    agent: Option<&AgentRef>,
    host_key_algorithms: Option<&str>,
    is_windows: bool,
) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.hide_console();
    // `BatchMode` is in the config too; on the command line it holds even if that changes.
    cmd.arg("-F").arg(config).args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"]);
    if let Some(algorithms) = host_key_algorithms {
        cmd.arg("-o").arg(format!("HostKeyAlgorithms={algorithms}"));
        cmd.args(["-o", "UpdateHostKeys=no", "-o", "CheckHostIP=no"]);
    }
    match agent {
        // As the run: its `SSH_AUTH_SOCK` is the agent that holds the loaded keys.
        Some(AgentRef::Sock(sock)) => {
            cmd.env("SSH_AUTH_SOCK", sock);
        }
        // A run's key Host without a stored passphrase meets an empty per-run agent, never
        // the user's; only its IdentityFile can log in.
        None if server.auth_method == "key" && !is_windows => {
            cmd.env_remove("SSH_AUTH_SOCK");
        }
        _ => {}
    }
    // `--` ends ssh's options before the alias.
    cmd.args(["--", PROBE_ALIAS, "echo", "puppeteer-ok"]);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // A timed-out probe drops the `output()` future: the ssh process must die with it.
        .kill_on_drop(true);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::vps_server_host_key::known_hosts_target;
    use std::ffi::OsStr;
    use std::time::Duration;

    const PIPE: &str = "//./pipe/openssh-ssh-agent";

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

    fn args(cmd: &Command) -> Vec<String> {
        cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    fn env(cmd: &Command, name: &str) -> Option<Option<String>> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == OsStr::new(name))
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("puppeteer-probe-config-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn probe_command_uses_only_the_probe_config() {
        let config = Path::new("/data/ssh-runs/probe-1/config");
        let cmd = probe_command(config, &server("key", Some("/keys/id"), false), None, None, false);
        let a = args(&cmd);
        let expected = ["-F", "/data/ssh-runs/probe-1/config", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"];
        assert_eq!(a[..6], expected, "{a:?}");
        assert_eq!(a[6..], ["--", "probe", "echo", "puppeteer-ok"], "{a:?}");
        for banned in ["-p", "-i", "deploy@example.com", "example.com", "2222"] {
            assert!(!a.iter().any(|x| x == banned), "{banned} on argv: {a:?}");
        }
        assert!(!a.iter().any(|x| x.starts_with("StrictHostKeyChecking") || x.starts_with("IdentityAgent")));
        let src = include_str!("probe_config.rs");
        let body = &src[src.find("pub(crate) fn probe_command(").unwrap()..];
        assert!(body[..body.find("\n}\n").unwrap()].contains(".kill_on_drop(true)"), "a timed-out ssh must be killed");
    }

    #[test]
    fn probe_config_is_the_run_config_for_each_auth() {
        let key = server("key", Some("/keys/id ed"), true);
        let agent = server("agent", None, false);
        let sock = AgentRef::Sock(PathBuf::from("/data/ssh-runs/probe-1/agent.sock"));
        let mapped = |s: &VpsServer| MappedServer {
            alias: "probe".into(),
            host: s.host.clone(),
            port: s.port,
            username: s.username.clone(),
            auth_method: s.auth_method.clone(),
            private_key_path: s.private_key_path.clone(),
            has_passphrase: s.has_passphrase,
        };
        let run = |s: &VpsServer, user: Option<&str>, key_agent: Option<&str>| build_ssh_config(&[mapped(s)], user, key_agent);
        let user = Some("/tmp/user.sock");

        let body = probe_config_body(&key, Some(&sock), user, false);
        assert_eq!(body, run(&key, user, Some("/data/ssh-runs/probe-1/agent.sock")));
        assert!(body.contains("    IdentityAgent /data/ssh-runs/probe-1/agent.sock\n"), "{body}");
        assert!(body.contains("    IdentityFile \"/keys/id ed\"\n") && body.contains("    IdentitiesOnly yes\n"), "{body}");

        let body = probe_config_body(&key, Some(&AgentRef::Pipe(PIPE)), user, true);
        assert_eq!(body, run(&key, None, Some(PIPE)));
        assert!(body.contains(&format!("    IdentityAgent {PIPE}\n")), "{body}");

        let body = probe_config_body(&server("key", Some("/keys/id"), false), None, user, false);
        assert!(!body.contains("IdentityAgent") && body.contains("IdentityFile /keys/id\n"), "{body}");

        assert_eq!(probe_config_body(&agent, None, user, false), run(&agent, user, None));
        assert!(probe_config_body(&agent, None, user, false).contains("    IdentityAgent /tmp/user.sock\n"));
        let pipe = probe_config_body(&agent, None, Some(r"\\.\pipe\openssh-ssh-agent"), true);
        assert!(pipe.contains(&format!("    IdentityAgent {PIPE}\n")), "{pipe}");
        // Win32 ssh does not fall back from a unix-style path: dropped, as for a run.
        assert!(!probe_config_body(&agent, None, user, true).contains("IdentityAgent"));
        assert!(!probe_config_body(&agent, None, None, false).contains("IdentityAgent"));
    }

    #[test]
    fn probe_ssh_auth_sock_follows_the_run() {
        let config = Path::new("/c");
        let key = server("key", Some("/keys/id"), true);
        let sock = AgentRef::Sock(PathBuf::from("/data/agent.sock"));
        let cmd = probe_command(config, &key, Some(&sock), None, false);
        assert_eq!(env(&cmd, "SSH_AUTH_SOCK"), Some(Some("/data/agent.sock".into())));
        let cmd = probe_command(config, &key, None, None, false);
        assert_eq!(env(&cmd, "SSH_AUTH_SOCK"), Some(None), "removed: a run's key Host never reaches the user's agent");
        assert_eq!(env(&probe_command(config, &key, None, None, true), "SSH_AUTH_SOCK"), None);
        assert_eq!(env(&probe_command(config, &key, Some(&AgentRef::Pipe(PIPE)), None, true), "SSH_AUTH_SOCK"), None);
        let agent = server("agent", None, false);
        for is_windows in [false, true] {
            assert_eq!(env(&probe_command(config, &agent, None, None, is_windows), "SSH_AUTH_SOCK"), None);
        }
    }

    #[test]
    fn probe_config_lives_in_a_private_probe_dir_and_goes_with_it() {
        let root = temp_root();
        let config = fresh_config(&root, "Host probe\n").unwrap();
        let dir = config.path().parent().unwrap().to_path_buf();
        assert_eq!(dir.parent(), Some(root.join("ssh-runs").as_path()));
        assert!(dir.file_name().unwrap().to_string_lossy().starts_with("probe-"));
        assert_eq!(config.path().file_name(), Some(OsStr::new("config")));
        assert_eq!(std::fs::read_to_string(config.path()).unwrap(), "Host probe\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&dir), mode(config.path())), (0o700, 0o600));
        }
        drop(config);
        assert!(!dir.exists());

        // A loaded key's dir is reused: the file goes, with the dir, when the agent drops.
        let path = write_config_file(&root, "Host probe\n").unwrap();
        assert_eq!(path, root.join("config"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A probe cut by its timeout (or the UI dropping the command) still removes its dir.
    #[tokio::test]
    async fn a_cancelled_probe_removes_its_config_dir() {
        let root = temp_root();
        let config = fresh_config(&root, "Host probe\n").unwrap();
        let dir = config.path().parent().unwrap().to_path_buf();
        let held = async move {
            let _config = config;
            std::future::pending::<()>().await
        };
        assert!(tokio::time::timeout(Duration::from_millis(1), held).await.is_err());
        assert!(!dir.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn probe_refuses_a_row_unsafe_for_a_config_file() {
        let mut rows = Vec::new();
        for (host, user, key) in [
            ("example.com\nProxyCommand x", "deploy", None),
            ("example.com", "deploy@other", None),
            ("example.com", "de ploy", None),
            ("-oProxyCommand=x", "deploy", None),
            ("example.com", "deploy", Some("/keys/a\"b")),
            ("example.com", "deploy", Some("/keys/a\nProxyCommand x")),
        ] {
            let mut s = server("key", key, false);
            (s.host, s.username) = (host.into(), user.into());
            rows.push(s);
        }
        for row in &rows {
            assert!(refuse_unsafe(row).is_some(), "{row:?}");
            // Refused before the data dir is read, so nothing is created.
            let failed = write(row, None).err().expect("refused");
            assert_eq!((failed.ok, failed.code.as_deref()), (false, Some("unknown")));
            assert_eq!(failed.message, UNSAFE_ROW);
        }
        assert!(refuse_unsafe(&server("key", Some("/Users/me/Library/Application Support/k"), true)).is_none());

        // Refused before a passphrase key is loaded into an agent (no dir, agent or ssh-add).
        let src = include_str!("../../commands/vps_servers.rs");
        let probe = &src[src.find("async fn run_ssh_probe(").unwrap()..];
        let refuse = probe.find("probe_config::refuse_unsafe(server)").expect("checked in run_ssh_probe");
        assert!(refuse < probe.find("load_key(").unwrap(), "unsafe row checked after the key load");
    }

    #[test]
    fn a_run_leaves_out_rows_unsafe_for_its_config() {
        let row = |id: &str, host: &str, user: &str, key: Option<&str>| MappedServerWithId {
            server_id: id.into(),
            server: MappedServer {
                alias: id.into(),
                host: host.into(),
                port: 22,
                username: user.into(),
                auth_method: "key".into(),
                private_key_path: key.map(str::to_string),
                has_passphrase: false,
            },
        };
        let rows = vec![
            row("ok", "example.com", "deploy", Some("/Users/me/Library/Application Support/k")),
            row("host", "a\nProxyCommand x", "deploy", None),
            row("user", "example.com", "-oProxyCommand=x", None),
            row("at", "example.com", "a@b", None),
            row("key", "example.com", "deploy", Some("/k/a\nProxyCommand x")),
            row("quote", "example.com", "deploy", Some("/k/a\"b")),
            row("bare", "example.com", "deploy", None),
        ];
        let kept: Vec<String> = config_safe_servers(rows).into_iter().map(|m| m.server_id).collect();
        assert_eq!(kept, ["ok", "bare"]);

        let src = include_str!("../ssh_access.rs");
        let granted = &src[src.find("async fn granted_servers(").unwrap()..];
        assert!(granted[..granted.find("\n}\n").unwrap()].contains("probe_config::config_safe_servers("));
    }

    #[test]
    fn probe_config_keeps_the_default_known_hosts_lookup() {
        let mut s = server("key", Some("/keys/id"), true);
        s.host = "Example.COM".into();
        let sock = AgentRef::Sock(PathBuf::from("/data/agent.sock"));
        for body in [probe_config_body(&s, Some(&sock), Some("/u"), false), probe_config_body(&s, None, None, true)] {
            let keys: Vec<&str> = body.lines().filter_map(|l| l.split_whitespace().next()).collect();
            for banned in ["HostKeyAlias", "UserKnownHostsFile", "GlobalKnownHostsFile", "CheckHostIP", "ProxyJump", "ProxyCommand", "Include", "Match"] {
                assert!(!keys.iter().any(|k| k.eq_ignore_ascii_case(banned)), "{banned} in {body}");
            }
            let value = |key: &str| body.lines().find_map(|l| l.trim().strip_prefix(key)).unwrap().trim().to_string();
            let name = known_hosts_target(&value("HostName "), value("Port ").parse().unwrap());
            assert_eq!(name, known_hosts_target(&s.host, 2222));
            assert_eq!(name, "[example.com]:2222");
        }
    }

    #[test]
    fn only_the_trust_retest_pins_the_host_key() {
        let s = server("agent", None, false);
        let a = args(&probe_command(Path::new("/c"), &s, None, Some("ssh-ed25519"), false));
        let dd = a.iter().position(|x| x == "--").unwrap();
        let at = a.iter().position(|x| x == "HostKeyAlgorithms=ssh-ed25519").expect("pinned");
        assert!(at < dd && a[at - 1] == "-o", "{a:?}");
        for option in ["UpdateHostKeys=no", "CheckHostIP=no"] {
            let at = a.iter().position(|x| x == option).expect("no other key or name stored");
            assert!(at < dd && a[at - 1] == "-o", "{a:?}");
        }
        let a = args(&probe_command(Path::new("/c"), &s, None, None, false));
        let pins = ["HostKeyAlgorithms", "UpdateHostKeys", "CheckHostIP"];
        assert!(!a.iter().any(|x| pins.iter().any(|p| x.starts_with(p))), "{a:?}");

        let test = include_str!("../../commands/vps_servers.rs");
        assert!(test.contains("run_ssh_probe(&app, db.inner(), &server, None)"));
        let trust = include_str!("../../commands/vps_server_host_key.rs");
        assert!(trust.contains("run_ssh_probe(&app, db.inner(), &server, Some(algorithms))"));
    }
}
