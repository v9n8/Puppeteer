use crate::db::Db;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tauri::State;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppSettings {
    pub default_engine: String,
    pub claude_path: String,
    pub codex_path: String,
    /// Default model for Claude runs (SDK alias: ""=engine default, opus, sonnet, haiku).
    pub claude_model: String,
    /// Model a Claude run switches to while its own is overloaded or unavailable
    /// (AC-17): an SDK alias or id, a comma-separated list tried in order.
    /// Unset = [`DEFAULT_CLAUDE_FALLBACK_MODEL`]; "" = off.
    pub claude_fallback_model: String,
    /// Default model for Codex runs ("" = engine default, e.g. gpt-5-codex, gpt-5).
    pub codex_model: String,
    /// Model a Codex turn runs on once more when Codex servers are overloaded
    /// (`runs::codex_fallback`). "" (the default) = off.
    pub codex_fallback_model: String,
    pub extra_args: String,
    pub theme: String,
    /// UI language: "en" (default) | "vi".
    pub language: String,
    /// Named color palette: "default" or an id from `src/lib/colorThemes.ts`.
    pub color_theme: String,
    /// First column of every calendar: "monday" (default; also unset or unknown) | "sunday".
    pub week_start: String,
    pub default_permission_mode: String,
    /// Default reasoning effort for new runs: "low" | "medium" | "high" | "xhigh" |
    /// "max", or "" to let the engine decide. A run's own pick wins (`runs::resolve_effort`).
    pub default_effort: String,
    /// Response style of new sessions: a built-in key or a style id, "" for none.
    /// A run's own pick or stored style wins (`response_styles::resolve_run_style`).
    pub default_style: String,
    /// Worker cap of a new conductor, a whole number 1–100 as a string. Unset =
    /// `conductor::DEFAULT_MAX_WORKERS`; see `conductor::defaults::max_workers`.
    pub default_max_workers: String,
    /// Effort of a worker a conductor spawns without naming one: a level, or
    /// "inherit" for the new-session default. Unset = "medium"; see
    /// `conductor::defaults::worker_effort`.
    pub worker_effort: String,
    /// Model of the sub-agents a Claude session starts, when nothing names one:
    /// an alias or id, "" = the session's model. See `runs::subagent_env`.
    pub claude_subagent_model: String,
    /// Their effort: "low" | "medium" | "high", or "inherit" for the session's.
    /// Unset = "medium".
    pub claude_subagent_effort: String,
    /// Auto-compact ceiling of a Claude session, e.g. "400k"; "" = off (the
    /// CLI's own window); no row = `runs::compact_window::DEFAULT`.
    pub claude_auto_compact_window: String,
    /// "true" = send `/compact` shortly before a large Claude session's cache
    /// expires; "false" (default). See `runs::precompact`.
    pub claude_precompact_before_expiry: String,
    /// "true" = a Claude run somebody watches gets the verify-on-stop hook too;
    /// unset / "false" = only workers and unattended turns. See `runs::verify_on_stop`.
    pub claude_verify_on_stop_watched: String,
    /// "false" = a watched Claude run asks for no next-prompt suggestion;
    /// unset / anything else = on (default "true"). See `runs::verify_on_stop`.
    pub claude_prompt_suggestions: String,
    /// "false" = a Claude run runs the command hooks of the user settings file;
    /// unset / anything else = blocked (default "true"). See `runs::user_hooks`.
    pub claude_block_user_hooks: String,
    /// QO-06 routing switches (Settings › Routing): "true" | "false"; unset = on.
    /// See `runs::routing::policy`, `runs::routing::escalate`, `runs::routing::update`.
    #[serde(rename = "routing.policy_enabled")]
    pub routing_policy_enabled: String,
    #[serde(rename = "routing.escalation_enabled")]
    pub routing_escalation_enabled: String,
    #[serde(rename = "routing.auto_update")]
    pub routing_auto_update: String,
    /// Terminal app to open a project folder with, one of this OS's (`projects::terminal_apps`):
    /// "terminal" (Terminal.app) or "iterm" on macOS.
    pub terminal_app: String,
    /// Context-window meter: warn threshold as a percent string, e.g. "80".
    pub context_warn_percent: String,
    /// Context-window limit override in tokens ("" = auto-resolve from model).
    pub context_limit_override: String,
    /// Block new runs when the rolling 5h plan window reaches this percent
    /// ("" = don't enforce the 5h window).
    pub budget_5h_percent: String,
    /// Block new runs when the weekly plan window reaches this percent
    /// ("" = don't enforce the weekly window).
    pub budget_week_percent: String,
    /// Quota warning tier: warn (toast + badge colour) once a plan window reaches
    /// this percent ("" = off). Never blocks; see `stats::quota_warn_windows`.
    pub quota_warn_percent: String,
    /// Stop the running sessions of an engine / account once it reaches a block
    /// threshold above. "false" (default) | "true"; see `runs::quota_stop`.
    pub quota_stop_running: String,
    /// Continue a session by itself when the quota that blocked it resets.
    /// "false" (default) | "true"; see `runs::limit_resume`.
    pub quota_auto_resume: String,
    /// Model calls one unattended turn (a schedule's, a Remote Control start)
    /// may make, as a whole number; "0" = no limit. See `runs::unattended`.
    pub unattended_max_turns: String,
    /// Minutes one unattended turn may run; "0" = no limit.
    pub unattended_max_minutes: String,
    /// Auto-balance the default Claude account across managed accounts, so plan
    /// usage spreads instead of hammering one login. "true" (default) | "false".
    /// When on, new runs that aren't pinned to a project/account follow whichever
    /// account the balancer keeps as default.
    pub claude_auto_balance: String,
    /// Minimum minutes between two automatic default-account swaps (cooldown).
    /// Default "10". Prevents thrashing when many runs finish close together.
    pub claude_auto_balance_min_swap_minutes: String,
    /// Only auto-swap the default when the lightest account's load is at least
    /// this many points below the current default's (hysteresis). Default "10".
    pub claude_auto_balance_swap_threshold_pct: String,
    /// The same balancer for the Codex default account (AU-25): "false"
    /// (default) | "true". The shared `~/.codex` login is never picked.
    pub codex_auto_balance: String,
    /// Codex: minimum minutes between two load-based swaps. Default "10".
    pub codex_auto_balance_min_swap_minutes: String,
    /// Codex: the swap threshold, in points of load. Default "10".
    pub codex_auto_balance_swap_threshold_pct: String,
    /// Engine of translations outside a session ("claude" | "codex"); a
    /// session translates on its own engine.
    pub translate_engine: String,
    /// Claude model used for translations ("" = a fast default, haiku).
    pub translate_model: String,
    /// Codex model used for translations ("" = the Codex default).
    pub translate_codex_model: String,
    /// Default target language for translations (code or name, e.g. "vi").
    pub translate_target_lang: String,
    /// Translation style: "natural" | "literal" | "technical" | "formal" | "casual".
    pub translate_style: String,
    /// Inject the built-in `puppeteer` MCP server (notes + session recall + project
    /// context + VPS) into every run. "true" (default) | "false".
    pub mcp_builtin_puppeteer_enabled: String,
    /// Inject the built-in `google` MCP server when an account is connected.
    /// "true" | "false" (default).
    pub mcp_builtin_google_enabled: String,
    /// What quitting does while sessions or leftover background processes are
    /// still running: "ask" (default) | "stop_all" | "keep_leftovers". Read by
    /// `procs::quit`.
    pub quit_background_policy: String,
    /// Newest app version whose "What's new" notes were offered ("" = none yet).
    /// Per machine: left out of a backup (see `src/lib/whatsNew.ts`).
    pub whats_new_seen_version: String,
    /// Command palette (⌘K) groups, pins and hidden items, stored under the
    /// `palette.config` row as JSON ("" = defaults). The UI owns the shape
    /// (`src/lib/commandPalette.ts`); the backend only round-trips the string.
    pub palette_config: String,
    /// Shortcuts of the native menu's actions the user changed, stored under the
    /// `keymap.config` row as JSON ("" = defaults). The UI owns the shape and the
    /// checks (`src/lib/keymap.ts`); the backend only round-trips the string.
    pub keymap_config: String,
    /// `keymap.send_and_next` row: "false" turns off Cmd/Ctrl+Enter = send, then open
    /// the next unread session (anything else = on). Parsed in the UI
    /// (`src/lib/composerKeys.ts`); the backend only round-trips the string.
    pub keymap_send_and_next: String,
    /// Desktop OS notification switches per kind, stored under the `desktop_notify` row as JSON
    /// (`{"needs_you":true,"done":true,…}`; "" or a missing field = on). The UI owns the shape
    /// (`src/lib/desktopNotify.ts`); the backend only round-trips the string.
    pub desktop_notify: String,
    /// Models that are on per engine (Settings › Model), the normalized JSON
    /// `{"claude": [id…] | null, "codex": [id…] | null}`; `null` = all on. See
    /// `model_policy`. Settings › Model saves it with `save_enabled_models`.
    pub enabled_models: String,
    /// Auto-clean files older than this many days, as a whole number; "0" = off,
    /// else 7–3650 ("30" by default). Per machine; see `storage_cleanup`.
    pub storage_cleanup_days: String,
    /// Archive finished sessions idle for this many days; "0" = off (the default), else
    /// 7–3650. Per machine; see `storage_cleanup::archive_auto`.
    pub archive_auto_days: String,
    /// Minutes a note's timed deadline is reminded before it: "0" | "5" | "15" | "30" | "60" |
    /// "1440", or "off" (no note reminder); anything else reads as 15 (`parseLeadSetting`,
    /// src/lib/noteReminders.ts).
    #[serde(rename = "notes.reminder_lead_minutes")]
    pub notes_reminder_lead_minutes: String,
    /// PR Inbox poll period in minutes: "0" (off) | "2" | "5" | "15" | "30"; anything else
    /// reads as 5 (`pr_inbox::poller::poll_period`, `parsePollMinutes` in src/lib/prInboxPoll.ts).
    #[serde(rename = "pr_inbox.poll_minutes")]
    pub pr_inbox_poll_minutes: String,
    /// Which prompt a PR Inbox re-review sends: "default" | "custom" (anything else reads
    /// as default); see `pr_inbox::rereview::rereview_prompt`.
    #[serde(rename = "pr_inbox.rereview_prompt_mode")]
    pub pr_inbox_rereview_prompt_mode: String,
    /// The user's own re-review prompt; blank = the default prompt.
    #[serde(rename = "pr_inbox.rereview_prompt")]
    pub pr_inbox_rereview_prompt: String,
    /// "true": set Done on runs whose GitHub PR ended (`pr_inbox::auto_done`); default "false".
    #[serde(rename = "pr_inbox.auto_done")]
    pub pr_inbox_auto_done: String,
    /// Calendars the Calendar screen shows, as a JSON array of `"<accountId>|<calendarId>"`
    /// ("" = Google's own choice for every account); see `gcalendar::wanted_calendars`.
    /// Machine state, not in a backup: an import can give an account a new id.
    #[serde(rename = "calendar.shown_calendars")]
    pub calendar_shown_calendars: String,
    /// "1" (default): the Calendar grid hides events the user declined; "0" shows them faded.
    #[serde(rename = "calendar.hide_declined")]
    pub calendar_hide_declined: String,
    /// Calendar reminders: "0" = off, anything else on; "" = unset, so the frontend can still
    /// move the old per-window value in (`readReminderSettings`, src/lib/calendarReminders.ts).
    #[serde(rename = "calendar.reminder_enabled")]
    pub calendar_reminder_enabled: String,
    /// Minutes a calendar event is reminded before it: "5" | "10" | "15" | "30" | "60";
    /// anything else reads as 10 ("" = unset).
    #[serde(rename = "calendar.reminder_lead_minutes")]
    pub calendar_reminder_lead_minutes: String,
    /// All-day events reminded at 09:00: "0" = off, anything else on ("" = unset).
    #[serde(rename = "calendar.remind_all_day")]
    pub calendar_remind_all_day: String,
    /// "1" while this machine refused the last calendar reminder (the bell popover's warning).
    /// Machine state, not in a backup.
    #[serde(rename = "calendar.reminder_blocked")]
    pub calendar_reminder_blocked: String,
    /// `"<accountId>|<calendarId>"` the user last created an event in: the event editor's and
    /// quick create's default calendar ("" = the first writable account's primary).
    /// Machine state, not in a backup: an import can give an account a new id.
    #[serde(rename = "calendar.last_calendar")]
    pub calendar_last_calendar: String,
}

