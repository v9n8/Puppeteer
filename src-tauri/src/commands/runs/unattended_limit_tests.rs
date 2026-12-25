#[test]
fn only_an_unattended_start_gets_the_limits() {
    let src = concat!(include_str!("start.rs"), include_str!("start_wiring.rs"), include_str!("cancel.rs"), include_str!("send.rs"), include_str!("account.rs"), include_str!("resume.rs"), include_str!("../runs.rs")).replace("\r\n", "\n");
    let section = |from: &str, to: &str| {
        let body = &src[src.find(from).unwrap()..];
        body[..body.find(to).unwrap()].to_string()
    };
    let start = section("pub(crate) async fn start_run_inner(", "#[tauri::command]");
    assert!(start.contains("crate::runs::unattended::for_run(db, payload.unattended).await"));
    assert_eq!(start.matches("limits.apply_env(&mut cmd);").count(), 2, "Claude and Codex");
    assert_eq!(start.matches("        time_limit,\n").count(), 2, "both drains get the clock");
    let resume = section("pub(crate) async fn resume_run_with(", "\n}\n");
    assert!(!resume.contains("unattended::") && !resume.contains("limits.apply_env"));
}
