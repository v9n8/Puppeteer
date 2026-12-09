//! Env vars of a parent Claude session that must not leak into a Claude CLI we spawn.
//!
//! When Puppeteer itself is launched from inside a Claude session, the child
//! `claude` would inherit these and behave as a nested/attended session. Only
//! these names are removed; variables Puppeteer sets itself are never touched.

pub const HOST_SESSION_ENV: [&str; 12] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
];

/// Remove the parent session's env from a Claude spawn. Call it right before
/// `apply_claude_config_dir` at every Claude spawn site.
pub fn scrub(cmd: &mut tokio::process::Command) {
    for name in HOST_SESSION_ENV {
        cmd.env_remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn lists_the_twelve_names() {
        let expected = [
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_HOST_SESSION_ID",
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_SESSION_ATTENDED",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CLAUDE_CODE_EXECPATH",
            "CLAUDE_CODE_DESKTOP_APP_VERSION",
            "CLAUDE_EFFORT",
            "CLAUDE_PID",
            "CLAUDE_AGENT_SDK_VERSION",
        ];
        assert_eq!(HOST_SESSION_ENV, expected);
        let unique: std::collections::HashSet<_> = HOST_SESSION_ENV.iter().collect();
        assert_eq!(unique.len(), 12);
    }

    #[test]
    fn scrub_removes_parent_session_vars_and_keeps_ours() {
        let mut cmd = tokio::process::Command::new("claude");
        cmd.env("CLAUDE_CONFIG_DIR", "/x");
        cmd.env("CLAUDECODE", "1");
        cmd.env("CLAUDE_EFFORT", "max");
        scrub(&mut cmd);
        let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
        assert_eq!(envs.get(std::ffi::OsStr::new("CLAUDECODE")), Some(&None));
        assert_eq!(envs.get(std::ffi::OsStr::new("CLAUDE_EFFORT")), Some(&None));
        assert_eq!(
            envs.get(std::ffi::OsStr::new("CLAUDE_CONFIG_DIR")),
            Some(&Some(std::ffi::OsStr::new("/x")))
        );
    }

    #[test]
    fn never_removes_puppeteer_vars() {
        let protected = [
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
            "CLAUDE_CODE_SUBAGENT_",
            "ENABLE_TOOL_SEARCH",
            "PUPPETEER_",
        ];
        for name in HOST_SESSION_ENV {
            assert!(
                !protected.iter().any(|p| name.starts_with(p)),
                "{name} is a Puppeteer variable"
            );
        }
    }

    fn rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// Lines that call `needle`, wherever the call sits on the line. String
    /// literals and `//` comments are cut first: other tests quote the name.
    fn count_calls(text: &str, needle: &str) -> usize {
        text.lines().filter(|l| code_part(l).contains(needle)).count()
    }

    fn code_part(line: &str) -> String {
        let mut out = String::new();
        let mut chars = line.chars().peekable();
        let mut in_str = false;
        while let Some(c) = chars.next() {
            match (in_str, c) {
                (true, '\\') => {
                    chars.next();
                }
                (true, '"') => in_str = false,
                (true, _) => {}
                (false, '"') => in_str = true,
                (false, '/') if chars.peek() == Some(&'/') => break,
                (false, _) => out.push(c),
            }
        }
        out
    }

    #[test]
    fn counts_a_call_anywhere_on_a_line_but_not_in_strings_or_comments() {
        let needle = "apply_claude_config_dir(";
        assert_eq!(count_calls("    apply_claude_config_dir(&mut cmd, None);", needle), 1);
        assert_eq!(count_calls("    crate::runs::sidecar::apply_claude_config_dir(&mut command, None);", needle), 1);
        assert_eq!(count_calls("    if x { apply_claude_config_dir(&mut c, None); }", needle), 1);
        assert_eq!(count_calls(r#"    let s = section(body, "a(&mut cmd,", "apply_claude_config_dir(&mut cmd,");"#, needle), 0);
        assert_eq!(count_calls("    // apply_claude_config_dir(&mut cmd, None);", needle), 0);
    }

    #[test]
    fn every_claude_spawn_scrubs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rs_files(&root, &mut files);
        let mut matched = 0;
        for path in files {
            if path.ends_with("runs/sidecar.rs") || path.ends_with("runs/host_session_env.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let spawns = count_calls(&text, "apply_claude_config_dir(");
            let scrubs = count_calls(&text, "host_session_env::scrub(");
            if spawns > 0 {
                matched += 1;
            }
            assert_eq!(spawns, scrubs, "{} must scrub before every Claude spawn", path.display());
        }
        assert!(matched >= 7, "expected at least 7 spawn files, found {matched}");
    }
}