/// [`AppSettings::claude_fallback_model`] while the key is unset.
pub const DEFAULT_CLAUDE_FALLBACK_MODEL: &str = "sonnet";

/// `AppSettings` keys carried by a settings backup. `claude_path` / `codex_path` are left out:
/// they are machine-specific binary paths. Internal bookkeeping keys (usage snapshots, balancer
/// state, the `feature._seeded` flag…) are never exported. The feature switches
/// travel too, but come from the registry: see [`is_portable_setting`].
///
/// `saved_prompts` (the removed Prompt Templates) is gone from this list: an older backup may
/// still carry it, and the import skips it like any key not listed here. Its row stays in the DB.
pub const PORTABLE_SETTING_KEYS: &[&str] = &[
    "default_engine",
    "claude_model",
    "claude_fallback_model",
    "codex_model",
    "codex_fallback_model",
    "extra_args",
    "theme",
    "language",
    "color_theme",
    "week_start",
    "default_permission_mode",
    "default_effort",
    "default_style",
    "default_max_workers",
    "worker_effort",
    "claude_subagent_model",
    "claude_subagent_effort",
    "claude_auto_compact_window",
    "claude_precompact_before_expiry",
    "claude_verify_on_stop_watched",
    "claude_prompt_suggestions",
    // QO-06 routing switches (`runs::routing::policy`, `runs::routing::escalate`).
    "routing.policy_enabled",
    "routing.escalation_enabled",
    "routing.auto_update",
    "terminal_app",
    "context_warn_percent",
    "context_limit_override",
    "budget_5h_percent",
    "budget_week_percent",
    "quota_warn_percent",
    "quota_stop_running",
    "quota_auto_resume",
    "unattended_max_turns",
    "unattended_max_minutes",
    "claude_auto_balance",
    "claude_auto_balance_min_swap_minutes",
    "claude_auto_balance_swap_threshold_pct",
    "codex_auto_balance",
    "codex_auto_balance_min_swap_minutes",
    "codex_auto_balance_swap_threshold_pct",
    "translate_engine",
    "translate_model",
    "translate_codex_model",
    "translate_target_lang",
    "translate_style",
    "mcp_builtin_puppeteer_enabled",
    "mcp_builtin_google_enabled",
    "quit_background_policy",
    "desktop_notify",
    "enabled_models",
    // Secret notes auto-lock time (V3-41): applied again on the next vault status read.
    "secret_vault.auto_lock_minutes",
    // Note deadline reminders (NT-07b).
    crate::commands::note_reminders::LEAD_SETTING,
    // PR Inbox poll period (DV-60); its seen set (`pr_inbox.seen`) is machine state and stays.
    crate::pr_inbox::POLL_MINUTES_KEY,
    // PR Inbox re-review prompt choice and text (DV-61).
    crate::pr_inbox::rereview::REREVIEW_PROMPT_MODE_KEY,
    crate::pr_inbox::rereview::REREVIEW_PROMPT_KEY,
    // PR Inbox auto-Done switch (TU-12); the runs' PR links are machine state and stay.
    crate::pr_inbox::auto_done::AUTO_DONE_KEY,
    // GitHub Mentions mutes (DV-64); its run links and opened marks are machine state and stay.
    crate::github_mentions::MUTED_KEY,
    // Calendar "hide events I declined" switch: a preference, unlike the shown calendars.
    crate::commands::gcalendar::rsvp::HIDE_DECLINED_KEY,
    // Calendar reminder choices; whether this machine blocks them (`calendar.reminder_blocked`) stays.
    "calendar.reminder_enabled",
    "calendar.reminder_lead_minutes",
    "calendar.remind_all_day",
];

