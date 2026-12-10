//! Env shared by every engine's side-task sidecar (translation).

/// Tells the sidecar to leave no transcript behind (Claude: no session file,
/// Codex: ephemeral thread), and to resume no session, not even one inherited
/// from the app's env ([`resume_env`](crate::runs::resume_env)).
pub fn mark_side_task(cmd: &mut tokio::process::Command) {
    cmd.env("PUPPETEER_NO_PERSIST", "1");
    crate::runs::resume_env::apply(cmd, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_a_side_task_for_either_engine() {
        let mut cmd = tokio::process::Command::new("node");
        mark_side_task(&mut cmd);
        let set = cmd
            .as_std()
            .get_envs()
            .any(|(k, v)| k == "PUPPETEER_NO_PERSIST" && v.is_some_and(|v| v == "1"));
        assert!(set);
        let resume = cmd.as_std().get_envs().find(|(k, _)| *k == crate::runs::resume_env::RESUME_SESSION_ENV);
        assert_eq!(resume, Some((std::ffi::OsStr::new(crate::runs::resume_env::RESUME_SESSION_ENV), None)));
    }
}
