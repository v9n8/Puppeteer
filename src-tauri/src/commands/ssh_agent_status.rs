//! Whether runs can load passphrase keys on this machine (AU-30, FR-10).
//!
//! On Windows they go into the user's "OpenSSH Authentication Agent" service,
//! which ships disabled; the server editor warns when it does not answer. Off
//! Windows each run has its own agent, so the answer is "not applicable" and
//! nothing is spawned. Read-only, no secret, no path.

use crate::db::Db;
use crate::runs::ssh_access::win_agent;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SshAgentStatus {
    /// `"not_applicable"` | `"available"` | `"unavailable"`.
    pub state: &'static str,
    /// Short English reason when unavailable.
    pub reason: Option<String>,
}

/// The status for this OS from the probe result (`None` off Windows: no probe).
fn status_for(is_windows: bool, probe: Option<Result<(), String>>) -> SshAgentStatus {
    match (is_windows, probe) {
        (true, Some(Ok(()))) => SshAgentStatus { state: "available", reason: None },
        (true, Some(Err(reason))) => SshAgentStatus { state: "unavailable", reason: Some(reason) },
        _ => SshAgentStatus { state: "not_applicable", reason: None },
    }
}

#[tauri::command]
pub async fn ssh_agent_status(db: State<'_, Db>) -> Result<SshAgentStatus, String> {
    crate::features::require(db.inner(), crate::commands::vps_servers::FEATURE).await?;
    let probe = if cfg!(windows) { Some(win_agent::probe_ok().await) } else { None };
    Ok(status_for(cfg!(windows), probe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_windows_it_is_not_applicable_whatever_the_probe() {
        for probe in [None, Some(Ok(())), Some(Err("x".to_string()))] {
            assert_eq!(status_for(false, probe), SshAgentStatus { state: "not_applicable", reason: None });
        }
    }

    #[test]
    fn on_windows_it_reports_the_probe() {
        assert_eq!(status_for(true, Some(Ok(()))).state, "available");
        let s = status_for(true, Some(Err("the service is not running".into())));
        assert_eq!((s.state, s.reason.as_deref()), ("unavailable", Some("the service is not running")));
    }
}
