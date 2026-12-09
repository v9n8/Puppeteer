use super::*;

/// The stdin line that asks a Codex sidecar to re-read its `/` list (skills,
/// plugins, custom prompts); the list comes back on the run's stream as
/// `system/slash_commands`.
fn refresh_line() -> String {
    format!("{}\n", serde_json::json!({ "type": "slash_refresh" }))
}

/// Asks a live Codex run to re-read its `/` list, when the composer's palette opens.
/// Remote mode: open (it only refreshes a list the run already shows).
#[tauri::command]
pub async fn refresh_codex_slash(registry: State<'_, RunRegistry>, run_id: String) -> Result<(), String> {
    write_run_stdin(&registry, &run_id, &refresh_line(), "run not accepting input").await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_one_refresh_line() {
        assert_eq!(refresh_line(), "{\"type\":\"slash_refresh\"}\n");
    }

    #[test]
    fn a_controller_may_refresh() {
        assert!(!crate::remote::guard::is_local_only_command("refresh_codex_slash"));
    }
}
