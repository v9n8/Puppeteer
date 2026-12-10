//! The env that tells a sidecar which session to go on in.
//!
//! Both sidecars fall back to [`RESUME_SESSION_ENV`] from their own env when a
//! prompt names no session (`sidecar/index.mjs` `startQuery`, `sidecar-codex`
//! `RESUME_THREAD`), and the fork / rewind values below only apply on top of
//! it. A session's sidecar keeps these in its env, so its CLI's shell has them
//! too: Puppeteer started from that shell (`pnpm dev` in a session) would
//! otherwise inherit them and continue the parent's session on every new one.
//! So each run / side-task spawn clears them and sets only its own resume.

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

/// Clear any inherited resume env, then resume `session_id` when given. The
/// fork / rewind values are set after this by the resume that wants them.
pub fn apply(cmd: &mut Command, session_id: Option<&str>) {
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
