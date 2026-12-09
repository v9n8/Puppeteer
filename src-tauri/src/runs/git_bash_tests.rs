use super::*;
use std::collections::HashMap;
use std::sync::Mutex;

const PF: &str = r"C:\Program Files";
const PF86: &str = r"C:\Program Files (x86)";
const LOCAL: &str = r"C:\Users\me\AppData\Local";

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |k| map.get(k).cloned()
}

fn base_env() -> Vec<(&'static str, &'static str)> {
    vec![("ProgramFiles", PF), ("ProgramFiles(x86)", PF86), ("LOCALAPPDATA", LOCAL)]
}

fn resolve(env: &[(&str, &str)], files: &[&str], path: &[&str]) -> Option<String> {
    let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
    let dirs: Vec<String> = path.iter().map(|s| s.to_string()).collect();
    git_bash_path(Os::Windows, &env_of(env), &|p| files.iter().any(|f| f == p), &dirs)
}

#[test]
fn a_valid_env_value_wins_over_every_install_dir() {
    let mut env = base_env();
    env.push((ENV, r"D:\tools\bash.exe"));
    let got = resolve(&env, &[r"D:\tools\bash.exe", r"C:\Program Files\Git\bin\bash.exe"], &[]);
    assert_eq!(got.as_deref(), Some(r"D:\tools\bash.exe"));
}

#[test]
fn an_env_value_whose_file_is_missing_falls_through() {
    let mut env = base_env();
    env.push((ENV, r"D:\gone\bash.exe"));
    let got = resolve(&env, &[r"C:\Program Files\Git\bin\bash.exe"], &[]);
    assert_eq!(got.as_deref(), Some(r"C:\Program Files\Git\bin\bash.exe"));
}

#[test]
fn a_relative_env_value_is_ignored() {
    let mut env = base_env();
    env.push((ENV, r"bin\bash.exe"));
    assert_eq!(resolve(&env, &[r"bin\bash.exe"], &[]), None);
    assert!(!user_env_valid(&env_of(&env), &|_| true));
}

#[test]
fn program_files_is_tried_before_x86_and_local() {
    let files = [
        r"C:\Program Files (x86)\Git\bin\bash.exe",
        r"C:\Users\me\AppData\Local\Programs\Git\bin\bash.exe",
        r"C:\Program Files\Git\bin\bash.exe",
    ];
    assert_eq!(resolve(&base_env(), &files, &[]).as_deref(), Some(files[2]));
}

#[test]
fn the_x86_install_is_found() {
    let f = r"C:\Program Files (x86)\Git\bin\bash.exe";
    assert_eq!(resolve(&base_env(), &[f], &[]).as_deref(), Some(f));
}

#[test]
fn a_per_user_install_is_found() {
    let f = r"C:\Users\me\AppData\Local\Programs\Git\bin\bash.exe";
    assert_eq!(resolve(&base_env(), &[f], &[]).as_deref(), Some(f));
}

#[test]
fn a_git_bash_on_path_is_found() {
    let f = r"E:\dev\Git\usr\bin\bash.exe";
    let got = resolve(&base_env(), &[f], &[r"E:\other", r"E:\dev\Git\usr\bin"]);
    assert_eq!(got.as_deref(), Some(f));
}

#[test]
fn the_wsl_bash_on_path_is_rejected() {
    let f = r"C:\Windows\System32\bash.exe";
    assert_eq!(resolve(&base_env(), &[f], &[r"C:\Windows\System32"]), None);
}

#[test]
fn nothing_found_is_none() {
    assert_eq!(resolve(&base_env(), &[], &[r"C:\Windows"]), None);
}

#[test]
fn other_systems_are_not_checked() {
    let env = env_of(&[]);
    for os in [Os::Mac, Os::Linux] {
        assert_eq!(git_bash_path(os, &env, &|_| true, &[]), None);
    }
}

#[test]
fn decide_covers_each_case() {
    let found = || Some(r"C:\Git\bin\bash.exe".to_string());
    assert_eq!(decide(Os::Mac, false, None), Preflight::NotApplicable);
    assert_eq!(decide(Os::Linux, false, found()), Preflight::NotApplicable);
    assert_eq!(decide(Os::Windows, true, found()), Preflight::Ready { export: None });
    assert_eq!(decide(Os::Windows, false, found()), Preflight::Ready { export: found() });
    assert_eq!(decide(Os::Windows, false, None), Preflight::Missing);
}

#[test]
fn the_refusal_carries_the_code_and_the_fix() {
    let msg = refusal();
    assert!(msg.starts_with("git_bash_missing: "), "{msg}");
    assert!(msg.contains("Git for Windows") && msg.contains(ENV), "{msg}");
}

