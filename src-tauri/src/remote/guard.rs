//! What a remote-desktop Controller may NOT do on this machine, enforced where
//! the work happens.
//!
//! Policy: a paired remote desktop controls EVERYTHING the person at the
//! keyboard can (accounts, MCP servers, VPS, backups, the allowlisted
//! settings, the secret notes vault, files under HOME) — except Remote
//! Control's own configuration, so a Controller can neither lock the owner out
//! nor erase its traces, and except on-disk credentials, which no remote file
//! read ever returns.
//!
//! A remote desktop's `invoke`s run in the hidden `remote-bridge` webview
//! ([`BRIDGE_LABEL`]), so the webview label is the one fact the backend can
//! trust about a call's origin — unlike the Controller's self-advertised `ipc`
//! feature, or the command name the relay handler sees (a plugin call such as
//! `plugin:event|emit` can make the bridge run something else). Three gates:
//!
//! - [`refuses_invoke`]: the app's `invoke_handler` (handlers.rs) refuses every
//!   [`is_local_only_command`] coming from the bridge, whatever route it took.
//!   The relay handler checks the same names first (defence in depth), and
//!   audits those plus the sensitive ones it lets through ([`audited_command`]).
//! - [`remote_may_set_setting`]: `update_setting` from the bridge writes only
//!   the keys in [`crate::remote::setting_policy::REMOTE_SETTABLE`]; every other
//!   key, new ones included, is local-only; a settings backup imported by the
//!   bridge skips the same keys.
//! - [`crate::secret_paths::SecretPaths`]: file reads from the bridge never
//!   return on-disk credentials (Puppeteer's app data, `~/.ssh`, cloud CLI
//!   logins, a project's dotenv files, …).
//!
//! Commands that launch a run, or set a default permission mode, also refuse
//! `bypassPermissions` / `dontAsk` from the bridge
//! ([`crate::remote::permission_ceiling`]): such a run could read those
//! credentials itself.
//!
//! The bridge's plugin calls are bounded by its own capability
//! (`capabilities/remote-bridge.json`).

use tauri::ipc::Invoke;
use tauri::{Runtime, Webview};

use crate::remote::ipc::BRIDGE_LABEL;

/// Error of a refused call. The relay handler also uses it as the name of a
/// command that does not exist, so a refused call fails like an unknown one.
pub const DENIED: &str = "remote_denied_local_only";

