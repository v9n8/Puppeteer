//! The env that tells a sidecar which session to go on in.
//!
//! Both sidecars fall back to [`RESUME_SESSION_ENV`] from their own env when a
//! prompt names no session (`sidecar/index.mjs` `startQuery`, `sidecar-codex`
//! `RESUME_THREAD`), and the fork / rewind values below only apply on top of
//! it. A session's sidecar keeps these in its env, so its CLI's shell has them
//! too: Puppeteer started from that shell (`pnpm dev` in a session) would
//! otherwise inherit them and continue the parent's session on every new one.
//! So each run / side-task spawn clears them and sets only its own resume.
//!
//! The same shell carries the parent run's own values ([`RUN_ENV`]), which the
//! app sets only when they apply (a model only when one is chosen) and the
//! sidecar falls back to: those go too, unless the spawn already set them.

use std::collections::HashSet;
use std::ffi::OsString;

use tokio::process::Command;

pub const RESUME_SESSION_ENV: &str = "PUPPETEER_RESUME_SESSION";

/// The session to resume and the values that only act together with it.
pub const RESUME_ENV: [&str; 5] = [
    RESUME_SESSION_ENV,
    "PUPPETEER_RESUME_AT",
    "PUPPETEER_FORK_SESSION",
    "PUPPETEER_FORK_KEEP_TURNS",
    "PUPPETEER_ROLLBACK_TURNS",
];

/// A run's own values, as a session's sidecar has them in its env (seen in a
/// session's shell). Set per spawn by the app, never meant to be inherited.
pub const RUN_ENV: [&str; 16] = [
    "PUPPETEER_MODEL",
    "PUPPETEER_EFFORT",
    "PUPPETEER_FALLBACK_MODEL",
    "PUPPETEER_PERMISSION_MODE",
    "PUPPETEER_ROUTING_CEILING",
    "PUPPETEER_PARTIAL_MESSAGES",
    "PUPPETEER_USAGE_CAPTURE_MODE",
    "PUPPETEER_USAGE_POLL_MS",
    "PUPPETEER_ADDITIONAL_DIRS",
    "PUPPETEER_MCP_RESULTS_DIR",
    "PUPPETEER_PROJECT_PATH",
    "PUPPETEER_PROJECT_ID",
    "PUPPETEER_RUN_ID",
    "PUPPETEER_BROKER_SOCK",
    "PUPPETEER_PROXY_URL",
    "PUPPETEER_PROXY_TOKEN",
];

/// Clear any inherited resume env and run values, then resume `session_id`
/// when given. A run value the spawn set before this call stays (a side task
/// sets its permission mode first). The fork / rewind values are set after
/// this by the resume that wants them.
pub fn apply(cmd: &mut Command, session_id: Option<&str>) {
    let set: HashSet<OsString> = cmd.as_std().get_envs().map(|(k, _)| k.to_os_string()).collect();
    for name in RUN_ENV.into_iter().filter(|n| !set.contains(OsString::from(n).as_os_str())) {
        cmd.env_remove(name);
    }
    for name in RESUME_ENV {
        cmd.env_remove(name);
    }
    if let Some(id) = session_id {
        cmd.env(RESUME_SESSION_ENV, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};

    fn envs(cmd: &Command) -> HashMap<OsString, Option<OsString>> {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| (k.to_os_string(), v.map(OsStr::to_os_string)))
            .collect()
    }

    /// `Some(&None)` is an explicit removal: the child does not inherit the
    /// parent process's value, whatever it is.
    #[test]
    fn fresh_spawn_drops_inherited_resume_env() {
        let mut cmd = Command::new("node");
        apply(&mut cmd, None);
        let envs = envs(&cmd);
        for name in RESUME_ENV {
            assert_eq!(envs.get(OsStr::new(name)), Some(&None), "{name}");
        }
    }

    /// A new session started with the default model gets no model at all,
    /// not the parent run's; a value the spawn set first stays.
    #[test]
    fn fresh_spawn_drops_inherited_run_env() {
        let mut cmd = Command::new("node");
        cmd.env("PUPPETEER_PERMISSION_MODE", "plan");
        apply(&mut cmd, None);
        cmd.env("PUPPETEER_USAGE_POLL_MS", "60000");
        let envs = envs(&cmd);
        assert_eq!(envs.get(OsStr::new("PUPPETEER_PERMISSION_MODE")), Some(&Some(OsString::from("plan"))));
        assert_eq!(envs.get(OsStr::new("PUPPETEER_USAGE_POLL_MS")), Some(&Some(OsString::from("60000"))));
        for name in RUN_ENV.into_iter().filter(|n| !n.ends_with("_PERMISSION_MODE") && !n.ends_with("_USAGE_POLL_MS")) {
            assert_eq!(envs.get(OsStr::new(name)), Some(&None), "{name}");
        }
    }

    #[test]
    fn resume_spawn_sets_its_own_session() {
        let mut cmd = Command::new("node");
        apply(&mut cmd, Some("s1"));
        // A fork / rewind sets its values after `apply`, as resume.rs does.
        cmd.env("PUPPETEER_RESUME_AT", "a2");
        let envs = envs(&cmd);
        assert_eq!(envs.get(OsStr::new(RESUME_SESSION_ENV)), Some(&Some(OsString::from("s1"))));
        assert_eq!(envs.get(OsStr::new("PUPPETEER_RESUME_AT")), Some(&Some(OsString::from("a2"))));
        assert_eq!(envs.get(OsStr::new("PUPPETEER_FORK_SESSION")), Some(&None));
    }

    /// Every sidecar spawn that may read the resume env goes through [`apply`]
    /// (translate.rs through `side_task_env::mark_side_task`). stats.rs /
    /// models.rs spawn the sidecar only as a usage or model probe, which never
    /// resumes.
    #[test]
    fn every_session_spawn_applies() {
        let files = [
            ("commands/runs/start.rs", include_str!("../commands/runs/start.rs"), "resume_env::apply("),
            ("commands/runs/resume.rs", include_str!("../commands/runs/resume.rs"), "resume_env::apply("),
            ("commands/translate.rs", include_str!("../commands/translate.rs"), "side_task_env::mark_side_task("),
        ];
        for (name, text, call) in files {
            let spawns = text.lines().filter(|l| l.contains("Command::new(&node_bin)")).count();
            let applies = text.lines().filter(|l| l.contains(call)).count();
            assert!(spawns > 0, "{name} has no sidecar spawn");
            assert_eq!(spawns, applies, "{name} must apply resume_env at every sidecar spawn");
        }
    }
}
