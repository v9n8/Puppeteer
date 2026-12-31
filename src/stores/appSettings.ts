import { defineStore } from 'pinia'
import { ref } from 'vue'
import { emit, listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { notifySettingsChanged, startSettingsSync } from '@/lib/settingsSync'

/**
 * Reactive mirror of the backend `AppSettings`, loaded once and shared across
 * components that need settings outside of the Settings screen (the context
 * meter and the token-budget badge). SettingsView still owns editing; it calls
 * `refresh()` after persisting so this store stays in sync.
 */
export interface AppSettings {
  default_engine: string
  claude_path: string
  codex_path: string
  claude_model: string
  codex_model: string
  extra_args: string
  theme: string
  language: string
  color_theme: string
  /** First column of every calendar: 'monday' (default) | 'sunday'; read with `useWeekStart` (composables/useWeekStart.ts). */
  week_start: string
  default_permission_mode: string
  /** Default reasoning effort for new runs ('' = engine decides); see lib/engineOptions.ts EFFORT_LEVELS. */
  default_effort: string
  /** Default response style of new sessions ('' = none): a built-in key or a style id (lib/responseStyles). UI in UX-18. */
  default_style: string
  /** Worker cap of a new session, '1'–'100' (default '3'); read with `defaultWorkerCap` (lib/workerCap.ts). */
  default_max_workers: string
  /** Effort of a worker a session starts without naming one: a level, or 'inherit' (default 'medium'). */
  worker_effort: string
  /** Model of a Claude session's sub-agents ('' = the session's); sets CLAUDE_CODE_SUBAGENT_MODEL. */
  claude_subagent_model: string
  /** Effort of those sub-agents: 'low' | 'medium' | 'high' | 'inherit' (default 'medium'). */
  claude_subagent_effort: string
  /** Auto-compact ceiling of a Claude session, e.g. '400k' ('' = off); sets CLAUDE_CODE_AUTO_COMPACT_WINDOW. */
  claude_auto_compact_window: string
  /** 'true' = send /compact shortly before a large Claude session's cache expires (default 'false', TR-16). */
  claude_precompact_before_expiry: string
  /** 'true' = a watched Claude run gets the verify-on-stop hook too (default 'false'); see runs::verify_on_stop. */
  claude_verify_on_stop_watched: string
  /** 'false' = a watched Claude run asks for no next-prompt suggestion (default 'true'); see runs::verify_on_stop. */
  claude_prompt_suggestions: string
  /** 'false' = a Claude run runs the command hooks of the user settings file (default 'true' = blocked); see runs::user_hooks. */
  claude_block_user_hooks: string
  terminal_app: string
  context_warn_percent: string
  context_limit_override: string
  budget_5h_percent: string
  budget_week_percent: string
  /** Quota warning tier in % ('' = off): toast + badge colour, never blocks. */
  quota_warn_percent: string
  /** 'true' = stop running sessions when a block threshold is reached (default 'false'). */
  quota_stop_running: string
  /** 'true' = continue a session by itself when the quota that blocked it resets (default 'false', TR-06). */
  quota_auto_resume: string
  /** Model calls one unattended turn (a schedule's, a Remote Control start) may make ('0' = no limit, default '200'). */
  unattended_max_turns: string
  /** Minutes one unattended turn may run ('0' = no limit, default '60'). */
  unattended_max_minutes: string
  claude_auto_balance: string
  claude_auto_balance_min_swap_minutes: string
  claude_auto_balance_swap_threshold_pct: string
  codex_auto_balance: string
  codex_auto_balance_min_swap_minutes: string
  codex_auto_balance_swap_threshold_pct: string
  translate_engine: string
  translate_model: string
  translate_codex_model: string
  translate_target_lang: string
  translate_style: string
  mcp_builtin_puppeteer_enabled: string
  mcp_builtin_google_enabled: string
  /** What quitting does with running sessions / leftover processes: 'ask' | 'stop_all' | 'keep_leftovers'. */
  quit_background_policy: string
  /** Newest version whose "What's new" notes were offered ('' = none yet); see lib/whatsNew.ts. */
  whats_new_seen_version: string
  /** Command palette layout as JSON (the `palette.config` row); parse with `parsePaletteConfig`. */
  palette_config: string
  /** Menu shortcuts the user changed, as JSON (the `keymap.config` row); parse with `parseKeymap`. */
  keymap_config: string
  /** Cmd/Ctrl+Enter sends, then opens the next unread session ('false' = off); see lib/composerKeys.ts. */
  keymap_send_and_next: string
  /** Desktop notification switches as JSON ('' = all on); parse with `parseDesktopNotify` (lib/desktopNotify.ts). */
  desktop_notify: string
  /** Models that are on per engine, as JSON (V3-62); parse with `parseEnabledModels` (lib/enabledModels.ts). */
  enabled_models: string
  /** Auto-clean files older than N days ('0' = off, else 7–3650, default '30'). */
  storage_cleanup_days: string
  /** Archive finished sessions idle for N days ('0' = off, the default, else 7–3650). */
  archive_auto_days: string
  /** Minutes a timed note deadline is reminded before it (default '15'), or 'off' for no note reminder; read with `parseLeadSetting` (lib/noteReminders.ts). */
  'notes.reminder_lead_minutes': string
  /** PR Inbox background check period in minutes ('0' = off, default '5'); read with `parsePollMinutes` (lib/prInboxPoll.ts). */
  'pr_inbox.poll_minutes': string
  /** PR Inbox re-review prompt: 'default' | 'custom' (default 'default'); read with `parseRereviewMode` (lib/prInboxRereview.ts). */
  'pr_inbox.rereview_prompt_mode': string
  /** The user's own re-review prompt ('' = the default prompt). */
  'pr_inbox.rereview_prompt': string
  /** 'true': set Done on runs whose GitHub PR ended (default 'false'); read with `parseAutoDone` (lib/autoDone.ts). */
  'pr_inbox.auto_done': string
  /** Calendars the Calendar screen shows, JSON array of `"<accountId>|<calendarId>"` ('' = Google's choice); read with `parseShownCalendars` (lib/calendarPicker.ts). */
  'calendar.shown_calendars': string
  /** '1' (default): the Calendar grid hides events I declined; '0' shows them faded. Read with `parseHideDeclined` (lib/calendarRsvp.ts). */
  'calendar.hide_declined': string
  /** Calendar reminders: '0' = off, else on ('' = unset); read with `readReminderSettings` (lib/calendarReminders.ts). */
  'calendar.reminder_enabled': string
  /** Minutes a calendar event is reminded before it: '5' | '10' | '15' | '30' | '60' (else 10). */
  'calendar.reminder_lead_minutes': string
  /** All-day events reminded at 09:00: '0' = off, else on. */
  'calendar.remind_all_day': string
  /** '1' while this machine refused the last calendar reminder (the bell popover's warning). */
  'calendar.reminder_blocked': string
  /** `"<accountId>|<calendarId>"` of the last event created in the editor ('' = none); read with `quickCreateDefaultCalendar` (lib/calendarQuickCreate.ts). */
  'calendar.last_calendar': string
}

export const useAppSettingsStore = defineStore('appSettings', () => {
  const settings = ref<AppSettings | null>(null)
  const loaded = ref(false)

  // One listener per window for the store's lifetime: a save made in another
  // window (the Settings window) re-reads here (lib/settingsSync.ts).
  let syncing = false
  // Reads may answer out of order (a save's own refresh and the `settings:changed`
  // one overlap): keep the newest. `settingsRead` numbers the read `settings` came
  // from, so the Settings form can skip one started before its own save (useSettingsForm).
  let readsStarted = 0
  const settingsRead = ref(0)
  async function refresh() {
    if (!syncing) {
      syncing = true
      void startSettingsSync(listen, refresh)
    }
    const read = ++readsStarted
    const next = await invoke<AppSettings>('get_settings')
    if (read < settingsRead.value) return
    settingsRead.value = read
    settings.value = next
    loaded.value = true
  }

  /** How many reads have started so far: a `settingsRead` above it is from a read started later. */
  function readCount() {
    return readsStarted
  }

  /** Call after a save succeeded so the other windows re-read `keys`. */
  function notifyChanged(keys: string[]) {
    return notifySettingsChanged(emit, keys)
  }

  /** Load once; subsequent calls are no-ops (use refresh() to force-reload). */
  async function ensureLoaded() {
    if (!loaded.value) await refresh()
  }

  return { settings, settingsRead, loaded, refresh, readCount, ensureLoaded, notifyChanged }
})