/// Commands a Controller may never run on this machine.
///
/// Rule: everything that changes who can reach this machine, or wipes the
/// record of who did (Remote Control config, master password, OTP / session
/// links, kicking a Controller, clearing the audit, Web Push recipients, the
/// Inbox API's local listener, the feature switches and the built-in MCP ones),
/// skills installed into HOME, the Memory files every session reads (read
/// and write), changing the Library files they read (skills, rules,
/// commands, agents), importing from this machine's other AI tools, switching a
/// schedule on (it starts runs while nobody is at this machine),
/// installing an app update, launching the app at login, purging the Trash, resetting the usage stats
/// (it deletes every run), copying this machine's webview storage of tool
/// permissions into the DB, closing this machine's windows or quitting the
/// app, plus the plumbing of the
/// CONTROLLING side.
/// Everything else — credentials included — is the paired device's to manage,
/// like the person at the keyboard ([`audited_command`] keeps a trace of the
/// sensitive part).
const LOCAL_ONLY_COMMANDS: &[&str] = &[
    // Remote Control itself: who may connect, and how.
    "remote_enable",
    "remote_disable",
    "remote_set_config",
    "remote_check_relay",
    "remote_set_master_password",
    "remote_set_device_alias",
    "remote_reveal_otp",
    "remote_create_session_link",
    "remote_kick_controller",
    "remote_clear_audit",
    // Web Push: who gets notified, about what (and a send from this Host).
    "remote_push_remove",
    "remote_push_set_events",
    "remote_push_test",
    // Inbox API: opening / closing its local listener, and minting its bearer token.
    "set_inbox_api_enabled",
    "regenerate_inbox_api_token",
    // Feature switches: they start / stop services (the Inbox API listener,
    // Remote Control, …).
    "set_feature",
    "reset_features",
    // App-wide built-in MCP switch: `mcp_builtin_puppeteer_enabled` is a
    // feature switch, `mcp_builtin_google_enabled` half of one.
    "set_builtin_mcp_enabled",
    // Memory: `~/.claude/CLAUDE.md` and a project's CLAUDE.md / AGENTS.md go into every session.
    "memory_read",
    "memory_write",
    // Library: changing the skill / rule / command / agent files every session reads (scanning
    // and reading them stay remote-callable).
    "library_write",
    "library_delete",
    "library_duplicate_to_global",
    "library_create",
    // Turning Puppeteer's links into files across HOME and every project (UX-58), and its preview.
    "library_materialize_preview",
    "library_materialize",
    // Applying or dropping a skill or rule change an unattended session proposed (listing stays open).
    "skill_proposal_approve",
    "skill_proposal_reject",
    // Hooks and plugins Claude Code's settings declare: a hook's command can carry a token.
    "library_config_scan",
    // Import from other tools: reads this machine's tool configs (`~/.claude.json` holds the
    // Claude account) and fills the libraries from them.
    "list_import_sources",
    "scan_import_source",
    "import_candidates",
    // MCP discovery, import and sync: read this machine's tool configs, probe its Claude logins
    // and copy their servers (secrets included) into the MCP list.
    "list_mcp_discovery",
    "reload_mcp_discovery",
    "import_discovered_mcp",
    "sync_discovered_mcp",
    // Schedules: a schedule switched on starts agent runs with nobody at this machine.
    "set_schedule_enabled",
    // "Run now" opens an unattended session on this machine, the same.
    "run_schedule_now",
    // Auto-update: downloads, installs and restarts into a new build of this machine's app, or
    // skips one. The check and its state too: a check can drop a staged package, and no remote
    // window shows the update UI.
    "check_update",
    "get_update_state",
    "start_update",
    "install_staged_update",
    "restart_after_update",
    "skip_update_version",
    // Launch at login: an item in this machine's OS login items.
    "autostart_set",
    // Purge: deletes a session / project in the Trash for good (logs,
    // transcripts, links, audit). A Controller may only move to / out of the Trash.
    "purge_run",
    "purge_project",
    // Storage cleanup: deletes old files, worktrees and Trash entries for good.
    "run_storage_cleanup",
    "clean_storage_selection",
    // The Sessions tab: walks every transcript store, and moves the picked sessions to the Trash.
    "list_storage_sessions",
    "trash_storage_sessions",
    // The one-time notice of an older data folder: meant for the person at this machine.
    "take_data_root_notice",
    // Compact: rewrites this machine's whole database (VACUUM).
    "compact_database",
    // Usage reset: hard-deletes every run (the Trash included) and the usage ledger.
    "reset_usage_stats",
    // Tool permissions: the one-time copy of this machine's webview storage into the
    // DB. A remote window's storage is the controlling machine's, never this one's.
    "import_project_tool_permissions",
    // Plumbing of the CONTROLLING side of a remote desktop: a remote window
    // calls these on its own machine (real invoke), never over the bridge. Run
    // here they would read / write arbitrary files of this machine.
    "stat_local_files",
    "read_local_file_chunk",
    "rdfile_register",
    "rdfile_respond",
    "rd_download_create",
    "rd_download_append",
    "rd_copy_secret",
    "snapshot_windows",
    "start_file_drag",
    // This machine's window focus (permission window hand-back).
    "permission_focus_capture",
    "permission_focus_release",
    // Secret notes auto-lock time: a controller must not make the vault stay open longer.
    "secret_vault_set_auto_lock",
    // Reading Slack DM threads (RT-27): a controller must not open this machine's DMs to itself.
    "set_slack_dm_read",
    "set_project_slack_dm_read",
    // Opening a downloaded Slack file with this machine's default app.
    "open_slack_file",
    // This machine's clipboard, which the secret vault copies secrets to.
    "read_clipboard_text", "read_clipboard_image",
    // File Transfer window, this machine's half (remote/transfer.rs).
    "local_fs_home", "local_fs_list", "local_fs_mkdir", "local_fs_rename", "local_fs_delete", "local_fs_walk",
    "local_fs_hash", "local_fs_write_begin", "local_fs_write_chunk", "local_fs_write_finish", "local_fs_write_abort",
    // An OS watcher on this machine; a Controller keeps the manual reload and the focus re-check.
    "start_file_viewer_watch",
    "stop_file_viewer_watch",
    // Google sign-in from another machine: the pasted address carries the sign-in code (AU-48).
    "submit_google_oauth_redirect",
    "cancel_google_oauth",
    // Note deadline reminders: this machine's notifications and the marks of what it showed.
    "note_reminders_list", "note_reminder_fire", "note_reminder_locked_fire",
    // This machine's window lifecycle: closing its windows and quitting the app
    // (answering the quit question ends the app).
    "close_window", "set_close_guard", "resolve_leave_check", "resolve_quit",
];