/// Key prefixes whose every row travels in a settings backup, for UI preferences stored as a
/// family of keys (`palette.config`, `keymap.config`, …).
pub const PORTABLE_SETTING_PREFIXES: &[&str] = &["palette.", "keymap."];

/// Whether a settings backup carries `key`: [`PORTABLE_SETTING_KEYS`], the keys under
/// [`PORTABLE_SETTING_PREFIXES`] and every key of the feature registry (`feature.*` and the
/// legacy keys it reads, such as `mcp_builtin_puppeteer_enabled`).
pub fn is_portable_setting(key: &str) -> bool {
    PORTABLE_SETTING_KEYS.contains(&key)
        || PORTABLE_SETTING_PREFIXES.iter().any(|p| key.len() > p.len() && key.starts_with(p))
        || crate::features::owner(key).is_some()
}

#[tauri::command]
pub async fn get_settings(db: State<'_, Db>) -> Result<AppSettings, String> {
    read_settings(db.inner()).await
}

pub(crate) async fn read_settings(db: &Db) -> Result<AppSettings, String> {
    let rows = sqlx::query("SELECT key, value FROM settings")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

    let mut settings = AppSettings {
        default_engine: "claude".to_string(),
        claude_path: "claude".to_string(),
        codex_path: "codex".to_string(),
        claude_model: "".to_string(),
        claude_fallback_model: DEFAULT_CLAUDE_FALLBACK_MODEL.to_string(),
        codex_model: "".to_string(),
        codex_fallback_model: "".to_string(),
        extra_args: "".to_string(),
        theme: "system".to_string(),
        language: "en".to_string(),
        color_theme: "default".to_string(),
        week_start: "monday".to_string(),
        default_permission_mode: "default".to_string(),
        default_effort: String::new(),
        default_style: String::new(),
        default_max_workers: crate::conductor::DEFAULT_MAX_WORKERS.to_string(),
        worker_effort: crate::conductor::defaults::DEFAULT_WORKER_EFFORT.to_string(),
        claude_subagent_model: String::new(),
        claude_subagent_effort: crate::runs::subagent_env::DEFAULT_EFFORT.to_string(),
        claude_auto_compact_window: crate::runs::compact_window::DEFAULT.to_string(),
        claude_precompact_before_expiry: "false".to_string(),
        claude_verify_on_stop_watched: "false".to_string(),
        claude_prompt_suggestions: "true".to_string(),
        claude_block_user_hooks: "true".to_string(),
        routing_policy_enabled: "true".to_string(),
        routing_escalation_enabled: "true".to_string(),
        routing_auto_update: "true".to_string(),
        terminal_app: String::new(),
        context_warn_percent: "80".to_string(),
        context_limit_override: "".to_string(),
        budget_5h_percent: "".to_string(),
        budget_week_percent: "".to_string(),
        quota_warn_percent: "".to_string(),
        quota_stop_running: "false".to_string(),
        quota_auto_resume: "false".to_string(),
        unattended_max_turns: crate::runs::unattended::DEFAULT_MAX_TURNS.to_string(),
        unattended_max_minutes: crate::runs::unattended::DEFAULT_MAX_MINUTES.to_string(),
        claude_auto_balance: "false".to_string(),
        claude_auto_balance_min_swap_minutes: "10".to_string(),
        claude_auto_balance_swap_threshold_pct: "10".to_string(),
        codex_auto_balance: "false".to_string(),
        codex_auto_balance_min_swap_minutes: "10".to_string(),
        codex_auto_balance_swap_threshold_pct: "10".to_string(),
        translate_engine: "claude".to_string(),
        translate_model: "".to_string(),
        translate_codex_model: "".to_string(),
        translate_target_lang: "vi".to_string(),
        translate_style: "natural".to_string(),
        mcp_builtin_puppeteer_enabled: "true".to_string(),
        mcp_builtin_google_enabled: "false".to_string(),
        quit_background_policy: "ask".to_string(),
        whats_new_seen_version: String::new(),
        palette_config: String::new(),
        keymap_config: String::new(),
        keymap_send_and_next: "true".to_string(),
        desktop_notify: String::new(),
        enabled_models: String::new(),
        storage_cleanup_days: crate::storage_cleanup::DEFAULT_DAYS.to_string(),
        archive_auto_days: "0".to_string(),
        notes_reminder_lead_minutes: "15".to_string(),
        pr_inbox_poll_minutes: "5".to_string(),
        pr_inbox_rereview_prompt_mode: "default".to_string(),
        pr_inbox_rereview_prompt: String::new(),
        pr_inbox_auto_done: "false".to_string(),
        calendar_shown_calendars: String::new(),
        calendar_hide_declined: "1".to_string(),
        calendar_reminder_enabled: String::new(),
        calendar_reminder_lead_minutes: String::new(),
        calendar_remind_all_day: String::new(),
        calendar_reminder_blocked: String::new(),
        calendar_last_calendar: String::new(),
    };

    for row in rows {
        let key: String = row.get("key");
        let value: String = row.get("value");
        match key.as_str() {
            "default_engine" => settings.default_engine = value,
            "claude_path" => settings.claude_path = value,
            "codex_path" => settings.codex_path = value,
            "claude_model" => settings.claude_model = value,
            "claude_fallback_model" => settings.claude_fallback_model = value,
            "codex_model" => settings.codex_model = value,
            "codex_fallback_model" => settings.codex_fallback_model = value,
            "extra_args" => settings.extra_args = value,
            "theme" => settings.theme = value,
            "language" => settings.language = value,
            "color_theme" => settings.color_theme = value,
            "week_start" => settings.week_start = value,
            "default_permission_mode" => settings.default_permission_mode = value,
            "default_effort" => settings.default_effort = value,
            "default_style" => settings.default_style = value,
            "default_max_workers" => settings.default_max_workers = value,
            "worker_effort" => settings.worker_effort = value,
            "claude_subagent_model" => settings.claude_subagent_model = value,
            "claude_subagent_effort" => settings.claude_subagent_effort = value,
            "claude_auto_compact_window" => settings.claude_auto_compact_window = value,
            crate::runs::precompact::SETTING => settings.claude_precompact_before_expiry = value,
            crate::runs::verify_on_stop::SETTING => settings.claude_verify_on_stop_watched = value,
            crate::runs::verify_on_stop::SUGGESTIONS_SETTING => settings.claude_prompt_suggestions = value,
            crate::runs::user_hooks::SETTING => settings.claude_block_user_hooks = value,
            "routing.policy_enabled" => settings.routing_policy_enabled = value,
            "routing.escalation_enabled" => settings.routing_escalation_enabled = value,
            "routing.auto_update" => settings.routing_auto_update = value,
            "terminal_app" => settings.terminal_app = value,
            "context_warn_percent" => settings.context_warn_percent = value,
            "context_limit_override" => settings.context_limit_override = value,
            "budget_5h_percent" => settings.budget_5h_percent = value,
            "budget_week_percent" => settings.budget_week_percent = value,
            "quota_warn_percent" => settings.quota_warn_percent = value,
            "quota_stop_running" => settings.quota_stop_running = value,
            "quota_auto_resume" => settings.quota_auto_resume = value,
            "unattended_max_turns" => settings.unattended_max_turns = value,
            "unattended_max_minutes" => settings.unattended_max_minutes = value,
            "claude_auto_balance" => settings.claude_auto_balance = value,
            "claude_auto_balance_min_swap_minutes" => {
                settings.claude_auto_balance_min_swap_minutes = value
            }
            "claude_auto_balance_swap_threshold_pct" => {
                settings.claude_auto_balance_swap_threshold_pct = value
            }
            "codex_auto_balance" => settings.codex_auto_balance = value,
            "codex_auto_balance_min_swap_minutes" => settings.codex_auto_balance_min_swap_minutes = value,
            "codex_auto_balance_swap_threshold_pct" => settings.codex_auto_balance_swap_threshold_pct = value,
            "translate_engine" => settings.translate_engine = value,
            "translate_model" => settings.translate_model = value,
            "translate_codex_model" => settings.translate_codex_model = value,
            "translate_target_lang" => settings.translate_target_lang = value,
            "translate_style" => settings.translate_style = value,
            "mcp_builtin_puppeteer_enabled" => settings.mcp_builtin_puppeteer_enabled = value,
            "mcp_builtin_google_enabled" => settings.mcp_builtin_google_enabled = value,
            "quit_background_policy" => settings.quit_background_policy = value,
            "whats_new_seen_version" => settings.whats_new_seen_version = value,
            "palette.config" => settings.palette_config = value,
            "keymap.config" => settings.keymap_config = value,
            "keymap.send_and_next" => settings.keymap_send_and_next = value,
            "desktop_notify" => settings.desktop_notify = value,
            "enabled_models" => settings.enabled_models = value,
            crate::storage_cleanup::DAYS_SETTING => settings.storage_cleanup_days = value,
            crate::storage_cleanup::archive_auto::DAYS_SETTING => settings.archive_auto_days = value,
            crate::commands::note_reminders::LEAD_SETTING => settings.notes_reminder_lead_minutes = value,
            crate::pr_inbox::POLL_MINUTES_KEY => settings.pr_inbox_poll_minutes = value,
            crate::pr_inbox::rereview::REREVIEW_PROMPT_MODE_KEY => settings.pr_inbox_rereview_prompt_mode = value,
            crate::pr_inbox::rereview::REREVIEW_PROMPT_KEY => settings.pr_inbox_rereview_prompt = value,
            crate::pr_inbox::auto_done::AUTO_DONE_KEY => settings.pr_inbox_auto_done = value,
            crate::commands::gcalendar::SHOWN_CALENDARS_KEY => settings.calendar_shown_calendars = value,
            crate::commands::gcalendar::rsvp::HIDE_DECLINED_KEY => settings.calendar_hide_declined = value,
            "calendar.reminder_enabled" => settings.calendar_reminder_enabled = value,
            "calendar.reminder_lead_minutes" => settings.calendar_reminder_lead_minutes = value,
            "calendar.remind_all_day" => settings.calendar_remind_all_day = value,
            "calendar.reminder_blocked" => settings.calendar_reminder_blocked = value,
            "calendar.last_calendar" => settings.calendar_last_calendar = value,
            _ => {}
        }
    }
    // Unset, or saved on another OS (a restored backup): this OS's default.
    settings.terminal_app =
        crate::commands::projects::resolve_terminal_app(std::env::consts::OS, &settings.terminal_app).to_string();
    // Unset or unreadable: every model is on.
    settings.enabled_models =
        crate::model_policy::EnabledModels::parse(Some(&settings.enabled_models)).to_json();

    Ok(settings)
}

