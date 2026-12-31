//! The connection test's key loading: a passphrase key goes into a temporary
//! ssh-agent through askpass, the same way a run loads it, before the probe ssh.
//! The passphrase only travels on the `ssh-add` child's env (`add_key` /
//! `win_agent::prepare_run`); the probe ssh gets the agent, never the secret.

use super::{add_key, agent_core, passphrases, resolve_askpass, start_private_agent, win_agent};
use super::{KeyLoadError, MappedServer, MappedServerWithId, SshAccessGuard};
use crate::commands::vps_servers::VpsServer;
use crate::db::Db;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::AppHandle;

/// macOS / Linux: starting the agent plus `ssh-add` (itself cut at
/// `win_agent::SSH_ADD_TIMEOUT`, 30 s) get this long together; the probe ssh
/// then has its own 12 s.
pub(crate) const PROBE_KEY_LOAD_TIMEOUT: Duration = Duration::from_secs(35);

/// Where the probe's ssh finds the key loaded for it. Not a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentRef {
    /// macOS / Linux: `SSH_AUTH_SOCK` of the temporary agent, set on the ssh child.
    Sock(PathBuf),
    /// Windows: the agent service pipe, written as the probe config's `IdentityAgent`, as the run config pins key hosts.
    Pipe(&'static str),
}

/// Why the key could not be loaded for the probe. Typed so a caller can tell
/// "agent missing" from "passphrase" without matching text (ssh-add stderr is
/// discarded on purpose).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeAgentError {
    /// The app data folder is unset or the probe dir could not be created.
    NoDataDir,
    /// macOS / Linux: the temporary ssh-agent did not start.
    AgentUnavailable,
    /// Windows: the agent service did not answer.
    ServiceUnavailable,
    /// The agent is up but `ssh-add` did not load the key.
    KeyNotLoaded(KeyLoadError),
    /// macOS / Linux: agent start + `ssh-add` ran past `PROBE_KEY_LOAD_TIMEOUT`.
    TimedOut,
}

impl ProbeAgentError {
    /// Plain English for the connection test result: no path, no stderr, no secret.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::NoDataDir => "Could not prepare the ssh-agent folder".into(),
            Self::AgentUnavailable => "Could not start a temporary ssh-agent".into(),
            Self::ServiceUnavailable => "ssh-agent service unavailable".into(),
            Self::KeyNotLoaded(why) => {
                let why = match why {
                    KeyLoadError::NoStoredPassphrase => "no passphrase is stored for this server",
                    KeyLoadError::AskpassMissing => "the askpass helper was not found",
                    KeyLoadError::Rejected => "ssh-add rejected the passphrase or timed out",
                };
                format!("Passphrase rejected or key could not be loaded: {why}")
            }
            Self::TimedOut => format!("Timed out loading the key after {}s", PROBE_KEY_LOAD_TIMEOUT.as_secs()),
        }
    }
}

/// The probe's key, loaded into an agent. Hold it until the probe ssh exits:
/// dropping it kills the temporary agent (macOS / Linux) or releases the
/// identity from the agent service (Windows), then removes the dir.
pub(crate) struct ProbeAgent {
    _guard: SshAccessGuard,
    pub(crate) agent: AgentRef,
}

impl ProbeAgent {
    /// The agent's dir, where the probe writes its ssh config.
    pub(crate) fn dir(&self) -> &Path {
        &self._guard.dir
    }
}

/// `<root>/ssh-runs/probe-<30 hex>`: under `ssh-runs` so a leftover of a crash
/// (dir and agent) is swept at the next start like a run's; as long as a run
/// dir (36-char uuid), so the agent socket path stays within the macOS limit.
pub(super) fn probe_dir(root: &Path) -> PathBuf {
    let id = uuid::Uuid::new_v4().simple().to_string();
    root.join("ssh-runs").join(format!("probe-{}", &id[..30]))
}