/// Whether `name` is refused to a Controller (see [`LOCAL_ONLY_COMMANDS`]).
pub fn is_local_only_command(name: &str) -> bool {
    LOCAL_ONLY_COMMANDS.contains(&name)
}

/// Whether the calling webview is the remote-desktop bridge.
pub fn from_remote_bridge<R: Runtime>(webview: &Webview<R>) -> bool {
    webview.label() == BRIDGE_LABEL
}

/// Whether an app command `cmd` invoked by webview `label` must be refused.
pub fn refuses_invoke(label: &str, cmd: &str) -> bool {
    label == BRIDGE_LABEL && is_local_only_command(cmd)
}

/// The app's `invoke_handler`: `handler` (the `generate_handler!` dispatcher)
/// behind the [`refuses_invoke`] gate.
pub fn gated<R: Runtime>(handler: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        let message = &invoke.message;
        if refuses_invoke(message.webview_ref().label(), message.command()) {
            tracing::warn!(event = "remote_bridge_invoke_denied", cmd = %message.command());
            invoke.resolver.reject(DENIED);
            return true;
        }
        handler(invoke)
    }
}

/// Whether the bridge may write setting `key`: only the allowlist in
/// [`crate::remote::setting_policy`]; every other key, new ones included, is
/// local-only.
pub fn remote_may_set_setting(key: &str) -> bool {
    crate::remote::setting_policy::may_set(key)
}

