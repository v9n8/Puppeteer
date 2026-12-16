use super::*;
use std::fs;

#[test]
fn only_remote_control_config_and_plumbing_are_local_only() {
    for name in [
        "remote_set_master_password",
        "remote_reveal_otp",
        "remote_create_session_link",
        "remote_kick_controller",
        "remote_set_config",
        "remote_check_relay",
        "remote_set_device_alias",
        "remote_enable",
        "remote_disable",
        "remote_clear_audit",
        "remote_push_remove",
        "remote_push_set_events",
        "remote_push_test",
        "read_local_file_chunk",
        "stat_local_files",
        "rdfile_register",
        "rdfile_respond",
        "rd_download_create",
        "rd_download_append",
        "rd_copy_secret",
        "start_file_drag",
        "secret_vault_set_auto_lock",
        "set_slack_dm_read",
        "set_project_slack_dm_read",
        "read_clipboard_text",
        "read_clipboard_image",
        "set_inbox_api_enabled",
        "set_feature",
        "reset_features",
        "set_builtin_mcp_enabled",
        "library_write",
        "library_delete",
        "library_duplicate_to_global",
        "library_create",
        "library_materialize_preview",
        "skill_proposal_approve",
        "skill_proposal_reject",
        "library_materialize",
        "library_config_scan",
        "list_import_sources",
        "scan_import_source",
        "import_candidates",
        "set_schedule_enabled",
        "run_schedule_now",
        "check_update",
        "get_update_state",
        "start_update",
        "install_staged_update",
        "restart_after_update",
        "skip_update_version",
        "purge_run",
        "purge_project",
        "clean_storage_selection",
        "snapshot_windows",
        "autostart_set",
        "take_data_root_notice",
    ] {
        assert!(is_local_only_command(name), "{name}");
    }
}

#[test]
fn everything_else_is_available_over_ipc() {
    // Full control: credentials, the vault, backups and settings included.
    for name in [
        "list_runs",
        "discover_claude_models",
        "list_server_projects",
        "start_run",
        "send_user_message",
        "arm_limit_resume",
        "cancel_limit_resume",
        "get_limit_resume",
        "save_pasted_image",
        "list_github_accounts",
        "create_github_account",
        "validate_gitlab_account",
        "update_aws_account",
        "aws_sso_login_profile",
        "azure_login",
        "login_claude_account",
        "submit_claude_login_code",
        "list_codex_accounts",
        "get_codex_balance",
        "login_codex_account",
        "delete_codex_account",
        "add_google_account",
        "reauth_google_account",
        "google_forget_client",
        "delete_google_account",
        "list_mcp_servers",
        "check_slack_dm_scopes",
        "update_mcp_server",
        "export_mcp_server",
        "create_vps_server",
        "export_settings_backup",
        "import_settings_backup",
        "get_inbox_api_info",
        "secret_notes_list",
        "secret_note_reveal",
        "secret_vault_unlock",
        "secret_note_from_note",
        "remote_status",
        "remote_end_session",
        "remote_fs_read",
        "update_setting",
        "set_project_builtin_mcp_enabled",
        "search_run_log",
        "apply_skill",
        "library_scan",
        "skill_proposals_list",
        "library_read",
        "search_sessions",
        "apply_rule",
        "remove_rule_from_project",
        "conductor_worker_diff",
        "conductor_worker_merge",
        "list_schedules",
        "save_schedule",
        "delete_schedule",
        "add_run_bookmark",
        "list_run_quotes",
        "export_run_transcript",
        "devserver_list",
        "devserver_start",
        "devserver_stop",
        "devserver_logs",
        "trash_run",
        "trash_all_runs",
        "restore_run",
        "trash_project",
        "restore_project",
        "list_trash",
        "scan_sync_conflicts",
        "list_project_sync_conflicts",
        "read_sync_conflict_sides",
        "resolve_sync_conflict",
        "resolve_rule_sync_conflict",
        "autostart_get",
    ] {
        assert!(!is_local_only_command(name), "{name}");
    }
    // Exact names only: no accidental prefix match.
    assert!(!is_local_only_command("remote_enable_extra"));
}

