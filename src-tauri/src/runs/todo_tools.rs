//! UX-101: the agent's task tools (`TaskCreate` / `TaskUpdate` / `TaskGet` /
//! `TaskList`), which the checklist in the run log and the composer's checklist
//! editor are built from (`src/lib/taskChecklist.ts`). The bundled CLI turns
//! `TodoWrite` off for every model, and turns the task tools on only for the
//! older models it lists, unless [`ENV`] is set. Without it an Opus 5.5 session
//! has neither, and the checklist never shows.
//!
//! Every Claude turn with tools, started or resumed (a normal run, a Conductor
//! worker, an unattended one), gets it set here. The CLI inherits it from the
//! sidecar, which passes no `options.env`. Side tasks (`commands::translate`),
//! the model check (`commands::models`) and the `/usage` probe
//! (`commands::stats`) spawn on their own and have no tools.

use tokio::process::Command;

pub const ENV: &str = "CLAUDE_CODE_ENABLE_TODO_TOOLS";

/// Turn the task tools on for this turn's CLI.
pub fn apply(cmd: &mut Command) {
    cmd.env(ENV, "1");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cli_gets_the_task_tools() {
        let mut cmd = Command::new("x");
        cmd.env(ENV, "0");
        apply(&mut cmd);
        let value = cmd.as_std().get_envs().find(|(k, _)| *k == ENV).and_then(|(_, v)| v);
        assert_eq!(value.map(|v| v.to_string_lossy().into_owned()), Some("1".to_string()));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// The spawns need an AppHandle, so the source is checked: start and resume
    /// each set the env once, on the Claude path (between two lines only that
    /// path has).
    #[test]
    fn start_and_resume_set_it_on_the_claude_path() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let call = "crate::runs::todo_tools::apply(&mut cmd);";
        for (from, to) in [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
            ("pub(crate) async fn resume_run_with(", "\n}\n"),
        ] {
            let body = section(&src, from, to);
            assert_eq!(body.matches(call).count(), 1, "{from}");
            let claude = section(body, "apply_claude_fallback_model(&mut cmd,", "crate::runs::verify_on_stop::apply(");
            assert!(claude.contains(call), "{from}: not on the Claude path");
        }
    }
}