/// Load `server`'s passphrase key (at `key_path`) into an agent for one probe.
pub(crate) async fn load_key(
    app: &AppHandle,
    db: &Db,
    server: &VpsServer,
    key_path: &str,
) -> Result<ProbeAgent, ProbeAgentError> {
    let root = crate::data_root::root_dir().map_err(|_| ProbeAgentError::NoDataDir)?;
    let dir = probe_dir(&root);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(event = "ssh_probe_dir_failed", error = %e, "could not create the connection test's ssh dir");
        return Err(ProbeAgentError::NoDataDir);
    }
    // Owns the dir from here, so every exit path below cleans up.
    let mut guard = SshAccessGuard::of_dir(dir);
    if cfg!(windows) {
        return load_into_service(app, guard, server, key_path).await;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&guard.dir, std::fs::Permissions::from_mode(0o700)) {
            tracing::warn!(event = "ssh_probe_dir_chmod_failed", error = %e, "could not restrict the connection test's ssh dir");
        }
    }
    let loading = async {
        let spec = crate::procs::ProcSpec::new(crate::procs::ProcKind::SshAgent, "ssh-agent").no_group();
        let sock = start_private_agent(&mut guard, spec).await.ok_or(ProbeAgentError::AgentUnavailable)?;
        add_key(app, db, &sock, &server.id, key_path).await.map_err(ProbeAgentError::KeyNotLoaded)?;
        Ok::<_, ProbeAgentError>(sock)
    };
    let sock = tokio::time::timeout(PROBE_KEY_LOAD_TIMEOUT, loading)
        .await
        .map_err(|_| ProbeAgentError::TimedOut)??;
    Ok(ProbeAgent { _guard: guard, agent: AgentRef::Sock(sock) })
}

