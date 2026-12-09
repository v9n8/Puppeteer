//! Env shared by every engine's side-task sidecar (translation).

/// Tells the sidecar to leave no transcript behind (Claude: no session file,
/// Codex: ephemeral thread).
pub fn mark_side_task(cmd: &mut tokio::process::Command) {
    cmd.env("PUPPETEER_NO_PERSIST", "1");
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
    }
}
