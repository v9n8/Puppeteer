//! The large MCP result hook (`sidecar/large-result-hook.mjs`) turns on when the
//! sidecar sees [`ENV`]. No setting sets it yet, so it must stay off: every
//! Claude turn with tools, started or resumed, removes it here, or a value in
//! the app's own environment would reach the sidecar and switch the hook on.
//! When a setting wires it, this is where the value gets set instead.
//!
//! Side tasks (`commands::translate`), the model check (`commands::models`) and
//! the `/usage` probe (`commands::stats`) never get the hook: they have no run
//! folder (no broker env), and side tasks run without tools.

use tokio::process::Command;

pub const ENV: &str = "PUPPETEER_MCP_RESULT_LIMIT";

/// Keep the hook off for this turn's sidecar.
pub fn apply(cmd: &mut Command) {
    cmd.env_remove(ENV);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inherited_value_never_reaches_the_sidecar() {
        let mut cmd = Command::new("x");
        cmd.env(ENV, "48000");
        apply(&mut cmd);
        let value = cmd.as_std().get_envs().find(|(k, _)| *k == ENV).map(|(_, v)| v);
        assert_eq!(value, Some(None), "removed");
    }

    #[test]
    fn the_sidecar_reads_the_same_name() {
        let hook = include_str!("../../../sidecar/large-result-hook.mjs");
        assert!(hook.contains(&format!("env.{ENV}")));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// The spawns need an AppHandle, so the source is checked: start and resume
    /// each remove the env once, on the Claude path (between two lines only that
    /// path has).
    #[test]
    fn start_and_resume_remove_it_on_the_claude_path() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let call = "crate::runs::mcp_result_limit::apply(&mut cmd);";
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
