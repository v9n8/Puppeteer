//! Which settings a paired remote desktop may write: `update_setting` from the bridge, a
//! settings backup the bridge imports, and the relay's audit row of either
//! ([`crate::remote::guard::remote_may_set_setting`] calls [`may_set`]).
//!
//! The rule is an allowlist: only the exact keys of [`REMOTE_SETTABLE`]. Every other key —
//! unknown, added later, or a new member of an allowed key's family (`palette.*`) — is
//! local-only until someone adds it here with a reason. A key nobody decided on therefore
//! stays on this machine instead of becoming remote-writable by default.
//!
//! [`LOCAL_ONLY`] and the other rules in `denied` are the denylist this allowlist replaced,
//! kept as a second fence: a key both listed here and denied stays refused (a test keeps the
//! two lists disjoint).

/// The settings a paired remote desktop may write, exact keys only (no prefixes).
pub const REMOTE_SETTABLE: &[&str] = &[
    // Appearance / UI preferences: they only change how this app looks.
    "theme",
    "language",
    "color_theme",
    "week_start",
    "palette.config",
    "keymap.config",
    "whats_new_seen_version",
    // Session defaults: the model / effort / style a new session starts with. The permission
    // mode is still capped from the bridge (`permission_ceiling::default_gate_bridge`).
    "default_engine",
    "claude_model",
    "claude_fallback_model",
    "codex_model",
    "codex_fallback_model",
    "default_permission_mode",
    "default_effort",
    "default_style",
    "enabled_models",
    // Conductor and sub-agent defaults.
    "default_max_workers",
    "worker_effort",
    "claude_subagent_model",
    "claude_subagent_effort",
    // Session behaviour the user tunes; none of them starts a turn by itself.
    "claude_auto_compact_window",
    "claude_verify_on_stop_watched",
    // Model routing switches (its bookkeeping stays refused: `runs::routing::update`).
    "routing.policy_enabled",
    "routing.escalation_enabled",
    "routing.auto_update",
    // Context and quota warnings and block tiers (the switch that stops running sessions
    // stays refused).
    "context_warn_percent",
    "context_limit_override",
    "budget_5h_percent",
    "budget_week_percent",
    "quota_warn_percent",
    // Account auto-balancer settings (its record of the last swap stays refused:
    // `commands::account_balance::is_bookkeeping`).
    "claude_auto_balance",
    "claude_auto_balance_min_swap_minutes",
    "claude_auto_balance_swap_threshold_pct",
    "codex_auto_balance",
    "codex_auto_balance_min_swap_minutes",
    "codex_auto_balance_swap_threshold_pct",
    // Translation.
    "translate_engine",
    "translate_model",
    "translate_codex_model",
    "translate_target_lang",
    "translate_style",
    // What quitting does with running sessions, and the note reminder lead.
    "quit_background_policy",
    crate::commands::note_reminders::LEAD_SETTING,
];

/// Exact keys the bridge may never write, even if someone allowlists one.
pub const LOCAL_ONLY: &[&str] = &[
    // The `google` MCP switch: it gates that MCP together with `integrations.google`.
    "mcp_builtin_google_enabled",
    // Stopping running sessions at the quota block tier: it kills sessions on this machine
    // mid-turn.
    crate::runs::quota_stop::SETTING,
    // Continuing a session after the quota resets, compacting before its cache expires: each
    // starts a turn nobody asked for.
    crate::runs::limit_resume::SETTING,
    crate::runs::precompact::SETTING,
    // The limits on unattended turns: a session Remote Control starts is one, so a controller
    // must not lift its own limits.
    crate::runs::unattended::MAX_TURNS_SETTING,
    crate::runs::unattended::MAX_MINUTES_SETTING,
    // The desktop notification switches: a controller must not silence what this machine
    // tells the person at it.
    "desktop_notify",
    // The Secret notes auto-lock time and reading Slack DM threads.
    crate::commands::secret_vault::AUTO_LOCK_SETTING,
    crate::slack_threads::dm::SETTING,
    // The storage cleanup's and the auto-archive's age limit and record.
    crate::storage_cleanup::DAYS_SETTING,
    crate::storage_cleanup::LAST_SETTING,
    crate::storage_cleanup::archive_auto::DAYS_SETTING,
    crate::storage_cleanup::archive_auto::LAST_SETTING,
    // What this machine runs: the Claude / Codex CLI paths, the node binary and the sidecar
    // scripts every run starts, the extra arguments of every run, the Inbox API's bearer
    // token and the terminal app.
    "claude_path",
    "codex_path",
    "node_path",
    "sidecar_path",
    "codex_sidecar_path",
    "extra_args",
    crate::inbox_api::TOKEN_SETTING_KEY,
    "terminal_app",
];

/// Whether the bridge may write setting `key`: allowlisted and not denied.
pub fn may_set(key: &str) -> bool {
    REMOTE_SETTABLE.contains(&key) && !denied(key)
}

/// The second fence: Remote Control's own keys (`remote_*`: relay URL, enabled, device id /
/// alias, Web Push recipients and events), every feature switch (`feature.*`, the seed flag
/// and the legacy keys the registry reads), the routing update's and the auto-balancers'
/// bookkeeping, and [`LOCAL_ONLY`].
fn denied(key: &str) -> bool {
    key.is_empty()
        || key.starts_with("remote_")
        || key.starts_with(crate::features::PREFIX)
        || crate::features::owner(key).is_some()
        || crate::runs::routing::update::is_bookkeeping(key)
        || crate::commands::account_balance::is_bookkeeping(key)
        || LOCAL_ONLY.contains(&key)
}

#[cfg(test)]
#[path = "setting_policy_tests.rs"]
mod tests;
