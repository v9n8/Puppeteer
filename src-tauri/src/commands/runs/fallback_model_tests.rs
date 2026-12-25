use super::*;

fn fallback_env(setting: Option<&str>) -> Option<String> {
    let mut cmd = Command::new("x");
    apply_claude_fallback_model(&mut cmd, setting);
    let found = cmd.as_std().get_envs().find(|(k, _)| *k == "PUPPETEER_FALLBACK_MODEL");
    found.and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
}

#[test]
fn the_setting_reaches_the_sidecar_and_an_empty_one_turns_it_off() {
    assert_eq!(fallback_env(None).as_deref(), Some("sonnet"));
    assert_eq!(fallback_env(Some(" claude-sonnet-4-6 ")).as_deref(), Some("claude-sonnet-4-6"));
    assert_eq!(fallback_env(Some("sonnet,haiku")).as_deref(), Some("sonnet,haiku"));
    assert_eq!(fallback_env(Some("")), None);
    assert_eq!(fallback_env(Some("  ")), None);
}

// start_run and resume_run_with each spawn the Claude sidecar; the spawns need
// an AppHandle (no mock runtime here), so check both read the setting and
// hand it over.
#[test]
fn start_and_resume_both_pass_the_fallback_model() {
    let src = concat!(include_str!("start.rs"), include_str!("cancel.rs"), include_str!("send.rs"), include_str!("account.rs"), include_str!("resume.rs"), include_str!("../runs.rs")).replace("\r\n", "\n");
    for (from, to) in [
        ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
        ("pub(crate) async fn resume_run_with(", "\n}\n"),
    ] {
        let body = &src[src.find(from).unwrap()..];
        let body = &body[..body.find(to).unwrap()];
        assert!(body.contains(r#""claude_fallback_model" => claude_fallback_model = Some(value),"#), "{from}");
        assert!(body.contains("apply_claude_fallback_model(&mut cmd, claude_fallback_model.as_deref());"), "{from}");
    }
}
