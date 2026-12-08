use super::*;

#[cfg(test)]
mod model_resolution_tests {
    use super::{engine_of_model, resolve_model_for_engine};

    #[test]
    fn classifies_known_families() {
        assert_eq!(engine_of_model("claude-opus-4-8[1m]"), Some("claude"));
        assert_eq!(engine_of_model("claude-sonnet-4-6"), Some("claude"));
        assert_eq!(engine_of_model("gpt-5.5"), Some("codex"));
        assert_eq!(engine_of_model("gpt-5.3-codex"), Some("codex"));
        // Unrecognized ids are left unclassified so they are never dropped.
        assert_eq!(engine_of_model("o3-mini"), None);
        assert_eq!(engine_of_model(""), None);
    }

    #[test]
    fn override_of_same_engine_wins() {
        let m = resolve_model_for_engine(
            "claude",
            Some("claude-opus-4-8[1m]".into()),
            "claude-sonnet-4-6".into(),
        );
        assert_eq!(m.as_deref(), Some("claude-opus-4-8[1m]"));
    }

    #[test]
    fn cross_engine_override_falls_back_to_global() {
        // A conductor hands a Claude model to a Codex worker: drop it, use the
        // Codex global default instead (requirement #3).
        let m = resolve_model_for_engine(
            "codex",
            Some("claude-opus-4-8[1m]".into()),
            "gpt-5.5".into(),
        );
        assert_eq!(m.as_deref(), Some("gpt-5.5"));
    }

    #[test]
    fn unknown_override_is_trusted() {
        let m = resolve_model_for_engine("claude", Some("o3-custom".into()), "claude-x".into());
        assert_eq!(m.as_deref(), Some("o3-custom"));
    }

    #[test]
    fn no_override_uses_global() {
        let m = resolve_model_for_engine("claude", None, "claude-opus-4-8[1m]".into());
        assert_eq!(m.as_deref(), Some("claude-opus-4-8[1m]"));
    }

    #[test]
    fn empty_override_and_empty_global_is_none() {
        assert_eq!(resolve_model_for_engine("claude", Some("  ".into()), "".into()), None);
        assert_eq!(resolve_model_for_engine("codex", None, "   ".into()), None);
    }

    #[test]
    fn cross_engine_override_with_empty_global_is_none() {
        // Dropped override + no global default => let the engine pick its own.
        let m = resolve_model_for_engine("codex", Some("claude-opus-4-8[1m]".into()), "".into());
        assert_eq!(m, None);
    }
}

/// UX-19: each session setting resolves as per-run pick > the run's own stored
/// value (a resume keeps it) > the project's default > the global setting.
#[cfg(test)]
mod session_default_tiers_tests {
    use super::{
        fallback_effort, fallback_model, resolve_effort, resolve_engine, resolve_model_for_engine,
        resolve_permission_mode as mode,
    };

    #[test]
    fn engine_table() {
        let g = || "claude".to_string();
        // (pick, run's own, project, global) → engine
        let cases: &[(Option<&str>, Option<&str>, Option<&str>, &str)] = &[
            (Some("codex"), Some("claude"), Some("claude"), "codex"),
            (None, Some("claude"), Some("codex"), "claude"),
            (None, None, Some("codex"), "codex"),
            (None, None, None, "claude"),
            (Some(" "), Some(""), Some("gemini"), "claude"),
        ];
        for (pick, run, project, want) in cases {
            assert_eq!(resolve_engine(*pick, *run, *project, g()), *want, "{pick:?} {run:?} {project:?}");
        }
        // A Codex session resumed or restarted without a pick stays on Codex, even
        // when the project (and the global setting) now say Claude.
        assert_eq!(resolve_engine(None, Some("codex"), Some("claude"), g()), "codex");
    }

    #[test]
    fn model_table() {
        let model = |engine: &str, pick: Option<&str>, run: Option<&str>, project: Option<&str>, global: &str| {
            resolve_model_for_engine(engine, pick.map(str::to_string), fallback_model(engine, run, project, global.to_string()))
        };
        // The pick wins; then the run's own; then the project's; then the global one.
        assert_eq!(model("claude", Some("claude-a"), Some("claude-b"), Some("claude-c"), "claude-d").as_deref(), Some("claude-a"));
        assert_eq!(model("claude", None, Some("claude-b"), Some("claude-c"), "claude-d").as_deref(), Some("claude-b"));
        assert_eq!(model("claude", None, None, Some("claude-c"), "claude-d").as_deref(), Some("claude-c"));
        assert_eq!(model("claude", None, None, None, "claude-d").as_deref(), Some("claude-d"));
        // A session that already ran keeps its model when the global one changes.
        assert_eq!(model("claude", None, Some("claude-opus-5-5"), None, "claude-opus-5-5[1m]").as_deref(), Some("claude-opus-5-5"));
        assert_eq!(model("codex", None, None, None, ""), None);
        // A value of the other engine is skipped at every tier.
        assert_eq!(model("codex", None, Some("claude-b"), Some("gpt-5.5"), "gpt-5.4").as_deref(), Some("gpt-5.5"));
        assert_eq!(model("codex", Some("claude-a"), None, Some(" "), "gpt-5.4").as_deref(), Some("gpt-5.4"));
    }