/// Resolve the global default engine: the stored value trimmed, "claude" when it
/// is unset, blank or not a known engine ([`default_engine_value`]). Used by
/// run-creation paths now that engine is no longer stored per-project.
pub async fn resolve_default_engine(db: &Db) -> String {
    let value = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = 'default_engine'")
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    default_engine_value(value.as_deref())
}

/// The stored `default_engine` as a run uses it: trimmed, and `claude` when blank
/// or unknown, like the value the project page stars (`GlobalDefaults`).
pub fn default_engine_value(stored: Option<&str>) -> String {
    stored
        .map(str::trim)
        .filter(|v| crate::commands::session_defaults::ENGINES.contains(v))
        .unwrap_or("claude")
        .to_string()
}

#[tauri::command]
pub async fn update_setting(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    key: String,
    value: String,
) -> Result<(), String> {
    crate::commands::notifications::pause::refuse_raw_write(&key)?;
    // A switch's own key (`mcp_builtin_puppeteer_enabled`): tell the windows and services.
    if crate::features::owner(&key).is_some() {
        return crate::features::commands::write_legacy(&app, db.inner(), set_setting(db.inner(), &key, &value)).await;
    }
    set_setting(db.inner(), &key, &value).await?;
    crate::runs::precompact::on_setting_changed(&key, &value);
    crate::pr_inbox::on_setting_changed(&app, &key);
    crate::github_mentions::on_setting_changed(&app, &key);
    // A paired phone gets the models and the default permission mode again (UR-40).
    if key == crate::model_policy::SETTING || key == "default_permission_mode" {
        crate::model_policy::notify_changed(&app);
    }
    // Another executable is another source: its models need their own scan.
    if key == "claude_path" || key == "codex_path" {
        crate::commands::models::reconcile_soon(&app);
    }
    Ok(())
}

pub async fn set_setting(db: &Db, key: &str, value: &str) -> Result<(), String> {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// One setting, `None` when the key is missing. The error is kept for callers that
/// must tell "unset" from "unreadable"; the rest use [`get_setting`].
pub(crate) async fn try_get_setting(db: &Db, key: &str) -> Result<Option<String>, String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
}

/// Like [`try_get_setting`], but a failed read is logged and counts as unset.
pub(crate) async fn get_setting(db: &Db, key: &str) -> Option<String> {
    match try_get_setting(db, key).await {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(event = "setting_read_failed", key, error = %error);
            None
        }
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