#[test]
fn sensitive_commands_are_audited() {
    for name in [
        "create_github_account",
        "delete_claude_account",
        "login_codex_account",
        "delete_codex_account",
        "set_run_claude_account",
        "set_run_codex_account",
        "aws_sso_login",
        "update_mcp_server",
        "export_mcp_server",
        "test_mcp_connection",
        "update_vps_server",
        "export_settings_backup",
        "secret_note_reveal",
        "secret_note_copy",
        "secret_vault_unlock",
        "update_setting",
        "apply_skill",
        "apply_rule",
        "remove_rule_from_project",
        "conductor_worker_merge",
        "save_schedule",
        "delete_schedule",
        "rewind_run",
        "resync_run",
        "export_run_transcript",
        "devserver_start",
        "devserver_stop",
        "trash_run",
        "trash_all_runs",
        "restore_run",
        "trash_project",
        "restore_project",
        "create_response_style",
        "update_response_style",
        "delete_response_style",
        "restore_builtin_styles",
        "create_session_flag",
        "update_session_flag",
        "delete_session_flag",
        "reorder_session_flags",
        "restore_default_session_flags",
        "set_project_flag_hidden",
        "set_run_mcp_override",
        "set_project_session_defaults",
        "set_project_paste_as_file",
        "fork_run",
        "set_project_tool_permission",
        "resolve_sync_conflict",
        "resolve_rule_sync_conflict",
        "save_enabled_models",
        // MCP, accounts, VPS, Conductor and project files.
        "delete_mcp_server",
        "set_project_mcp_servers",
        "set_project_builtin_mcp_enabled",
        "set_default_google_account",
        "set_default_claude_account",
        "set_project_claude_account",
        "set_default_codex_account",
        "set_project_github_account",
        "set_project_git_account_enabled",
        "set_project_cloud_account_enabled",
        "set_project_gitlab_account",
        "set_project_aws_account",
        "set_project_azure_account",
        "delete_vps_server",
        "set_conductor_max_workers",
        "create_file",
        "delete_entry",
    ] {
        assert!(audited_command(name), "{name}");
        assert!(!is_local_only_command(name), "{name}: audited, still remote-callable");
    }
    for name in [
        "list_runs",
        "save_pasted_text",
        "save_pasted_image",
        "list_github_accounts",
        "secret_vault_touch",
        "secret_vault_status",
        "secret_notes_list",
        "search_run_log",
        "search_sessions",
        "conductor_worker_diff",
        "list_schedules",
        "list_snapshots",
        "preview_rewind",
        "list_run_bookmarks",
        "add_run_bookmark",
        "delete_run_bookmark",
        "list_run_quotes",
        "devserver_list",
        "devserver_logs",
        "list_trash",
        "list_response_styles",
        "list_session_flags",
        "list_board_runs",
        "set_run_flag",
        "set_run_archived",
        "set_run_unread",
        "list_unread_runs",
        "mark_project_runs_read",
        "get_run_mcp",
        "list_project_tool_permissions",
        "scan_sync_conflicts",
        "list_project_sync_conflicts",
        "read_sync_conflict_sides",
        "get_run_edit_records",
        "ssh_agent_status",
    ] {
        assert!(!audited_command(name), "{name}");
    }
}

#[test]
fn local_only_and_audited_commands_are_registered() {
    // A renamed command would silently fall off the list.
    let lib = include_str!("../handlers.rs");
    let handler = &lib[lib.find("generate_handler![").expect("generate_handler! in handlers.rs")..];
    for name in LOCAL_ONLY_COMMANDS.iter().chain(AUDITED_COMMANDS) {
        assert!(
            handler.lines().any(|l| l.trim().trim_end_matches(',').rsplit("::").next() == Some(name)),
            "{name} is not in generate_handler!"
        );
    }
}

#[test]
fn update_commands_are_local_only() {
    // They change this machine's app or its settings; a check can drop a staged package.
    for name in [
        "check_update",
        "get_update_state",
        "start_update",
        "install_staged_update",
        "restart_after_update",
        "skip_update_version",
    ] {
        assert!(is_local_only_command(name), "{name}");
        assert!(refuses_invoke(BRIDGE_LABEL, name), "{name}");
        assert!(!refuses_invoke("main", name), "{name}");
    }
    // Removed: its one-step download and install skipped the quit question.
    assert!(!is_local_only_command("install_update"));
    assert!(!include_str!("../handlers.rs").contains("install_update"));
}

#[test]
fn google_oauth_paste_and_cancel_are_local_only() {
    // The pasted address carries the sign-in code; starting a sign-in stays audited.
    for name in ["submit_google_oauth_redirect", "cancel_google_oauth"] {
        assert!(is_local_only_command(name), "{name}");
        assert!(refuses_invoke(BRIDGE_LABEL, name), "{name}");
        assert!(!audited_command(name), "{name}");
    }
    assert!(audited_command("add_google_account"));
    assert!(audited_command("reauth_google_account"));
}

