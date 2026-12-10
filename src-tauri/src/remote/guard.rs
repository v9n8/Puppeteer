//! What a remote-desktop Controller may NOT do on this machine, enforced where
//! the work happens.
//!
//! Policy: a paired remote desktop controls EVERYTHING the person at the
//! keyboard can (accounts, MCP servers, VPS, backups, settings, the secret
//! notes vault, files under HOME) — except Remote Control's own configuration,
//! so a Controller can neither lock the owner out nor erase its traces, and
//! except on-disk credentials, which no remote file read ever returns.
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
//! - [`remote_may_set_setting`]: `update_setting` from the bridge writes any
//!   setting but Remote Control's own and the feature switches (Inbox API
//!   included); a settings backup imported by the bridge skips the same keys.
//! - [`SecretPaths`]: file reads from the bridge never return on-disk
//!   credentials (Puppeteer's app data, `~/.ssh`, cloud CLI logins, a
//!   project's dotenv files, …).
//!
//! Commands that launch a run, or set a default permission mode, also refuse
//! `bypassPermissions` / `dontAsk` from the bridge
//! ([`crate::remote::permission_ceiling`]): such a run could read those
//! credentials itself.
//!
//! The bridge's plugin calls are bounded by its own capability
//! (`capabilities/remote-bridge.json`).

use std::path::{Component, Path, PathBuf};

use tauri::ipc::Invoke;
use tauri::{Manager, Runtime, Webview};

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
/// permissions into the DB, plus the plumbing of the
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
    // Auto-update: replaces this machine's app with a downloaded build.
    "install_update",
    // Launch at login: an item in this machine's OS login items.
    "autostart_set",
    // Purge: deletes a session / project in the Trash for good (logs,
    // transcripts, links, audit). A Controller may only move to / out of the Trash.
    "purge_run",
    "purge_project",
    // Storage cleanup: deletes old files, worktrees and Trash entries for good.
    "run_storage_cleanup",
    "clean_storage_selection",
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