    #[test]
    fn effort_table() {
        let effort = |pick: Option<&str>, run: Option<&str>, project: Option<&str>, global: &str| {
            resolve_effort(pick.map(str::to_string), fallback_effort(run, project, global))
        };
        assert_eq!(effort(Some("max"), Some("low"), Some("medium"), "high").as_deref(), Some("max"));
        // A resume keeps the level the run ran with.
        assert_eq!(effort(None, Some("low"), Some("medium"), "high").as_deref(), Some("low"));
        assert_eq!(effort(None, None, Some("medium"), "high").as_deref(), Some("medium"));
        assert_eq!(effort(None, None, None, "high").as_deref(), Some("high"));
        assert_eq!(effort(None, None, None, "low").as_deref(), Some("low"));
        // Unknown levels count as unset; nothing anywhere lets the engine decide.
        assert_eq!(effort(None, Some("turbo"), Some("bogus"), "xhigh").as_deref(), Some("xhigh"));
        assert_eq!(effort(None, None, None, ""), None);
    }

    #[test]
    fn permission_mode_table() {
        // Runs store no mode of their own: the pick, else project, else global.
        assert_eq!(mode(Some("plan"), Some("acceptEdits"), "bypassPermissions"), "plan");
        assert_eq!(mode(None, Some("acceptEdits"), "bypassPermissions"), "acceptEdits");
        assert_eq!(mode(Some("nope"), None, "bypassPermissions"), "bypassPermissions");
        assert_eq!(mode(None, None, "garbage"), "default");
    }
}

#[cfg(test)]
mod effort_resolution_tests {
    use super::resolve_effort;

    #[test]
    fn per_run_pick_wins_over_global() {
        assert_eq!(resolve_effort(Some("max".into()), "low").as_deref(), Some("max"));
        assert_eq!(resolve_effort(Some(" high ".into()), "").as_deref(), Some("high"));
    }

    #[test]
    fn no_pick_uses_global() {
        assert_eq!(resolve_effort(None, "xhigh").as_deref(), Some("xhigh"));
        assert_eq!(resolve_effort(Some("".into()), "medium").as_deref(), Some("medium"));
    }

    #[test]
    fn nothing_set_lets_the_engine_decide() {
        assert_eq!(resolve_effort(None, ""), None);
        assert_eq!(resolve_effort(Some("  ".into()), "  "), None);
    }

    #[test]
    fn unknown_levels_count_as_unset() {
        assert_eq!(resolve_effort(Some("turbo".into()), "low").as_deref(), Some("low"));
        assert_eq!(resolve_effort(Some("HIGH".into()), "bogus"), None);
        assert_eq!(resolve_effort(None, "minimal"), None);
    }
}

#[cfg(test)]
mod shim_path_tests {
    use super::*;

    fn path_of(cmd: &Command) -> Vec<PathBuf> {
        let (_, v) = cmd.as_std().get_envs().find(|(k, _)| *k == "PATH").unwrap();
        std::env::split_paths(v.unwrap()).collect()
    }

    #[test]
    fn the_shim_dir_goes_first_with_the_os_separator() {
        let shim = std::env::temp_dir().join("puppeteer shims");
        let (a, b) = (std::env::temp_dir().join("a"), std::env::temp_dir().join("b"));
        let mut cmd = Command::new("x");
        cmd.env("PATH", std::env::join_paths([&a, &b]).unwrap());
        prepend_shim_path(&mut cmd, &shim).unwrap();
        assert_eq!(path_of(&cmd), vec![shim, a, b]);
    }

    #[test]
    fn an_empty_path_gets_only_the_shim_dir() {
        // Not `shim:` — an empty entry would put the working directory on PATH.
        let shim = std::env::temp_dir().join("shims");
        let mut cmd = Command::new("x");
        cmd.env("PATH", "");
        prepend_shim_path(&mut cmd, &shim).unwrap();
        assert_eq!(cmd.as_std().get_envs().find(|(k, _)| *k == "PATH").unwrap().1, Some(shim.as_os_str()));
    }

    #[test]
    fn a_shim_dir_that_cannot_go_on_path_fails_the_run() {
        let bad = Path::new(if cfg!(windows) { r#"C:\a"b"# } else { "/a:b" });
        let mut cmd = Command::new("x");
        cmd.env("PATH", std::env::temp_dir());
        assert!(prepend_shim_path(&mut cmd, bad).is_err());
    }

    #[test]
    fn inherited_git_tokens_do_not_reach_the_run() {
        let mut cmd = Command::new("x");
        wire_git_config(&mut cmd, Path::new("/shims/git-credential-puppeteer"));
        let envs: Vec<_> = cmd.as_std().get_envs().collect();
        for key in ["GH_TOKEN", "GITHUB_TOKEN", "GITLAB_TOKEN", "GLAB_TOKEN"] {
            assert!(envs.contains(&(std::ffi::OsStr::new(key), None)), "{key} not removed");
        }
    }

    #[test]
    fn the_git_credential_helper_survives_git_for_windows_sh() {
        let helper = Path::new("/Applications/Puppeteer.app/Contents/Resources/sidecar-proxy/git-credential-puppeteer");
        assert_eq!(git_credential_helper(helper, false), helper.as_os_str());
        assert_eq!(
            git_credential_helper(Path::new(r"C:\Users\A B\AppData\Local\Puppeteer\sidecar-proxy\git-credential-puppeteer"), true),
            "!'C:/Users/A B/AppData/Local/Puppeteer/sidecar-proxy/git-credential-puppeteer'"
        );
        assert_eq!(
            git_credential_helper(Path::new(r"\\?\C:\Users\O'Neil\sidecar-proxy\git-credential-puppeteer"), true),
            r"!'C:/Users/O'\''Neil/sidecar-proxy/git-credential-puppeteer'"
        );
    }
}