#[test]
fn a_miss_is_looked_up_again_and_a_hit_is_kept() {
    let cache = Mutex::new(None);
    let mut calls = 0;
    assert_eq!(resolve_cached(&cache, || { calls += 1; None }), None);
    assert_eq!(resolve_cached(&cache, || { calls += 1; None }), None);
    assert_eq!(calls, 2);
    let hit = resolve_cached(&cache, || { calls += 1; Some("C:\\Git\\bin\\bash.exe".into()) });
    assert!(hit.is_some());
    assert_eq!(calls, 3);
    assert_eq!(resolve_cached(&cache, || { calls += 1; None }), hit);
    assert_eq!(calls, 3);
}

#[test]
fn preflight_refuses_only_on_windows_without_git_bash() {
    let cache = Mutex::new(None);
    let env = env_of(&base_env());
    let none: Vec<String> = vec![];
    assert_eq!(preflight(Os::Mac, &env, &|_| false, &none, &cache), Ok(None));
    let err = preflight(Os::Windows, &env, &|_| false, &none, &cache).unwrap_err();
    assert!(err.starts_with("git_bash_missing: "));
    let f = r"C:\Program Files\Git\bin\bash.exe";
    let got = preflight(Os::Windows, &env, &|p| p == f, &none, &cache);
    assert_eq!(got, Ok(Some(f.to_string())));
}

#[test]
fn a_valid_user_value_is_never_overridden() {
    let cache = Mutex::new(None);
    let mut pairs = base_env();
    pairs.push((ENV, r"D:\b\bash.exe"));
    let got = preflight(Os::Windows, &env_of(&pairs), &|_| true, &[], &cache);
    assert_eq!(got, Ok(None));
}

#[test]
fn apply_sets_the_variable_only_for_a_found_path() {
    let mut cmd = tokio::process::Command::new("x");
    apply(&mut cmd, &None);
    assert!(cmd.as_std().get_envs().all(|(k, _)| k != ENV));
    apply(&mut cmd, &Some(r"C:\Git\bin\bash.exe".into()));
    let v = cmd.as_std().get_envs().find(|(k, _)| *k == ENV).and_then(|(_, v)| v);
    assert_eq!(v.and_then(|v| v.to_str()), Some(r"C:\Git\bin\bash.exe"));
}

#[test]
fn git_outside_the_standard_dirs_is_found_from_git_cmd_on_path() {
    let files = [r"D:\dev\Git\cmd\git.exe", r"D:\dev\Git\bin\bash.exe"];
    let got = resolve(&[], &files, &[r"C:\Windows", r"D:\dev\Git\cmd"]);
    assert_eq!(got.as_deref(), Some(r"D:\dev\Git\bin\bash.exe"));
}

#[test]
fn git_outside_the_standard_dirs_is_found_from_mingw_bin_on_path() {
    let files = [r"E:\tools\mingw64\bin\git.exe", r"E:\tools\bin\bash.exe"];
    let got = resolve(&[], &files, &[r"E:\tools\mingw64\bin"]);
    assert_eq!(got.as_deref(), Some(r"E:\tools\bin\bash.exe"));
}

#[test]
fn a_git_exe_without_a_bash_beside_it_is_not_enough() {
    let files = [r"D:\dev\Git\cmd\git.exe"];
    assert_eq!(resolve(&[], &files, &[r"D:\dev\Git\cmd"]), None);
}

#[test]
fn path_entries_with_forward_slashes_or_quotes_are_matched() {
    let files = [r"C:\Tools\Git\bin\bash.exe"];
    assert_eq!(resolve(&[], &files, &["C:/Tools/Git/bin"]).as_deref(), Some(files[0]));
    assert_eq!(resolve(&[], &files, &["\"C:\\Tools\\Git\\bin\""]).as_deref(), Some(files[0]));
    let cmd = [r"D:\dev\Git\cmd\git.exe", r"D:\dev\Git\bin\bash.exe"];
    assert_eq!(resolve(&[], &cmd, &["D:/dev/Git/cmd"]).as_deref(), Some(cmd[1]));
}

#[test]
fn start_and_resume_both_run_the_git_bash_preflight() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands/runs");
    for file in ["start.rs", "resume.rs"] {
        let src = std::fs::read_to_string(dir.join(file)).unwrap();
        assert!(src.contains("git_bash::preflight_here()"), "{file} must call the preflight");
        assert!(src.contains("git_bash::apply("), "{file} must apply the found path");
    }
}