/// Whether the bridge may write setting `key`: any but those deciding who can
/// reach this machine or what runs on it — Remote Control's own (`remote_*`:
/// relay URL, enabled, device id / alias, Web Push recipients and events) and
/// every feature switch: `feature.*` (the seed flag included) and the legacy
/// keys the registry reads (`inbox_api_enabled`, …), plus the `google` MCP
/// switch, which gates that MCP together with `integrations.google`, and the
/// switch that stops running sessions at the quota block tier (it kills
/// sessions on this machine mid-turn) and whether a session continues by
/// itself after the quota resets or compacts before its cache expires (each
/// starts a turn nobody asked for), and the limits on unattended turns
/// (`runs::unattended`): a session Remote Control starts is one, so a
/// controller must not lift its own limits. The desktop notification switches
/// (`desktop_notify`) too: a controller must not silence what this machine
/// tells the person at it. Nor the routing policy update's own bookkeeping (or the auto-balancers'), nor
/// reading Slack DM threads (`slack_threads::dm`), nor the storage cleanup's (and auto-archive's) age limit and record.
/// Nor what this machine runs: the Claude / Codex CLI paths, the node binary and the sidecar
/// scripts every run starts (`node_path`, `sidecar_path`, `codex_sidecar_path`), the extra
/// arguments of every run, the Inbox API's bearer token and the terminal app.
pub fn remote_may_set_setting(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with("remote_")
        && !key.starts_with(crate::features::PREFIX)
        && crate::features::owner(key).is_none()
        && key != "mcp_builtin_google_enabled"
        && key != crate::runs::quota_stop::SETTING
        && key != crate::runs::limit_resume::SETTING
        && key != crate::runs::precompact::SETTING
        && key != crate::runs::unattended::MAX_TURNS_SETTING
        && key != crate::runs::unattended::MAX_MINUTES_SETTING
        && key != "desktop_notify"
        && key != crate::commands::secret_vault::AUTO_LOCK_SETTING
        && key != crate::slack_threads::dm::SETTING
        && key != crate::storage_cleanup::DAYS_SETTING
        && key != crate::storage_cleanup::LAST_SETTING
        && key != crate::storage_cleanup::archive_auto::DAYS_SETTING
        && key != crate::storage_cleanup::archive_auto::LAST_SETTING
        && !crate::runs::routing::update::is_bookkeeping(key)
        && !crate::commands::account_balance::is_bookkeeping(key)
        && key != "claude_path"
        && key != "codex_path"
        && key != "node_path"
        && key != "sidecar_path"
        && key != "codex_sidecar_path"
        && key != "extra_args"
        && key != crate::inbox_api::TOKEN_SETTING_KEY
        && key != "terminal_app"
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
    // Rewind: overwrites and deletes workspace files, cuts the session's log.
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
    "trash_all_runs",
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

// ---- On-disk credentials ----------------------------------------------------

/// Directories under HOME holding credentials (keys, CLI logins, tokens).
/// Every OS's stores on every OS: a disk of another machine can be mounted
/// here, and a name that does not exist denies nothing.
const SECRET_HOME_DIRS: &[&str] = &[
    ".puppeteer",
    ".puppeteer-dev",
    ".ssh",
    ".aws",
    ".azure",
    ".codex",
    ".gnupg",
    ".kube",
    ".docker",
    ".password-store",
    // Terraform Cloud / registry API tokens.
    ".terraform.d",
    ".config/gh",
    ".config/glab-cli",
    ".config/gcloud",
    "Library/Keychains",
    // macOS: glab's config when the legacy `~/.config/glab-cli` is absent.
    "Library/Application Support/glab-cli",
    // Linux: GNOME Keyring (`$XDG_DATA_HOME/keyrings`, before 2012
    // `~/.gnome2/keyrings`) and KWallet.
    ".local/share/keyrings",
    ".gnome2/keyrings",
    ".local/share/kwalletd",
    // Windows: Credential Manager / Vault and the DPAPI master keys, user
    // certificates and private keys that unlock them.
    "AppData/Roaming/Microsoft/Credentials",
    "AppData/Local/Microsoft/Credentials",
    "AppData/Roaming/Microsoft/Vault",
    "AppData/Local/Microsoft/Vault",
    "AppData/Roaming/Microsoft/Protect",
    "AppData/Roaming/Microsoft/Crypto",
    "AppData/Roaming/Microsoft/SystemCertificates",
    // Windows: CLI logins kept under AppData instead of `.config` / `~/.gnupg`
    // (GnuPG: roaming by default, local on some installs).
    "AppData/Roaming/GitHub CLI",
    "AppData/Local/glab-cli",
    "AppData/Roaming/gcloud",
    "AppData/Roaming/gnupg",
    "AppData/Local/gnupg",
];

/// Readable parts of a [`SECRET_HOME_DIRS`] entry: Codex session transcripts
/// (the file viewer opens them, like `~/.claude/projects`).
const ALLOWED_HOME_DIRS: &[&str] = &[".codex/sessions", ".codex/archived_sessions"];

/// Credential files under HOME.
pub(crate) const SECRET_HOME_FILES: &[&str] = &[
    ".claude/.credentials.json",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    // Shell history (commands typed with a token in them), Vault's token, PostgreSQL passwords.
    ".zsh_history",
    ".bash_history",
    ".vault-token",
    ".pgpass",
];

/// HOME file-name prefixes holding credentials (`~/.claude.json` and its
/// `.backup` copies carry the Claude account).
pub(crate) const SECRET_HOME_FILE_PREFIXES: &[&str] = &[".claude.json"];

// A project's dotenv files, in any folder (`env_files::is_env_file`).
#[path = "guard_env_files.rs"]
mod env_files;

/// Puppeteer's own app data folders (prod and dev builds, all their accounts,
/// server keys, sandboxed CLI logins) are named after this identifier.
const APP_ID_PREFIX: &str = "io.github.v9n8.puppeteer";

/// Windows: the webview keeps its data (cookies, storage) in the local app
/// data dir (`%LOCALAPPDATA%\io.github.v9n8.puppeteer`), not next to the
/// roaming one Tauri calls app data. Elsewhere both are the same folder.
#[cfg(windows)]
const LOCAL_APP_DATA: &str = "AppData/Local";

/// Folders holding every user's home (`/Users`, `C:\Users`; Linux `/home`),
/// lower-cased.
#[cfg(target_os = "macos")]
const HOME_PARENTS: &[&str] = &["users"];
#[cfg(not(target_os = "macos"))]
const HOME_PARENTS: &[&str] = &["users", "home"];

/// Where an app's data folder lies in a home: Tauri's data dirs.
#[cfg(target_os = "macos")]
const APP_DATA_BASES: &[&str] = &["Library/Application Support"];
#[cfg(not(target_os = "macos"))]
const APP_DATA_BASES: &[&str] = &["Library/Application Support", ".local/share", "AppData/Roaming", "AppData/Local"];

/// Readable parts of this app's data dir: Slack thread downloads (previews),
/// the log folder (`remote_fs_log_dir`) and long pastes saved as `.txt` or queued
/// images (`commands::paste_as_file`; `save_pasted_image` is allowed). Never credentials.
pub(crate) const ALLOWED_APP_DIRS: &[&str] = &["slack-threads", "logs", "pastes"];

/// Backup stores, anywhere (a Time Machine disk holds copies of every
/// credential store above): folder names, and bundle extensions.
const BACKUP_NAMES: &[&str] = &["backups.backupdb", ".timemachine", ".mobilebackups", "com.apple.timemachine.localsnapshots"];
const BACKUP_SUFFIXES: &[&str] = &[".backupbundle", ".sparsebundle"];

/// macOS: the data volume's firmlink. `/Users/x` and
/// `/System/Volumes/Data/Users/x` are the same files, and `canonicalize` keeps
/// whichever form it was given. No path elsewhere starts with it.
pub const DATA_VOLUME: &str = "/System/Volumes/Data";

/// A file's identity: (device, inode) — on Windows (volume serial, file id).
/// Matching on it sees through every alias of a path (firmlinks, hard links,
/// junctions, case, bind mounts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId(u64, u128);

impl FileId {
    /// The device (Windows: volume) the file lives on.
    pub fn dev(&self) -> u64 {
        self.0
    }

    /// `None` when `path` does not exist (or its file system has no ids).
    pub fn of(path: &Path) -> Option<FileId> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(path).ok().map(|m| FileId(m.dev(), u128::from(m.ino())))
        }
        #[cfg(windows)]
        {
            windows_file_id(path)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = path;
            None
        }
    }
}