/// Windows: the run's path into the agent service, for one key. No outer
/// timer: cutting `prepare_run` midway could leave the key in the service with
/// no lease to release it; each `ssh-add` inside is bounded on its own.
async fn load_into_service(
    app: &AppHandle,
    mut guard: SshAccessGuard,
    server: &VpsServer,
    key_path: &str,
) -> Result<ProbeAgent, ProbeAgentError> {
    let Some(passphrase) = passphrases::get(server.id.clone()).await else {
        return Err(ProbeAgentError::KeyNotLoaded(KeyLoadError::NoStoredPassphrase));
    };
    let Some(askpass) = resolve_askpass(app) else {
        return Err(ProbeAgentError::KeyNotLoaded(KeyLoadError::AskpassMissing));
    };
    // `prepare_run` also writes a config for this one server into the probe
    // dir; the probe overwrites it with its own (`probe_config::write`).
    let one = [MappedServerWithId {
        server_id: server.id.clone(),
        server: MappedServer {
            alias: "probe".into(),
            host: server.host.clone(),
            port: server.port,
            username: server.username.clone(),
            auth_method: "key".into(),
            private_key_path: Some(key_path.to_string()),
            has_passphrase: true,
        },
    }];
    let managed = |p: &str| crate::commands::vps_servers::is_managed_key_path(app, p);
    let w = win_agent::prepare_run(&guard.dir, &one, None, Some(askpass), managed, |_| Some(passphrase.clone()))
        .await
        .map_err(|e| {
            tracing::warn!(event = "ssh_probe_prepare_failed", error = %e, "could not prepare the agent for a connection test");
            ProbeAgentError::AgentUnavailable
        })?;
    guard.lease = Some(w.lease);
    if w.notice.is_some() {
        return Err(ProbeAgentError::ServiceUnavailable);
    }
    if w.not_loaded > 0 {
        return Err(ProbeAgentError::KeyNotLoaded(KeyLoadError::Rejected));
    }
    Ok(ProbeAgent { _guard: guard, agent: AgentRef::Pipe(agent_core::SERVICE_PIPE) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_with_a_file() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-probe-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config"), "Host probe\n").unwrap();
        dir
    }

    fn probe_of_dir(dir: &Path) -> ProbeAgent {
        ProbeAgent { _guard: SshAccessGuard::of_dir(dir.to_path_buf()), agent: AgentRef::Sock(dir.join("agent.sock")) }
    }

    #[test]
    fn probe_dir_is_under_ssh_runs_and_unique() {
        let root = PathBuf::from("/data/root");
        let (a, b) = (probe_dir(&root), probe_dir(&root));
        assert_eq!(a.parent(), Some(root.join("ssh-runs").as_path()), "swept at start like a run dir");
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("probe-"));
        assert_ne!(a, b);
        let run = root.join("ssh-runs").join(uuid::Uuid::new_v4().to_string());
        assert!(a.join("agent.sock").as_os_str().len() <= run.join("agent.sock").as_os_str().len());
    }

    #[test]
    fn a_probe_agent_removes_its_dir_on_drop() {
        let dir = temp_dir_with_a_file();
        drop(probe_of_dir(&dir));
        assert!(!dir.exists());
    }

    /// A probe cut by its timeout (or the UI dropping the command) still cleans up.
    #[tokio::test]
    async fn a_cancelled_probe_removes_its_dir() {
        let dir = temp_dir_with_a_file();
        let probe = probe_of_dir(&dir);
        let held = async move {
            let _probe = probe;
            std::future::pending::<()>().await
        };
        assert!(tokio::time::timeout(Duration::from_millis(1), held).await.is_err());
        assert!(!dir.exists());
    }

    /// The agent holds the decrypted key: once the probe is dropped it must be gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_probe_agent_kills_its_ssh_agent_on_drop() {
        let on_path = std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("ssh-agent").is_file()));
        if !on_path {
            eprintln!("skipped: ssh-agent is not on PATH");
            return;
        }
        // Short dir: a unix socket path must stay under ~104 bytes on macOS.
        let id = uuid::Uuid::new_v4().simple().to_string();
        let dir = PathBuf::from("/tmp").join(format!("pp-probe-{}", &id[..12]));
        std::fs::create_dir_all(&dir).unwrap();
        let mut guard = SshAccessGuard::of_dir(dir.clone());
        let spec = crate::procs::ProcSpec::new(crate::procs::ProcKind::SshAgent, "ssh-agent").no_group();
        let sock = start_private_agent(&mut guard, spec).await.expect("ssh-agent started");
        let pid = guard.agent_pid.expect("agent pid on the guard") as i32;
        let alive = || unsafe { libc::kill(pid, 0) == 0 };
        assert!(alive());
        drop(ProbeAgent { _guard: guard, agent: AgentRef::Sock(sock) });
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while alive() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!alive(), "the probe's ssh-agent outlived the probe");
        assert!(!dir.exists());
    }

    #[test]
    fn probe_agent_errors_say_why_without_secrets() {
        let all = [
            ProbeAgentError::NoDataDir,
            ProbeAgentError::AgentUnavailable,
            ProbeAgentError::ServiceUnavailable,
            ProbeAgentError::KeyNotLoaded(KeyLoadError::NoStoredPassphrase),
            ProbeAgentError::KeyNotLoaded(KeyLoadError::AskpassMissing),
            ProbeAgentError::KeyNotLoaded(KeyLoadError::Rejected),
            ProbeAgentError::TimedOut,
        ];
        let messages: Vec<String> = all.iter().map(ProbeAgentError::message).collect();
        for m in &messages {
            assert!(!m.contains('/') && !m.contains('\\') && !m.contains("PUPPETEER_"), "{m}");
        }
        assert_eq!(ProbeAgentError::ServiceUnavailable.message(), "ssh-agent service unavailable");
        for m in &messages[3..6] {
            assert!(m.starts_with("Passphrase rejected or key could not be loaded: "), "{m}");
        }
        assert_eq!(ProbeAgentError::TimedOut.message(), "Timed out loading the key after 35s");
        let distinct: std::collections::HashSet<&String> = messages.iter().collect();
        assert_eq!(distinct.len(), all.len(), "each failure says its own reason");
    }
}
