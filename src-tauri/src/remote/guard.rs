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
//! - [`refuses_invoke`]: the app's `invoke_handler` (lib.rs) refuses every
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
    // Inbox API: opening / closing its local listener.
    "set_inbox_api_enabled",
    // Feature switches: they start / stop services (the Inbox API listener,
    // Remote Control, …).
    "set_feature",
    "reset_features",
    // App-wide built-in MCP switch: `mcp_builtin_puppeteer_enabled` is a
    // feature switch, `mcp_builtin_google_enabled` half of one.
    "set_builtin_mcp_enabled",
    // Skills in this machine's HOME: every CLI run outside Puppeteer reads them.
    "set_skill_global",
    // Memory: `~/.claude/CLAUDE.md` and a project's CLAUDE.md / AGENTS.md go into every session.
    "memory_read",
    "memory_write",
    // Library: changing the skill / rule / command / agent files every session reads (scanning
    // and reading them stay remote-callable).
    "library_write",
    "library_delete",
    "library_duplicate_to_global",
    "library_create",
    // Library skills / rules: the same files, written through the typed commands.
    "create_skill",
    "update_skill",
    "delete_skill",
    "import_skill_zip",
    "create_rule",
    "update_rule",
    "delete_rule",
    "import_rule",
    // Turning Puppeteer's links into files across HOME and every project (UX-58), and its preview.
    "library_materialize_preview",
    "library_materialize",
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
    // Secret notes auto-lock time: a controller must not make the vault stay open longer.
    "secret_vault_set_auto_lock",
    // Reading Slack DM threads (RT-27): a controller must not open this machine's DMs to itself.
    "set_slack_dm_read",
    "set_project_slack_dm_read",
    // This machine's clipboard, which the secret vault copies secrets to.
    "read_clipboard_text",
    // File Transfer window, this machine's half (remote/transfer.rs).
    "local_fs_home", "local_fs_list", "local_fs_mkdir", "local_fs_rename", "local_fs_delete", "local_fs_walk",
    "local_fs_hash", "local_fs_write_begin", "local_fs_write_chunk", "local_fs_write_finish", "local_fs_write_abort",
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
/// sessions on this machine mid-turn), and the limits on unattended turns
/// (`runs::unattended`): a session Remote Control starts is one, so a
/// controller must not lift its own limits. The desktop notification switches
/// (`desktop_notify`) too: a controller must not silence what this machine
/// tells the person at it. Nor the routing policy update's own bookkeeping, nor
/// reading Slack DM threads (`slack_threads::dm`), nor the storage cleanup's age limit and record.
/// Nor what this machine runs: the Claude / Codex CLI paths, the extra arguments of every run,
/// the Inbox API's bearer token and the terminal app.
pub fn remote_may_set_setting(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with("remote_")
        && !key.starts_with(crate::features::PREFIX)
        && crate::features::owner(key).is_none()
        && key != "mcp_builtin_google_enabled"
        && key != crate::runs::quota_stop::SETTING
        && key != crate::runs::unattended::MAX_TURNS_SETTING
        && key != crate::runs::unattended::MAX_MINUTES_SETTING
        && key != "desktop_notify"
        && key != crate::commands::secret_vault::AUTO_LOCK_SETTING
        && key != crate::slack_threads::dm::SETTING
        && key != crate::storage_cleanup::DAYS_SETTING
        && key != crate::storage_cleanup::LAST_SETTING
        && !crate::runs::routing::update::is_bookkeeping(key)
        && key != "claude_path"
        && key != "codex_path"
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
    // Inbox API: its bearer token.
    "get_inbox_api_info",
    "regenerate_inbox_api_token",
    // Skills: switching one on (or one engine of it) for a project, or many at once.
    "apply_skill",
    "apply_skill_bulk",
    // Agents / Commands: the library files and their links into projects.
    "create_library_item",
    "update_library_item",
    "delete_library_item",
    "apply_library_item",
    "remove_library_item_from_project",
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
    // (`set_run_flag`, one session's label, is not audited, like a pin).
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
    // Accounts: the default one, and which one (or none) a project's sessions use.
    "set_default_google_account",
    "set_default_claude_account",
    "set_project_claude_account",
    "set_default_codex_account",
    "set_project_codex_account",
    "set_project_github_account",
    "set_project_git_account_enabled",
    "set_project_cloud_account_enabled",
    "set_project_gitlab_account",
    "set_project_aws_account",
    "set_project_azure_account",
    // VPS servers: dropping one (and its SSH key).
    "delete_vps_server",
    // Skills / rules / groups written into every project at once.
    "apply_skill_to_all_projects",
    "reapply_skills",
    "apply_rule_to_all_projects",
    "reapply_rules",
    "apply_group_to_all_projects",
    // Conductor: how many workers run at once on this machine.
    "set_conductor_max_workers",
    // Project files: creating one, deleting a file or folder (the file policy still bounds where).
    "create_file",
    "delete_entry",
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
/// the log folder (`remote_fs_log_dir`) and long pastes saved as `.txt`
/// (`commands::paste_as_file`). Never credentials.
const ALLOWED_APP_DIRS: &[&str] = &["slack-threads", "logs", "pastes"];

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
        let app_data = app.path().app_data_dir().ok();
        Self::new(home.as_deref(), app_data.as_deref())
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
mod tests {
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
            "set_inbox_api_enabled",
            "set_feature",
            "reset_features",
            "set_builtin_mcp_enabled",
            "set_skill_global",
            "library_write",
            "library_delete",
            "library_duplicate_to_global",
            "library_create",
            "library_materialize_preview",
            "library_materialize",
            "library_config_scan",
            "list_import_sources",
            "scan_import_source",
            "import_candidates",
            "set_schedule_enabled",
            "run_schedule_now",
            "install_update",
            "purge_run",
            "purge_project",
            "snapshot_windows",
            "autostart_set",
        ] {
            assert!(is_local_only_command(name), "{name}");
        }
    }

    #[test]
    fn everything_else_is_available_over_ipc() {
        // Full control: credentials, the vault, backups and settings included.
        for name in [
            "list_runs",
            "list_server_projects",
            "start_run",
            "send_user_message",
            "list_github_accounts",
            "create_github_account",
            "validate_gitlab_account",
            "update_aws_account",
            "aws_sso_login_profile",
            "azure_login",
            "login_claude_account",
            "submit_claude_login_code",
            "list_codex_accounts",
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
            "regenerate_inbox_api_token",
            "secret_notes_list",
            "secret_note_reveal",
            "secret_vault_unlock",
            "secret_note_from_note",
            "remote_status",
            "remote_end_session",
            "remote_fs_read",
            "add_todo",
            "update_setting",
            "set_project_builtin_mcp_enabled",
            "search_run_log",
            "list_skill_allocation",
            "apply_skill",
            "plan_skill_bulk",
            "apply_skill_bulk",
            "list_effective_skills",
            "library_scan",
            "library_read",
            "search_sessions",
            "list_library_items",
            "apply_library_item",
            "list_library_allocation",
            "apply_rule",
            "remove_rule_from_project",
            "conductor_worker_diff",
            "conductor_worker_merge",
            "list_schedules",
            "save_schedule",
            "delete_schedule",
            "check_update",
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
            "aws_sso_login",
            "update_mcp_server",
            "export_mcp_server",
            "update_vps_server",
            "export_settings_backup",
            "regenerate_inbox_api_token",
            "secret_note_reveal",
            "secret_note_copy",
            "secret_vault_unlock",
            "update_setting",
            "apply_skill",
            "apply_skill_bulk",
            "create_library_item",
            "update_library_item",
            "delete_library_item",
            "apply_library_item",
            "remove_library_item_from_project",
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
            // MCP, accounts, VPS, bulk applies, Conductor and project files.
            "delete_mcp_server",
            "set_project_mcp_servers",
            "set_project_builtin_mcp_enabled",
            "set_default_google_account",
            "set_default_claude_account",
            "set_project_claude_account",
            "set_default_codex_account",
            "set_project_codex_account",
            "set_project_github_account",
            "set_project_git_account_enabled",
            "set_project_cloud_account_enabled",
            "set_project_gitlab_account",
            "set_project_aws_account",
            "set_project_azure_account",
            "delete_vps_server",
            "apply_skill_to_all_projects",
            "reapply_skills",
            "apply_rule_to_all_projects",
            "reapply_rules",
            "apply_group_to_all_projects",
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
            "list_skill_allocation",
            "plan_skill_bulk",
            "list_effective_skills",
            "list_github_accounts",
            "secret_vault_touch",
            "secret_vault_status",
            "secret_notes_list",
            "search_run_log",
            "search_sessions",
            "list_library_items",
            "get_library_item",
            "get_applied_library_items",
            "list_library_allocation",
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
            "get_run_mcp",
            "list_project_tool_permissions",
            "scan_sync_conflicts",
            "list_project_sync_conflicts",
            "read_sync_conflict_sides",
            "get_run_edit_records",
        ] {
            assert!(!audited_command(name), "{name}");
        }
    }

    #[test]
    fn local_only_and_audited_commands_are_registered() {
        // A renamed command would silently fall off the list.
        let lib = include_str!("../lib.rs");
        let handler = &lib[lib.find("generate_handler![").expect("generate_handler! in lib.rs")..];
        for name in LOCAL_ONLY_COMMANDS.iter().chain(AUDITED_COMMANDS) {
            assert!(
                handler.lines().any(|l| l.trim().trim_end_matches(',').rsplit("::").next() == Some(name)),
                "{name} is not in generate_handler!"
            );
        }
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
        let lib = include_str!("../lib.rs");
        assert!(lib.contains(".invoke_handler(remote::guard::gated(tauri::generate_handler!["), "lib.rs must wrap generate_handler! with guard::gated");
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
                for label in ["remote-desktop", "remote-session-abc", "remote-fileviewer-x", "remote-item-list-todo"] {
                    assert!(windows.iter().any(|w| window_matches(w, label)), "{label}");
                }
            }
        }
    }

    #[test]
    fn remote_settings_are_all_but_remote_controls_own_and_feature_switches() {
        for key in [
            "theme",
            "language",
            "default_engine",
            "claude_model",
            // The fallback model (AC-17), like the other model keys.
            "claude_fallback_model",
            "default_permission_mode",
            "node_path",
            "project_path_map",
            "member",
            "secret_salt",
            "translate_engine",
            // Usage quota tiers: the warning one follows the block ones.
            "budget_5h_percent",
            "quota_warn_percent",
            "focus.work_start",
            "featured",
            // Command palette layout: a UI preference, like the theme.
            "palette.config",
            // Menu shortcuts: a UI preference too; a system key written there never
            // reaches the menu (`src/lib/keymap.ts` drops it).
            "keymap.config",
            // Models that are on (V3-62): a user setting; `update_setting` audits it with its key.
            "enabled_models",
        ] {
            assert!(remote_may_set_setting(key), "{key}");
        }
        for key in [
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
            // The limits on unattended turns (AC-23), Remote Control starts included.
            "unattended_max_turns",
            "unattended_max_minutes",
            // The desktop notification switches.
            "desktop_notify",
            // The Secret notes auto-lock time (V3-41).
            "secret_vault.auto_lock_minutes",
            // Reading Slack DM threads (RT-27).
            "slack_dm_read",
            // What runs on this machine: the CLI binaries, every run's extra arguments, the
            // Inbox API's bearer token, the terminal app.
            "claude_path",
            "codex_path",
            "extra_args",
            "inbox_api_token",
            "terminal_app",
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
}

#[cfg(test)]
#[path = "guard_command_tests.rs"]
mod command_tests;