#[test]
fn window_lifecycle_commands_are_local_only() {
    // Closing this machine's windows and quitting the app stay with the person at it.
    for name in ["close_window", "set_close_guard", "resolve_leave_check", "resolve_quit"] {
        assert!(is_local_only_command(name), "{name}");
        assert!(refuses_invoke(BRIDGE_LABEL, name), "{name}");
        assert!(!refuses_invoke("main", name), "{name}");
    }
}

#[test]
fn open_slack_file_is_local_only() {
    // It launches an app on this machine on a file someone sent over Slack.
    assert!(is_local_only_command("open_slack_file"));
    assert!(refuses_invoke(BRIDGE_LABEL, "open_slack_file"));
    assert!(!audited_command("open_slack_file"));
}

#[test]
fn reset_usage_stats_is_local_only() {
    // It hard-deletes every run, the Trash included, and the whole usage ledger.
    assert!(is_local_only_command("reset_usage_stats"));
    assert!(refuses_invoke(BRIDGE_LABEL, "reset_usage_stats"));
    assert!(!audited_command("reset_usage_stats"), "local only, not an audited remote command");
}

#[test]
fn standing_tool_permissions_modes() {
    // Read and set from a remote desktop (set audited, like a phone's Always);
    // the localStorage import is this machine's own.
    assert!(!refuses_invoke(BRIDGE_LABEL, "list_project_tool_permissions"));
    assert!(!refuses_invoke(BRIDGE_LABEL, "set_project_tool_permission"));
    assert!(audited_command("set_project_tool_permission"));
    assert!(refuses_invoke(BRIDGE_LABEL, "import_project_tool_permissions"));
    assert!(!refuses_invoke("main", "import_project_tool_permissions"));
}

#[test]
fn the_invoke_gate_refuses_only_the_bridge() {
    assert!(refuses_invoke(BRIDGE_LABEL, "remote_set_master_password"));
    assert!(refuses_invoke(BRIDGE_LABEL, "read_local_file_chunk"));
    assert!(!refuses_invoke(BRIDGE_LABEL, "export_settings_backup"));
    assert!(!refuses_invoke(BRIDGE_LABEL, "secret_note_reveal"));
    assert!(!refuses_invoke(BRIDGE_LABEL, "list_runs"));
    // The bridge's own plumbing must keep working.
    assert!(!refuses_invoke(BRIDGE_LABEL, "remote_bridge_ready"));
    assert!(!refuses_invoke(BRIDGE_LABEL, "remote_bridge_batch"));
    // The local UI (and the remote-desktop windows on the controlling side)
    // are not the bridge.
    for label in ["main", "remote-desktop", "remote-secret-notes", "secret-notes", "remote-bridge-x"] {
        assert!(!refuses_invoke(label, "remote_set_master_password"), "{label}");
    }
}

#[test]
fn the_invoke_gate_is_installed() {
    let lib = include_str!("../handlers.rs");
    assert!(lib.contains(".invoke_handler(remote::guard::gated(tauri::generate_handler!["), "handlers.rs must wrap generate_handler! with guard::gated");
}

/// Tauri capability windows: exact labels or a trailing-`*` glob here.
fn window_matches(pattern: &str, label: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => label.starts_with(prefix),
        None => pattern == label,
    }
}