/// `GetFileInformationByHandleEx(FileIdInfo)`: the 128-bit id, as the 64-bit
/// index of `GetFileInformationByHandle` is not unique on ReFS (Dev Drives).
/// Declared here because std's `MetadataExt::file_index` is still unstable.
#[cfg(windows)]
fn windows_file_id(path: &Path) -> Option<FileId> {
    use std::ffi::c_void;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    /// `FILE_ID_INFO` (winbase.h).
    #[repr(C)]
    struct FileIdInfo {
        volume_serial_number: u64,
        file_id: [u8; 16],
    }
    /// `FILE_INFO_BY_HANDLE_CLASS::FileIdInfo`.
    const FILE_ID_INFO: i32 = 18;
    /// Lets a directory be opened; links and junctions are followed.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(file: *mut c_void, class: i32, info: *mut c_void, size: u32) -> i32;
    }

    // No access rights asked (like std's `fs::metadata`): the file is only queried.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    let mut info = FileIdInfo { volume_serial_number: 0, file_id: [0; 16] };
    // SAFETY: `info` is a FILE_ID_INFO of the size passed, `file` stays open.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO,
            (&mut info as *mut FileIdInfo).cast(),
            std::mem::size_of::<FileIdInfo>() as u32,
        )
    };
    (ok != 0).then(|| FileId(info.volume_serial_number, u128::from_le_bytes(info.file_id)))
}