/// Commands that, run by a remote desktop, leave a trace in the Remote Control
/// audit (by name only — never their arguments): they take, mint, change or
/// drop credentials, reach the secret notes vault, or write skill / agent /
/// command links into a project's folders (agents and commands: their library
/// files too), merge a Conductor worker's branch into a project, write a
/// schedule, start / stop a dev server, or move sessions / projects to or out
/// of the Trash, or switch accounts / MCP servers / skills and rules for a
/// project or every project at once. `update_setting`
/// is audited too, with its key (see the relay handler).
const AUDITED_COMMANDS: &[&str] = &[
    // Accounts (tokens, cloud / CLI logins, OAuth clients).
    "create_github_account",
    "update_github_account",
    "validate_github_account",
    "delete_github_account",
    "create_gitlab_account",
    "update_gitlab_account",
    "validate_gitlab_account",
    "delete_gitlab_account",
    "create_aws_account",
    "update_aws_account",
    "validate_aws_account",
    "delete_aws_account",
    "aws_sso_login",
    "aws_sso_login_profile",
    "create_azure_account",
    "update_azure_account",
    "validate_azure_account",
    "delete_azure_account",
    "azure_login",
    "create_claude_account",
    "validate_claude_account",
    "delete_claude_account",
    "login_claude_account",
    "submit_claude_login_code",
    "create_codex_account",
    "validate_codex_account",
    "delete_codex_account",
    "login_codex_account",
    "add_google_account",
    "reauth_google_account",
    "validate_google_account",
    "delete_google_account",
    "google_forget_client",
    // MCP servers: env + header values in, or out in clear.
    "create_mcp_server",
    "update_mcp_server",
    // App-wide switch of a claude.ai connector row (it has no launch fields to update).
    "set_mcp_connector_enabled",
    "import_mcp_server",
    "export_mcp_server",
    // VPS servers: SSH key and passphrase.
    "create_vps_server",
    "update_vps_server",
    // Backups carry (or overwrite) every secret above.
    "export_settings_backup",
    "import_settings_backup",
    // Inbox API: its state (the bridge gets it without the bearer token).
    "get_inbox_api_info",
    // Skills: switching one on (or one engine of it) for a project.
    "apply_skill",
    // Rules: switching one on or off for a project (the Allocation matrix's chips).
    "apply_rule",
    "remove_rule_from_project",
    // Sync conflicts: "Overwrite" replaces the project's copy every session reads.
    "resolve_sync_conflict",
    "resolve_rule_sync_conflict",
    // Conductor: merging a worker's branch commits into the project's repository.
    "conductor_worker_merge",
    // Schedules: what a schedule runs, and in which mode (a remote save switches it off).
    "save_schedule",
    "delete_schedule",
    // Rewind: cuts the session's log (the conversation goes back; files are untouched).
    "rewind_run",
    // Re-sync: rebuilds the session's log from its transcript (app-only lines go).
    "resync_run",
    // Transcript export: writes a session's conversation to a file on this machine.
    "export_run_transcript",
    // Dev servers: start a command the project's repo declares, or stop one.
    "devserver_start",
    "devserver_stop",
    // Trash: sessions and projects moved to or out of it (a purge is local only).
    "trash_run",
    "restore_run",
    "trash_project",
    "restore_project",
    // Response styles: their text goes into every session's system prompt.
    "create_response_style",
    "update_response_style",
    "delete_response_style",
    "restore_builtin_styles",
    // Session flags: the definitions every project's sessions are labelled with
    // (`set_run_flag`, one session's label, `set_run_archived` and the unread
    // marks of `runs::unread` are not audited, like a pin).
    "create_session_flag",
    "update_session_flag",
    "delete_session_flag",
    "reorder_session_flags",
    "restore_default_session_flags",
    "set_project_flag_hidden",
    // MCP per session: which servers (and their credentials) the session gets.
    "set_run_mcp_override",
    // A project's defaults for new sessions: permission mode, style text, engine.
    "set_project_session_defaults",
    // The project's "long paste as a file" setting, kept with its other defaults.
    "set_project_paste_as_file",
    // Fork: creates a session from another one's conversation and settings.
    "fork_run",
    // Standing tool permissions: "Always allow" lets a tool run without asking in every
    // session of the project (audited with its decision, like a phone's `allow_always`).
    "set_project_tool_permission",
    // Models that are on: saving moves the defaults (global and per project) off a model now off.
    "save_enabled_models",
    // Routing policy (QO-06): "Update now" and "Go back to this version" change what new sessions read.
    "recompute_routing_policy",
    "revert_routing_policy",
    // The user's rating of a result card (QO-08): the next recompute counts it over every other signal.
    "set_routing_feedback",
    // MCP: dropping a server, and which servers (built-in ones too) a project's sessions get.
    "delete_mcp_server",
    "set_project_mcp_servers",
    "set_project_builtin_mcp_enabled",
    // Accounts: the default one, and which one (or none) a project's or a run's sessions use.
    "set_default_google_account",
    "set_default_claude_account",
    "set_project_claude_account",
    "set_default_codex_account",
    "set_run_claude_account",
    "set_run_codex_account",
    "set_project_github_account",
    "set_project_git_account_enabled",
    "set_project_cloud_account_enabled",
    "set_project_gitlab_account",
    "set_project_aws_account",
    "set_project_azure_account",
    // VPS servers: dropping one (and its SSH key).
    "delete_vps_server",
    // Conductor: how many workers run at once on this machine.
    "set_conductor_max_workers",
    // Project files: creating one, deleting a file or folder (the file policy still bounds where).
    "create_file",
    "delete_entry",
    // MCP: a remote test runs a saved server's command on this machine.
    "test_mcp_connection",
];

/// Vault commands too frequent or too bland to audit (status polls, the idle
/// lock pushed back while typing, the list of titles).
const UNAUDITED_SECRET_COMMANDS: &[&str] = &["secret_vault_status", "secret_vault_touch", "secret_notes_list"];

/// Whether a remote desktop running `name` is recorded in the audit (see
/// [`AUDITED_COMMANDS`]): those, and the secret notes vault (`secret_*`).
pub fn audited_command(name: &str) -> bool {
    AUDITED_COMMANDS.contains(&name)
        || name == "update_setting"
        || (name.starts_with("secret_") && !UNAUDITED_SECRET_COMMANDS.contains(&name))
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