#[test]
fn the_bridge_gets_only_its_own_minimal_capability() {
    let caps: [(&str, serde_json::Value); 2] = [
        ("default", serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap()),
        ("remote-bridge", serde_json::from_str(include_str!("../../capabilities/remote-bridge.json")).unwrap()),
    ];
    for (name, cap) in &caps {
        let windows: Vec<&str> = cap["windows"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        let matches = windows.iter().any(|w| window_matches(w, BRIDGE_LABEL));
        assert_eq!(matches, *name == "remote-bridge", "{name} windows: {windows:?}");
        if *name == "remote-bridge" {
            assert_eq!(cap["permissions"], serde_json::json!(["core:event:allow-listen", "core:event:allow-unlisten"]));
        } else {
            // The remote-desktop windows (controlling side) keep theirs.
            for label in ["remote-desktop", "remote-session-abc", "remote-fileviewer-x", "remote-secret-notes"] {
                assert!(windows.iter().any(|w| window_matches(w, label)), "{label}");
            }
        }
    }
}

#[test]
fn remote_cannot_choose_what_runs_start() {
    // Each of these names the binary or script a run spawns (`runs::sidecar::resolve_node_bin`,
    // `runs::sidecar_path::pick_sidecar_script`).
    for key in ["node_path", "sidecar_path", "codex_sidecar_path"] {
        assert!(!remote_may_set_setting(key), "{key}");
    }
}

#[test]
fn remote_settings_are_the_allowlist_only() {
    for key in [
        "theme",
        "language",
        "default_engine",
        "claude_model",
        // The fallback model (AC-17), like the other model keys.
        "claude_fallback_model",
        "codex_fallback_model",
        "default_permission_mode",
        "translate_engine",
        // Usage quota tiers: the warning one follows the block ones.
        "budget_5h_percent",
        "quota_warn_percent",
        // Command palette layout: a UI preference, like the theme.
        "palette.config",
        // Menu shortcuts: a UI preference too; a system key written there never
        // reaches the menu (`src/lib/keymap.ts` drops it).
        "keymap.config",
        // Models that are on (V3-62): a user setting; `update_setting` audits it with its key.
        "enabled_models",
        // The auto-balancers' user settings, both engines (AU-25).
        "claude_auto_balance",
        "codex_auto_balance",
        "codex_auto_balance_min_swap_minutes",
        "codex_auto_balance_swap_threshold_pct",
    ] {
        assert!(remote_may_set_setting(key), "{key}");
    }
    for key in [
        // Not settings: refused like any key off the allowlist.
        "project_path_map",
        "member",
        "secret_salt",
        "featured",
        "remote_enabled",
        "remote_relay_url",
        "remote_device_id",
        "remote_device_alias",
        "remote_push_events",
        "remote_anything",
        "inbox_api_enabled",
        "feature.remote",
        "feature.integrations.inbox_api",
        "feature.text_tools.selection.translate",
        "feature._seeded",
        "feature.not_registered_yet",
        "mcp_builtin_puppeteer_enabled",
        "mcp_builtin_google_enabled",
        // Stopping running sessions at the quota block tier: local-only.
        "quota_stop_running",
        // Continuing a session by itself after the quota resets (TR-06).
        "quota_auto_resume",
        // Compacting a session by itself before its cache expires (TR-16).
        "claude_precompact_before_expiry",
        // The limits on unattended turns (AC-23), Remote Control starts included.
        "unattended_max_turns",
        "unattended_max_minutes",
        // The desktop notification switches.
        "desktop_notify",
        // The Secret notes auto-lock time (V3-41).
        "secret_vault.auto_lock_minutes",
        // Reading Slack DM threads (RT-27).
        "slack_dm_read",
        // The auto-archive's age and record (CA-38).
        "archive_auto_days",
        "archive_auto_last",
        // What runs on this machine: the CLI binaries, the node binary and the sidecar scripts
        // every run starts, every run's extra arguments, the Inbox API's bearer token, the terminal app.
        "claude_path",
        "codex_path",
        "node_path",
        "sidecar_path",
        "codex_sidecar_path",
        "extra_args",
        "inbox_api_token",
        "terminal_app",
        // The auto-balancers' record of their last swap (AU-25).
        "claude_auto_balance_last_swap_at",
        "codex_auto_balance_last_swap_at",
        "",
    ] {
        assert!(!remote_may_set_setting(key), "{key}");
    }
    // Every key the registry owns, legacy ones included.
    for m in crate::features::MODULES {
        assert!(!remote_may_set_setting(&m.key()), "{}", m.key());
        for p in m.props {
            assert!(!remote_may_set_setting(&p.key(m)), "{}", p.key(m));
        }
    }
}

#[test]
fn unknown_and_future_keys_are_refused() {
    // A key nobody put on the allowlist is local-only: a real backend key, a key added later,
    // a new member of an allowed key's family, and near-misses of an allowed key.
    for key in [
        crate::runs::warm_idle::SETTING,
        "claude_models_cache_by_account",
        "claude_models_active_account_key",
        "some_future_key",
        "palette.later",
        "keymap.later",
        "routing.something_new",
        "THEME",
        "theme ",
    ] {
        assert!(!remote_may_set_setting(key), "{key}");
    }
}

/// A fake HOME + app data dir under a temp dir.
struct Fixture {
    root: PathBuf,
    home: PathBuf,
    policy: SecretPaths,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-guard-{}", uuid::Uuid::new_v4())).canonicalize_parent();
        let home = root.join("home");
        let support = home.join("Library/Application Support");
        let app_data = support.join("io.github.v9n8.puppeteer");
        for d in [
            home.join(".ssh"),
            home.join(".aws"),
            home.join(".claude/projects/p"),
            home.join(".codex/sessions/2026"),
            home.join("proj/src"),
            app_data.join("server-keys"),
            app_data.join("claude-accounts/a1"),
            support.join("io.github.v9n8.puppeteer.dev/azure-accounts"),
            support.join("Other App"),
            home.join("Library/Keychains"),
            home.join(".terraform.d"),
        ] {
            fs::create_dir_all(&d).unwrap();
        }
        for f in [
            ".ssh/id_ed25519",
            ".aws/credentials",
            ".claude/.credentials.json",
            ".claude.json",
            ".claude.json.backup",
            ".claude/projects/p/s.jsonl",
            ".codex/auth.json",
            ".codex/sessions/2026/r.jsonl",
            ".netrc",
            "proj/src/main.rs",
            "Library/Application Support/io.github.v9n8.puppeteer/server-keys/k",
            "Library/Application Support/io.github.v9n8.puppeteer/claude-accounts/a1/.credentials.json",
            "Library/Application Support/io.github.v9n8.puppeteer.dev/azure-accounts/t",
            "Library/Application Support/Other App/x",
            "Library/Keychains/login.keychain-db",
            ".zsh_history",
            ".bash_history",
            ".vault-token",
            ".pgpass",
            ".terraform.d/credentials.tfrc.json",
            "proj/.env",
            "proj/.env.local",
            "proj/.env.example",
            "proj/.env.sample",
            "proj/.env.template",
        ] {
            fs::write(home.join(f), b"x").unwrap();
        }
        let policy = SecretPaths::new(Some(&home), Some(&app_data));
        Fixture { root, home, policy }
    }

    fn p(&self, rel: &str) -> String {
        self.home.join(rel).to_string_lossy().into_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

trait CanonParent {
    fn canonicalize_parent(self) -> PathBuf;
}
impl CanonParent for PathBuf {
    /// The temp dir itself may sit behind a symlink (`/var` → `/private/var`).
    fn canonicalize_parent(self) -> PathBuf {
        // Windows: `canonicalize` gives a `\\?\` path, where the tests' `a/b` joins break.
        if cfg!(windows) {
            return self;
        }
        let parent = self.parent().unwrap().canonicalize().unwrap();
        parent.join(self.file_name().unwrap())
    }
}

#[test]
fn credential_stores_are_not_readable() {
    let fx = Fixture::new();
    for rel in [
        ".ssh/id_ed25519",
        ".ssh",
        ".aws/credentials",
        ".claude/.credentials.json",
        ".claude.json",
        ".claude.json.backup",
        ".codex/auth.json",
        ".netrc",
        "Library/Application Support/io.github.v9n8.puppeteer/server-keys/k",
        "Library/Application Support/io.github.v9n8.puppeteer/claude-accounts/a1/.credentials.json",
        // The other build's data dir too.
        "Library/Application Support/io.github.v9n8.puppeteer.dev/azure-accounts/t",
        "Library/Keychains/login.keychain-db",
        // Shell history, Vault / PostgreSQL / Terraform tokens, a project's dotenv files.
        ".zsh_history",
        ".bash_history",
        ".vault-token",
        ".pgpass",
        ".terraform.d/credentials.tfrc.json",
        "proj/.env",
        "proj/.env.local",
    ] {
        let err = fx.policy.check(&fx.p(rel)).unwrap_err();
        assert!(err.starts_with("permission denied"), "{rel}: {err}");
    }
}

#[test]
fn ordinary_files_and_transcripts_stay_readable() {
    let fx = Fixture::new();
    for rel in [
        "proj/src/main.rs",
        ".claude/projects/p/s.jsonl",
        ".codex/sessions/2026/r.jsonl",
        "Library/Application Support/Other App/x",
        // Dotenv templates hold no secrets.
        "proj/.env.example",
        "proj/.env.sample",
        "proj/.env.template",
    ] {
        let got = fx.policy.check(&fx.p(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(got, fx.home.join(rel).canonicalize().unwrap());
    }
    assert!(fx.policy.check(&fx.p("proj/nope.txt")).unwrap_err().starts_with("not found"));
}

#[test]
fn dot_dot_and_case_tricks_resolve_first() {
    let fx = Fixture::new();
    for rel in ["proj/src/../../.ssh/id_ed25519", "proj/../.aws/./credentials", ".codex/sessions/../auth.json"] {
        assert!(fx.policy.check(&fx.p(rel)).is_err(), "{rel}");
    }
    // Case-insensitive volumes (macOS) open `.SSH` as `.ssh`.
    assert!(fx.policy.denies(&fx.home.join(".SSH/id_ed25519")));
    assert!(fx.policy.denies(&fx.home.join("library/application support/IO.GITHUB.V9N8.PUPPETEER/x")));
}

#[cfg(unix)]
#[test]
fn the_data_volume_firmlink_is_the_same_place() {
    let fx = Fixture::new();
    let aliased = Path::new(DATA_VOLUME).join(fx.home.join(".ssh/id_ed25519").strip_prefix("/").unwrap());
    // By name, whether or not the alias exists on this machine.
    assert!(fx.policy.denies(&aliased), "{}", aliased.display());
    assert_eq!(strip_data_volume(&aliased), fx.home.join(".ssh/id_ed25519"));
    // And through the real alias, where there is one (macOS).
    if aliased.exists() {
        assert!(fx.policy.check(&aliased.to_string_lossy()).is_err());
    }
}

#[cfg(unix)]
#[test]
fn stores_are_matched_by_identity_too() {
    let fx = Fixture::new();
    // A second name for HOME the policy was not built with (a bind mount /
    // firmlink stand-in): identity still finds `.aws` above the file.
    let alias = fx.root.join("alias-home");
    std::os::unix::fs::symlink(&fx.home, &alias).unwrap();
    let via_alias = alias.join(".aws/credentials");
    assert!(fx.policy.denies_by_id(&via_alias));
    // Allowed parts win when they are closer.
    assert!(!fx.policy.denies_by_id(&alias.join(".codex/sessions/2026/r.jsonl")));
    assert!(fx.policy.denies_by_id(&alias.join(".codex/auth.json")));
    // App-data exceptions: Slack downloads stay readable.
    let app = fx.home.join("Library/Application Support/io.github.v9n8.puppeteer");
    fs::create_dir_all(app.join("slack-threads/t1")).unwrap();
    fs::write(app.join("slack-threads/t1/a.png"), b"x").unwrap();
    fs::create_dir_all(app.join("pastes/r1")).unwrap();
    fs::write(app.join("pastes/r1/paste-1.txt"), b"x").unwrap();
    let policy = SecretPaths::new(Some(&fx.home), Some(&app));
    assert!(policy.check(&app.join("slack-threads/t1/a.png").to_string_lossy()).is_ok());
    assert!(policy.check(&app.join("pastes/r1/paste-1.txt").to_string_lossy()).is_ok());
    assert!(policy.check(&app.join("server-keys/k").to_string_lossy()).is_err());
}

#[cfg(unix)]
#[test]
fn symlinks_into_a_store_are_refused() {
    let fx = Fixture::new();
    let link = fx.home.join("proj/innocent.txt");
    std::os::unix::fs::symlink(fx.home.join(".ssh/id_ed25519"), &link).unwrap();
    assert!(fx.policy.check(&link.to_string_lossy()).is_err());
    // A linked directory too.
    let dir_link = fx.home.join("proj/keys");
    std::os::unix::fs::symlink(fx.home.join("Library/Application Support/io.github.v9n8.puppeteer"), &dir_link).unwrap();
    assert!(fx.policy.check(&fx.p("proj/keys/server-keys/k")).is_err());
    // A store that is itself a link elsewhere is matched at its target.
    let real_aws = fx.root.join("elsewhere-aws");
    fs::create_dir_all(&real_aws).unwrap();
    fs::write(real_aws.join("credentials"), b"x").unwrap();
    fs::remove_dir_all(fx.home.join(".aws")).unwrap();
    std::os::unix::fs::symlink(&real_aws, fx.home.join(".aws")).unwrap();
    let policy = SecretPaths::new(Some(&fx.home), None);
    assert!(policy.check(&real_aws.join("credentials").to_string_lossy()).is_err());
    assert!(policy.check(&fx.p(".aws/credentials")).is_err());
}

#[test]
fn hard_links_to_a_credential_file_are_refused() {
    // A second name in a project: only the file's identity (inode / Windows
    // file id) gives it away.
    let fx = Fixture::new();
    let link = fx.home.join("proj").join("netrc-copy");
    fs::hard_link(fx.home.join(".netrc"), &link).unwrap();
    assert!(fx.policy.check(&link.to_string_lossy()).is_err());
    assert!(FileId::of(&link).is_some());
    assert_eq!(FileId::of(&link), FileId::of(&fx.home.join(".netrc")));
    assert_ne!(FileId::of(&link), FileId::of(&fx.home.join("proj/src/main.rs")));
}

#[test]
fn stores_of_every_os_are_not_readable() {
    let fx = Fixture::new();
    let stores = [
        "Library/Application Support/glab-cli/config.yml",
        ".local/share/keyrings/login.keyring",
        ".local/share/kwalletd/kdewallet.kwl",
        "AppData/Roaming/Microsoft/Credentials/DFBE70A7",
        "AppData/Local/Microsoft/Credentials/DFBE70A7",
        "AppData/Local/Microsoft/Vault/4BF4C442/policy.vpol",
        "AppData/Roaming/Microsoft/Protect/S-1-5-21-1/a1b2",
        "AppData/Roaming/Microsoft/Crypto/RSA/S-1-5-21-1/k",
        "AppData/Roaming/GitHub CLI/hosts.yml",
        "AppData/Local/glab-cli/config.yml",
        "AppData/Roaming/gcloud/credentials.db",
        "AppData/Roaming/gnupg/private-keys-v1.d/k.key",
        "AppData/Local/gnupg/private-keys-v1.d/k.key",
    ];
    let open = [".local/share/other/x", "AppData/Roaming/Code/User/settings.json", "AppData/Local/Temp/t"];
    for rel in stores.iter().chain(&open) {
        let path = join_rel(&fx.home, rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"x").unwrap();
    }
    let policy = SecretPaths::new(Some(&fx.home), None);
    for rel in stores {
        let err = policy.check(&fx.p(rel)).unwrap_err();
        assert!(err.starts_with("permission denied"), "{rel}: {err}");
    }
    for rel in open {
        policy.check(&fx.p(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
    }
}

#[test]
fn other_homes_are_matched_by_name() {
    let fx = Fixture::new();
    // A Windows disk mounted anywhere: same names on every OS.
    assert!(fx.policy.denies(Path::new("/mnt/c/Users/bob/AppData/Roaming/Microsoft/Protect/S-1/k")));
    assert!(fx.policy.denies(Path::new("/mnt/c/Users/bob/.ssh/id_rsa")));
    assert!(!fx.policy.denies(Path::new("/mnt/c/Users/bob/AppData/Roaming/Code/x")));
    assert!(fx.policy.denies(Path::new("/Users/other/.vault-token")));
    assert!(fx.policy.denies(Path::new("/Users/other/.terraform.d/credentials.tfrc.json")));
    // Linux homes and the app data of Linux / Windows: not on macOS, as before.
    let linux_home = Path::new("/media/me/disk/home/bob/.ssh/id_rsa");
    let linux_app = Path::new("/media/me/disk/home/bob/.local/share/io.github.v9n8.puppeteer/k");
    let windows_app = Path::new("/mnt/c/Users/bob/AppData/Local/io.github.v9n8.puppeteer/EBWebView/x");
    let elsewhere = !cfg!(target_os = "macos");
    assert_eq!(fx.policy.denies(linux_home), elsewhere);
    assert_eq!(fx.policy.denies(linux_app), elsewhere);
    assert_eq!(fx.policy.denies(windows_app), elsewhere);
    assert!(fx.policy.denies(Path::new("/Volumes/x/Users/bob/Library/Application Support/io.github.v9n8.puppeteer/k")));
}

/// Windows: the webview's data sits in the local app data dir.
#[cfg(windows)]
#[test]
fn the_local_app_data_dir_is_a_store() {
    let fx = Fixture::new();
    let ebw = join_rel(&fx.home, "AppData/Local/io.github.v9n8.puppeteer/EBWebView");
    fs::create_dir_all(&ebw).unwrap();
    fs::write(ebw.join("Cookies"), b"x").unwrap();
    assert!(fx.policy.check(&ebw.join("Cookies").to_string_lossy()).is_err());
}

/// The code index of the `puppeteer` MCP server (JS) keeps its own copy of
/// the stores it never reads: a store added here must be added there.
#[test]
fn code_index_denies_the_same_stores() {
    let js = include_str!("../../../sidecar-mcp/lib/code-index.mjs");
    let list = js.split("const SECRET_HOME_DIRS = [").nth(1).and_then(|r| r.split("];").next()).unwrap();
    let dirs: Vec<&str> =
        list.split(',').map(|d| d.trim().trim_matches('\'')).filter(|d| !d.is_empty()).collect();
    assert_eq!(dirs, SECRET_HOME_DIRS);
    assert!(js.contains(&format!("const APP_ID_PREFIX = '{APP_ID_PREFIX}';")));
}

/// The four Puppeteer roots under a temp HOME (both home roots, both builds' legacy app
/// data), each holding a `data.db`, a secret and the parts a remote may read when active.
struct RootsFixture {
    _tree: crate::data_root::test_support::TempTree,
    home: PathBuf,
    prod: PathBuf,
    dev: PathBuf,
}

impl RootsFixture {
    fn new() -> Self {
        let tree = crate::data_root::test_support::TempTree::new("guard-roots");
        let (home, prod, dev) = crate::data_root::test_support::legacy_fixture(tree.path());
        let fx = RootsFixture { home, prod, dev, _tree: tree };
        for root in fx.all() {
            for rel in ["data.db", "x", "claude-accounts/a1/.credentials.json", "logs/puppeteer.log", "slack-threads/f", "pastes/f"] {
                let file = root.join(rel);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, b"x").unwrap();
            }
        }
        fs::create_dir_all(fx.home.join("proj")).unwrap();
        fx
    }

    fn release(&self) -> PathBuf {
        self.home.join(crate::data_root::RELEASE_ROOT)
    }

    fn debug(&self) -> PathBuf {
        self.home.join(crate::data_root::DEBUG_ROOT)
    }

    fn all(&self) -> [PathBuf; 4] {
        [self.release(), self.debug(), self.prod.clone(), self.dev.clone()]
    }

    /// Both legacy layouts, and both home layouts.
    fn layouts(&self) -> [crate::data_root::DataRoot; 4] {
        use crate::data_root::DataRoot;
        [
            DataRoot::legacy(self.prod.clone()),
            DataRoot::legacy(self.dev.clone()),
            DataRoot::home(self.release(), self.prod.clone()),
            DataRoot::home(self.debug(), self.dev.clone()),
        ]
    }
}

const READABLE_PARTS: [&str; 3] = ["logs/puppeteer.log", "slack-threads/f", "pastes/f"];

#[test]
fn every_puppeteer_root_is_denied_in_every_layout() {
    let fx = RootsFixture::new();
    for root in fx.layouts() {
        let policy = SecretPaths::with_data_root(Some(&fx.home), &root);
        let case = format!("{:?} {}", root.layout(), root.root().display());
        for denied in [fx.release().join("x"), fx.debug().join("x"), fx.prod.join("data.db"), fx.dev.join("data.db")] {
            assert!(policy.check(&denied.to_string_lossy()).unwrap_err().starts_with("permission denied"), "{case}: {}", denied.display());
        }
        for store in fx.all() {
            let creds = store.join("claude-accounts/a1/.credentials.json");
            assert!(policy.check(&creds.to_string_lossy()).is_err(), "{case}: {}", creds.display());
        }
    }
}

#[test]
fn only_the_active_roots_logs_slack_files_and_pastes_are_readable() {
    let fx = RootsFixture::new();
    for root in fx.layouts() {
        let policy = SecretPaths::with_data_root(Some(&fx.home), &root);
        let case = format!("{:?} {}", root.layout(), root.root().display());
        for store in fx.all() {
            let active = store == root.root();
            for rel in READABLE_PARTS {
                let path = store.join(rel);
                assert_eq!(policy.check(&path.to_string_lossy()).is_ok(), active, "{case}: {}", path.display());
            }
        }
    }
}

#[test]
fn a_remote_desktop_writes_under_no_puppeteer_root() {
    use crate::remote::fs_policy::{read_only_data_dirs, RemoteFs, Roots};
    let fx = RootsFixture::new();
    for root in fx.layouts() {
        let policy = SecretPaths::with_data_root(Some(&fx.home), &root);
        let roots = Roots { writable: vec![fx.home.clone()], read_only: read_only_data_dirs(&root), ..Roots::default() };
        let fs = RemoteFs::new(roots, Some(&fx.home), policy);
        let case = format!("{:?} {}", root.layout(), root.root().display());
        assert!(fs.write(&fx.home.join("proj/new.txt")).is_ok(), "{case}: HOME stays writable");
        for store in fx.all() {
            for rel in ["x", "new.txt", "data.db"].into_iter().chain(READABLE_PARTS) {
                let path = store.join(rel);
                assert!(fs.write(&path).is_err(), "{case}: {}", path.display());
            }
        }
        for rel in READABLE_PARTS {
            assert!(fs.read(&root.root().join(rel)).is_ok(), "{case}: {rel}");
        }
    }
}

/// The projects store (JS) refuses a project inside a credential store: its list is a copy of
/// the Rust one (a store added here must be added there) and holds both home roots.
#[test]
fn projects_store_denies_the_same_stores() {
    let js = include_str!("../../../sidecar-mcp/lib/projects-store.mjs");
    let list = js.split("const SECRET_HOME_DIRS = [").nth(1).and_then(|r| r.split("];").next()).unwrap();
    let dirs: Vec<&str> =
        list.split(',').map(|d| d.trim().trim_matches('\'')).filter(|d| !d.is_empty()).collect();
    assert_eq!(dirs, SECRET_HOME_DIRS);
    for root in [crate::data_root::RELEASE_ROOT, crate::data_root::DEBUG_ROOT] {
        assert!(dirs.contains(&root) && SECRET_HOME_DIRS.contains(&root), "{root}");
    }
}