/// `path` without the [`DATA_VOLUME`] prefix (`/System/Volumes/Data/Users/x`
/// → `/Users/x`); unchanged otherwise.
pub fn strip_data_volume(path: &Path) -> PathBuf {
    match path.strip_prefix(DATA_VOLUME) {
        Ok(rest) => Path::new("/").join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// The paths a remote-desktop read must never return.
///
/// Matching is on canonical paths, component by component and
/// case-insensitively (macOS volumes usually are), so `..`, symlinks and case
/// games all land on the real location first.
#[derive(Debug, Clone)]
pub struct SecretPaths {
    home: Option<PathBuf>,
    dirs: Vec<PathBuf>,
    allowed: Vec<PathBuf>,
    files: Vec<PathBuf>,
    /// Folders whose children named `io.github.v9n8.puppeteer*` are denied (where the
    /// app data dir lives).
    app_parents: Vec<PathBuf>,
    /// The same stores by identity (those that exist), for [`Self::denies`]'s
    /// ancestor walk.
    dir_ids: Vec<FileId>,
    allowed_ids: Vec<FileId>,
    file_ids: Vec<FileId>,
    app_parent_ids: Vec<FileId>,
}

impl SecretPaths {
    /// Policy for a given HOME and this app's data dir.
    pub fn new(home: Option<&Path>, app_data: Option<&Path>) -> Self {
        Self::build(home, app_data, &[])
    }

    /// Policy for a given HOME and data root: the active root plays the app data dir (its
    /// allowed parts readable), and both builds' legacy app data dirs are denied whole, active
    /// or not.
    pub fn with_data_root(home: Option<&Path>, root: &crate::data_root::DataRoot) -> Self {
        Self::build(home, Some(root.root()), &root.legacy_app_data_dirs())
    }

    /// [`Self::new`] plus `extra_dirs` denied like a credential store.
    fn build(home: Option<&Path>, app_data: Option<&Path>, extra_dirs: &[PathBuf]) -> Self {
        let mut p = SecretPaths {
            home: None,
            dirs: Vec::new(),
            allowed: Vec::new(),
            files: Vec::new(),
            app_parents: Vec::new(),
            dir_ids: Vec::new(),
            allowed_ids: Vec::new(),
            file_ids: Vec::new(),
            app_parent_ids: Vec::new(),
        };
        if let Some(home) = home {
            for h in both_forms(home) {
                p.dirs.extend(SECRET_HOME_DIRS.iter().flat_map(|d| both_forms(&join_rel(&h, d))));
                p.allowed.extend(ALLOWED_HOME_DIRS.iter().flat_map(|d| both_forms(&join_rel(&h, d))));
                p.files.extend(SECRET_HOME_FILES.iter().flat_map(|f| both_forms(&join_rel(&h, f))));
                #[cfg(windows)]
                p.app_parents.extend(both_forms(&join_rel(&h, LOCAL_APP_DATA)));
            }
            p.home = Some(canonical_or_self(home));
        }
        if let Some(app_data) = app_data {
            p.dirs.extend(both_forms(app_data));
            p.allowed.extend(ALLOWED_APP_DIRS.iter().flat_map(|d| both_forms(&app_data.join(d))));
            p.app_parents.extend(app_data.parent().into_iter().flat_map(both_forms));
        }
        p.dirs.extend(extra_dirs.iter().flat_map(|d| both_forms(d)));
        let ids = |paths: &[PathBuf]| paths.iter().filter_map(|x| FileId::of(x)).collect::<Vec<_>>();
        p.dir_ids = ids(&p.dirs);
        p.allowed_ids = ids(&p.allowed);
        p.file_ids = ids(&p.files);
        p.app_parent_ids = ids(&p.app_parents);
        p
    }

    /// The policy of this machine.
    pub fn for_app<R: Runtime>(app: &tauri::AppHandle<R>) -> Self {
        let home = app.path().home_dir().ok();
        Self::with_data_root(home.as_deref(), &crate::data_root::get())
    }

    /// Whether `path` (already canonical) is or lies under a credential store:
    /// by name (also with the [`DATA_VOLUME`] prefix dropped) or by identity —
    /// the closest ancestor that is a store, or an allowed part of one, decides.
    pub fn denies(&self, path: &Path) -> bool {
        self.denies_by_name(path) || self.denies_by_name(&strip_data_volume(path)) || self.denies_by_id(path)
    }

    fn denies_by_id(&self, path: &Path) -> bool {
        let mut first = true;
        for ancestor in path.ancestors() {
            let Some(id) = FileId::of(ancestor) else {
                first = false;
                continue;
            };
            if first && self.file_ids.contains(&id) {
                return true;
            }
            first = false;
            if self.allowed_ids.contains(&id) {
                return false;
            }
            if self.dir_ids.contains(&id) {
                return true;
            }
            let named_app = ancestor
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(APP_ID_PREFIX));
            if named_app && ancestor.parent().and_then(FileId::of).is_some_and(|pid| self.app_parent_ids.contains(&pid)) {
                return true;
            }
        }
        false
    }

    fn denies_by_name(&self, path: &Path) -> bool {
        if path.file_name().is_some_and(|n| env_files::is_env_file(&n.to_string_lossy())) {
            return true;
        }
        if self.in_backup_or_other_home(path) {
            return true;
        }
        if self.files.iter().any(|f| same_path(path, f)) {
            return true;
        }
        if let Some(home) = &self.home {
            let in_home = path.parent().is_some_and(|parent| same_path(parent, home));
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if in_home && SECRET_HOME_FILE_PREFIXES.iter().any(|pre| name.starts_with(pre)) {
                return true;
            }
        }
        let allowed = self.allowed.iter().any(|a| is_under(path, a));
        for parent in &self.app_parents {
            if let Some(child) = child_under(path, parent) {
                if child.to_lowercase().starts_with(APP_ID_PREFIX) && !allowed {
                    return true;
                }
            }
        }
        let denied = self.dirs.iter().any(|d| is_under(path, d));
        denied && !allowed
    }

    /// Whether `path` is in a backup store, or in a credential store of a home
    /// other than this user's (`…/Users/<name>/.ssh`, `…/Users/<name>/Library/
    /// Application Support/io.github.v9n8.puppeteer*`, …) — the internal disk of another
    /// Mac or a backup mounted under `/Volumes`. By name: those are not ours.
    fn in_backup_or_other_home(&self, path: &Path) -> bool {
        let p = parts(&strip_data_volume(path));
        if p.iter().any(|c| BACKUP_NAMES.contains(&c.as_str()) || BACKUP_SUFFIXES.iter().any(|s| c.ends_with(s))) {
            return true;
        }
        let own = self.home.as_deref().map(parts);
        let split = |rel: &str| -> Vec<String> { rel.split('/').map(str::to_lowercase).collect() };
        let starts = |rest: &[String], rel: &str| {
            let r = split(rel);
            rest.len() >= r.len() && rest[..r.len()] == r[..]
        };
        for i in 0..p.len().saturating_sub(2) {
            if !HOME_PARENTS.contains(&p[i].as_str()) || own.as_deref() == Some(&p[..i + 2]) {
                continue;
            }
            let rest = &p[i + 2..];
            if ALLOWED_HOME_DIRS.iter().any(|d| starts(rest, d)) {
                continue;
            }
            let app = APP_DATA_BASES.iter().any(|base| {
                starts(rest, base) && rest.get(split(base).len()).is_some_and(|n| n.starts_with(APP_ID_PREFIX))
            });
            if app
                || SECRET_HOME_DIRS.iter().any(|d| starts(rest, d))
                || SECRET_HOME_FILES.iter().any(|f| split(f) == rest)
                || (rest.len() == 1 && SECRET_HOME_FILE_PREFIXES.iter().any(|pre| rest[0].starts_with(pre)))
            {
                return true;
            }
        }
        false
    }

    /// Every credential store this policy knows that exists, Puppeteer's app data
    /// folders included: what a rename / delete must never take along.
    pub fn protected(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.dirs.iter().chain(&self.files).filter(|p| p.exists()).cloned().collect();
        for parent in &self.app_parents {
            let Ok(entries) = std::fs::read_dir(parent) else { continue };
            out.extend(
                entries
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().to_lowercase().starts_with(APP_ID_PREFIX))
                    .map(|e| e.path()),
            );
        }
        if let Some(home) = &self.home {
            if let Ok(entries) = std::fs::read_dir(home) {
                out.extend(
                    entries
                        .flatten()
                        .filter(|e| {
                            let n = e.file_name().to_string_lossy().to_lowercase();
                            SECRET_HOME_FILE_PREFIXES.iter().any(|pre| n.starts_with(pre))
                        })
                        .map(|e| e.path()),
                );
            }
        }
        out
    }

    /// Resolve `raw` (symlinks, `..`, relative to the process cwd) and refuse
    /// a credential store. Returns the canonical path: open THAT, not `raw`,
    /// so a link swapped in after the check is not followed.
    pub fn check(&self, raw: &str) -> Result<PathBuf, String> {
        let canonical = Path::new(raw).canonicalize().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("not found: {raw}"),
            std::io::ErrorKind::PermissionDenied => format!("permission denied: {raw}"),
            _ => format!("{raw}: {e}"),
        })?;
        if self.denies(&canonical) {
            // `permission denied` maps to a 403 in the remote file proxy.
            return Err(format!("permission denied: {raw} (not readable from a remote desktop)"));
        }
        Ok(canonical)
    }
}

/// The path as given and its canonical form (when it exists and differs), so a
/// symlinked HOME or store is matched either way.
fn both_forms(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if let Ok(c) = path.canonicalize() {
        if c != path {
            out.push(c);
        }
    }
    out
}

/// `base` joined with a `/`-separated `rel`, one component at a time: under a
/// Windows `\\?\` path (what `canonicalize` returns there) `/` is no separator.
fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |p, c| p.join(c))
}

fn canonical_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Normal components, lower-cased (`/`, `.` and prefixes dropped).
fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            Component::ParentDir => Some("..".to_string()),
            _ => None,
        })
        .collect()
}

fn is_under(path: &Path, root: &Path) -> bool {
    let (p, r) = (parts(path), parts(root));
    p.len() >= r.len() && p[..r.len()] == r[..]
}

fn same_path(a: &Path, b: &Path) -> bool {
    parts(a) == parts(b)
}

/// The first component of `path` below `root`, if `path` is under it.
fn child_under(path: &Path, root: &Path) -> Option<String> {
    let (p, r) = (parts(path), parts(root));
    (p.len() > r.len() && p[..r.len()] == r[..]).then(|| p[r.len()].clone())
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
