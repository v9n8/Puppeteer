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
        wire_git_config(&mut cmd, Path::new("/shims/git-credential-puppeteer"), None);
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

#[cfg(test)]
mod ai_trace_wiring_tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;

    fn envs(cmd: &Command) -> HashMap<String, Option<OsString>> {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_os_string())))
            .collect()
    }

    fn get(env: &HashMap<String, Option<OsString>>, key: &str) -> Option<String> {
        env.get(key).cloned().flatten().map(|v| v.to_string_lossy().into_owned())
    }

    #[test]
    fn the_hooks_path_is_entry_3_only_when_given() {
        let helper = Path::new("/r/sidecar-proxy/git-credential-puppeteer");
        let off = git_config_entries(helper, None, false);
        let keys: Vec<&str> = off.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, ["credential.helper", "credential.helper", "credential.useHttpPath"]);
        let on = git_config_entries(helper, Some(Path::new("/r/sidecar-proxy/git-hooks")), false);
        assert_eq!(on.len(), 4);
        assert_eq!(on[..3], off[..]);
        assert_eq!(on[3], ("core.hooksPath", OsString::from("/r/sidecar-proxy/git-hooks")));
    }

    #[test]
    fn the_windows_hooks_path_reads_in_git_for_windows() {
        let helper = Path::new(r"C:\x\git-credential-puppeteer");
        for (hooks, want) in [
            (r"C:\Users\A B\AppData\Local\Puppeteer\sidecar-proxy\git-hooks", "C:/Users/A B/AppData/Local/Puppeteer/sidecar-proxy/git-hooks"),
            (r"\\?\C:\Users\A B\sidecar-proxy\git-hooks", "C:/Users/A B/sidecar-proxy/git-hooks"),
        ] {
            let entries = git_config_entries(helper, Some(Path::new(hooks)), true);
            assert_eq!(entries[3], ("core.hooksPath", OsString::from(want)), "{hooks}");
        }
    }

    /// `wire_git_config`, then the proxy entries numbered from its count, as
    /// `wire_broker` chains them.
    fn wired(hooks: Option<&Path>) -> (usize, HashMap<String, Option<OsString>>) {
        let mut cmd = Command::new("x");
        let base = wire_git_config_from(&mut cmd, 0, Path::new("/s/git-credential-puppeteer"), hooks);
        for (k, v) in crate::runs::broker::proxy::wiring::config_env(base, "http://127.0.0.1:7", &[]) {
            cmd.env(k, v);
        }
        (base, envs(&cmd))
    }

    #[test]
    fn proxy_entries_follow_every_git_entry_and_the_count_is_the_total() {
        for (hooks, base) in [(None, 3), (Some(Path::new("/s/git-hooks")), 4)] {
            let (got, env) = wired(hooks);
            assert_eq!(got, base);
            let count: usize = get(&env, "GIT_CONFIG_COUNT").unwrap().parse().unwrap();
            assert_eq!(count, base + 1, "{hooks:?}");
            for i in 0..count {
                assert!(get(&env, &format!("GIT_CONFIG_KEY_{i}")).is_some(), "KEY_{i} missing ({hooks:?})");
                assert!(env.contains_key(&format!("GIT_CONFIG_VALUE_{i}")), "VALUE_{i} missing ({hooks:?})");
            }
            assert!(!env.contains_key(&format!("GIT_CONFIG_KEY_{count}")));
            assert_eq!(get(&env, &format!("GIT_CONFIG_KEY_{base}")).as_deref(), Some("http.http://127.0.0.1:7/.proxy"));
            let hooks_key = get(&env, "GIT_CONFIG_KEY_3");
            assert_eq!(hooks_key.as_deref() == Some("core.hooksPath"), hooks.is_some(), "{hooks:?}");
        }
    }

    /// `GIT_CONFIG_COUNT` = `count` with every entry set but `missing`, plus `extra`.
    fn inherited(count: &str, missing: &[&str], extra: &[(&str, &str)]) -> usize {
        let mut env: std::collections::HashMap<String, std::ffi::OsString> = (0..2)
            .flat_map(|i| [format!("GIT_CONFIG_KEY_{i}"), format!("GIT_CONFIG_VALUE_{i}")])
            .filter(|k| !missing.contains(&k.as_str()))
            .map(|k| (k, "x".into()))
            .collect();
        env.insert("GIT_CONFIG_COUNT".into(), count.into());
        for (k, v) in extra {
            env.insert((*k).into(), (*v).into());
        }
        inherited_git_config_count(|name| env.get(name).cloned())
    }

    #[test]
    fn entries_the_app_was_started_with_are_kept_unless_a_run_set_them() {
        assert_eq!(inherited_git_config_count(|_| None), 0);
        assert_eq!(inherited("2", &[], &[]), 2);
        assert_eq!(inherited(" 2 ", &[], &[]), 2);
        // A Puppeteer run's own entries (the app started from a session's shell).
        assert_eq!(inherited("2", &[], &[("PUPPETEER_RUN_ID", "r1")]), 0);
        // Sets git would reject: ours replace them.
        assert_eq!(inherited("x", &[], &[]), 0);
        assert_eq!(inherited("-1", &[], &[]), 0);
        assert_eq!(inherited("3", &[], &[]), 0);
        assert_eq!(inherited("100000", &[], &[]), 0);
        assert_eq!(inherited("2", &["GIT_CONFIG_KEY_1"], &[]), 0);
        assert_eq!(inherited("2", &["GIT_CONFIG_VALUE_1"], &[]), 0);
    }

    #[test]
    fn the_run_entries_follow_the_inherited_ones() {
        let mut cmd = Command::new("x");
        let base = wire_git_config_from(&mut cmd, 2, Path::new("/s/git-credential-puppeteer"), Some(Path::new("/s/git-hooks")));
        assert_eq!(base, 6);
        for (k, v) in crate::runs::broker::proxy::wiring::config_env(base, "http://127.0.0.1:7", &[]) {
            cmd.env(k, v);
        }
        let env = envs(&cmd);
        assert_eq!(get(&env, "GIT_CONFIG_COUNT").as_deref(), Some("7"));
        assert_eq!(get(&env, "PUPPETEER_GIT_CONFIG_BASE").as_deref(), Some("2"));
        // 0 and 1 stay the inherited ones: not touched here.
        assert!(!env.contains_key("GIT_CONFIG_KEY_0") && !env.contains_key("GIT_CONFIG_KEY_1"));
        assert_eq!(get(&env, "GIT_CONFIG_KEY_2").as_deref(), Some("credential.helper"));
        assert_eq!(get(&env, "GIT_CONFIG_VALUE_2").as_deref(), Some(""));
        assert_eq!(get(&env, "GIT_CONFIG_KEY_5").as_deref(), Some("core.hooksPath"));
        assert_eq!(get(&env, "GIT_CONFIG_KEY_6").as_deref(), Some("http.http://127.0.0.1:7/.proxy"));
    }

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_shim_dir(with_hooks: bool) -> TempDir {
        let dir = std::env::temp_dir().join(format!("puppeteer-ai-trace-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(if with_hooks { dir.join("git-hooks") } else { dir.clone() }).unwrap();
        TempDir(dir)
    }

    #[tokio::test]
    async fn the_toggle_turns_both_layers_on_and_off_for_the_next_spawn() {
        let db = db().await;
        let shim = temp_shim_dir(true);
        // On by default: the hook dir and the shim scan.
        let mut cmd = Command::new("x");
        assert_eq!(ai_trace_hooks(&db, &mut cmd, &shim.0).await, Some(shim.0.join("git-hooks")));
        assert_eq!(get(&envs(&cmd), AI_TRACE_GUARD_ENV).as_deref(), Some("1"));

        // On, but the bundle has no git-hooks/: no hook path (the repo hooks stay).
        let bare = temp_shim_dir(false);
        let mut cmd = Command::new("x");
        assert_eq!(ai_trace_hooks(&db, &mut cmd, &bare.0).await, None);
        assert_eq!(get(&envs(&cmd), AI_TRACE_GUARD_ENV).as_deref(), Some("1"));

        // Off: neither layer, and an inherited value is removed.
        sqlx::query("INSERT INTO settings (key, value) VALUES (?, 'false')")
            .bind(format!("{}{AI_TRACE_GUARD_FEATURE}", crate::features::PREFIX))
            .execute(&db)
            .await
            .unwrap();
        let mut cmd = Command::new("x");
        cmd.env(AI_TRACE_GUARD_ENV, "1");
        assert_eq!(ai_trace_hooks(&db, &mut cmd, &shim.0).await, None);
        assert_eq!(envs(&cmd).get(AI_TRACE_GUARD_ENV), Some(&None));
    }

    #[test]
    fn the_guard_is_registered_on() {
        let (module, prop) = crate::features::entry(AI_TRACE_GUARD_FEATURE).unwrap();
        let prop = prop.unwrap();
        assert_eq!(module.id, "sessions");
        assert!(prop.default && !prop.opt_in);
    }

    /// Every run path (Claude start, Codex start, resume of either) goes through
    /// `wire_broker`, which reads the guard before the git entries and numbers the
    /// proxy entries after them; a dev server gets neither layer. The spawns need
    /// an AppHandle, so the source is checked.
    #[test]
    fn every_run_path_gets_the_guard_and_dev_servers_do_not() {
        let src = include_str!("start_wiring.rs").replace("\r\n", "\n");
        let body = |name: &str| {
            let at = &src[src.find(name).unwrap()..];
            at[..at.find("\n}\n").unwrap()].to_string()
        };
        let run = body("async fn wire_broker(");
        let hooks = run.find("let hooks = ai_trace_hooks(db, cmd, &shim_dir).await;").expect("guard read");
        let git = run.find("let base = wire_git_config(cmd, &helper_path, hooks.as_deref());").expect("git entries");
        let proxy = run.find("proxy::wiring::wire(app, db, cmd, project_id, &proxy.credential, base)").expect("proxy");
        assert!(hooks < git && git < proxy);

        let dev = body("async fn wire_tool_broker(");
        assert!(dev.contains(r#"wire_git_config(cmd, &shim_dir.join("git-credential-puppeteer"), None);"#));
        assert!(dev.contains("cmd.env_remove(AI_TRACE_GUARD_ENV);"));
        assert!(!dev.contains("ai_trace_hooks"));

        assert_eq!(include_str!("start.rs").matches("wire_broker(").count(), 2, "Claude + Codex start");
        assert_eq!(include_str!("resume.rs").matches("wire_broker(").count(), 1, "resume (both engines)");
    }
}
