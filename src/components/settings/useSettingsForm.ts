// The `settings` table form shared by the Settings sections: the object every
// section binds to, its load, and the debounced auto-save.
//
// SettingsView creates it once (createSettingsForm) and each section injects it
// (useSettingsForm). Per-view rather than module state, so the watchers below
// stop when the view unmounts and a reopened Settings starts from a fresh load.
import { inject, provide, ref, watch, type InjectionKey, type Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import { useAppSettingsStore } from '@/stores/appSettings'
import { featureErrorMessage } from '@/lib/featureGate'
import { backendErrorText } from '@/lib/backendError'
import { TERMINAL_APPS, desktopOs } from '@/lib/terminalApps'
import { DEFAULT_WORKER_CAP } from '@/lib/workerCap'
import { DEFAULT_COMPACT_WINDOW } from '@/lib/compactWindow'
import { WEEK_START_SETTING } from '@/lib/weekStart'
import { isUnsavedEdit, normalizeFormSetting, settingsToFollow } from '@/lib/settingsFollow'
import { FOLLOWED_MODEL_KEYS } from '@/lib/globalDefaultWarning'
import { useConfirmBlockedFollowers } from './confirmBlockedFollowers'
import { logIgnored } from '@/lib/globalErrors'

// Read by other windows (Notes / capture calendars); Settings may be another window.
const NOTIFIED_KEYS = [WEEK_START_SETTING]

export interface AppSettings {
  default_engine: string
  claude_path: string
  codex_path: string
  claude_model: string
  claude_fallback_model: string
  codex_model: string
  codex_fallback_model: string
  extra_args: string
  theme: string
  language: string
  color_theme: string
  week_start: string
  default_permission_mode: string
  default_effort: string
  default_style: string
  default_max_workers: string
  worker_effort: string
  claude_subagent_model: string
  claude_subagent_effort: string
  claude_auto_compact_window: string
  claude_precompact_before_expiry: string
  claude_verify_on_stop_watched: string
  claude_prompt_suggestions: string
  claude_block_user_hooks: string
  /** QO-06 routing switches (Settings › Routing): "true" | "false". */
  'routing.policy_enabled': string
  'routing.escalation_enabled': string
  'routing.auto_update': string
  terminal_app: string
  context_warn_percent: string
  context_limit_override: string
  budget_5h_percent: string
  budget_week_percent: string
  quota_warn_percent: string
  quota_stop_running: string
  quota_auto_resume: string
  unattended_max_turns: string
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
  quit_background_policy: string
  desktop_notify: string
  /** Auto-clean files older than N days ('0' = off, else 7–3650). */
  storage_cleanup_days: string
  /** Archive finished sessions idle for N days ('0' = off, else 7–3650). */
  archive_auto_days: string
  /** Note deadline reminder lead in minutes: '0' | '5' | '15' | '30' | '60' | '1440'. */
  'notes.reminder_lead_minutes': string
}

export interface SettingsForm {
  settings: Ref<AppSettings>
  /** True until the first load settles; watchers skip changes made meanwhile. */
  loading: Ref<boolean>
  /** Read the settings table and take the snapshot auto-save diffs against. */
  load: () => Promise<void>
  /** Write the keys that differ from the last snapshot (no-op when none do). */
  persistChanges: () => Promise<void>
  /** True while `key` holds a value the user changed and auto-save has not written yet. */
  isUnsaved: (key: keyof AppSettings) => boolean
}

const SETTINGS_FORM: InjectionKey<SettingsForm> = Symbol('settingsForm')

export function createSettingsForm(): SettingsForm {
  const { t } = useI18n()
  const { toast } = useToast()
  const appSettings = useAppSettingsStore()
  const confirmBlockedFollowers = useConfirmBlockedFollowers()

  const settings = ref<AppSettings>({
    default_engine: 'claude',
    claude_path: 'claude',
    codex_path: 'codex',
    claude_model: '',
    claude_fallback_model: 'sonnet',
    codex_model: '',
    codex_fallback_model: '',
    extra_args: '',
    theme: 'system',
    language: 'en',
    color_theme: 'default',
    week_start: 'monday',
    default_permission_mode: 'default',
    default_effort: '',
    default_style: '',
    default_max_workers: String(DEFAULT_WORKER_CAP),
    worker_effort: 'medium',
    claude_subagent_model: '',
    claude_subagent_effort: 'medium',
    claude_auto_compact_window: DEFAULT_COMPACT_WINDOW,
    claude_precompact_before_expiry: 'false',
    claude_verify_on_stop_watched: 'false',
    claude_prompt_suggestions: 'true',
    claude_block_user_hooks: 'true',
    'routing.policy_enabled': 'true',
    'routing.escalation_enabled': 'true',
    'routing.auto_update': 'true',
    terminal_app: TERMINAL_APPS[desktopOs(navigator.userAgent)][0].value,
    context_warn_percent: '80',
    context_limit_override: '',
    budget_5h_percent: '',
    budget_week_percent: '',
    quota_warn_percent: '',
    quota_stop_running: 'false',
    quota_auto_resume: 'false',
    unattended_max_turns: '200',
    unattended_max_minutes: '60',
    claude_auto_balance: 'false',
    claude_auto_balance_min_swap_minutes: '10',
    claude_auto_balance_swap_threshold_pct: '10',
    codex_auto_balance: 'false',
    codex_auto_balance_min_swap_minutes: '10',
    codex_auto_balance_swap_threshold_pct: '10',
    translate_engine: 'claude',
    translate_model: '',
    translate_codex_model: '',
    translate_target_lang: 'vi',
    translate_style: 'natural',
    quit_background_policy: 'ask',
    desktop_notify: '',
    storage_cleanup_days: '30',
    archive_auto_days: '0',
    'notes.reminder_lead_minutes': '15',
  })
  const loading = ref(true)
  // Snapshot of the last persisted settings so the auto-save watcher only
  // pushes keys that actually changed.
  let lastSaved: AppSettings | null = null
  let saveTimer: ReturnType<typeof setTimeout> | null = null
  // Shared-store reads numbered up to this one started before the form's own last
  // read or save answered: they may carry the old value, so the follow skips them.
  let readFence = 0
  // The follower dialog is open: a debounced save waits for it instead of asking again.
  let confirming = false

  async function load() {
    // The shared store's listener (re-read on `settings:changed`) starts with its
    // first load; the form follows that store below. No second fetch once loaded.
    appSettings.ensureLoaded().catch((e) => console.warn('[settings] shared settings load failed', e))
    settings.value = await invoke<AppSettings>('get_settings')
    readFence = appSettings.readCount()
    for (const key of ['quit_background_policy', 'color_theme', 'week_start'] as const) {
      settings.value[key] = normalizeFormSetting(key, settings.value[key])
    }
    lastSaved = { ...settings.value }
  }

  async function persistChanges() {
    if (!lastSaved) return
    let changed = Object.entries(settings.value).filter(
      ([k, v]) => String(v) !== String(lastSaved![k as keyof AppSettings]),
    )
    if (!changed.length) return
    // A new engine or default model may leave following projects on a model their own
    // list turns off: the user agrees before it is written, or it goes back.
    if (changed.some(([k]) => FOLLOWED_MODEL_KEYS.includes(k))) {
      if (confirming) {
        scheduleSave()
        return
      }
      confirming = true
      const ok = await confirmBlockedFollowers(changed.map(([k]) => k), settings.value).finally(() => {
        confirming = false
      })
      if (!ok) {
        const followed = changed.filter(([k]) => FOLLOWED_MODEL_KEYS.includes(k)).map(([k]) => k as keyof AppSettings)
        for (const key of followed) Object.assign(settings.value, { [key]: lastSaved[key] })
        changed = changed.filter(([k]) => !FOLLOWED_MODEL_KEYS.includes(k))
        if (!changed.length) return
      }
    }
    // Key by key: one refused key must not hold back the others on every later save.
    const saved: string[] = []
    const failures: unknown[] = []
    for (const [key, value] of changed) {
      try {
        await invoke('update_setting', { key, value: String(value) })
        Object.assign(lastSaved, { [key]: value })
        readFence = appSettings.readCount()
        saved.push(key)
      } catch (e) {
        failures.push(e)
        // A mode the backend refuses would be re-sent forever: show the stored one again.
        if (String(e).startsWith('permission_mode_not_allowed:')) {
          Object.assign(settings.value, { [key]: lastSaved[key as keyof AppSettings] })
        }
      }
    }
    if (failures.length) toast.error(featureErrorMessage(failures[0], t) ?? backendErrorText(failures[0], t))
    if (!saved.length) return
    // Keep the shared settings store (context meter + budget badge) in sync.
    appSettings.refresh().catch((err) => logIgnored('settingsForm.settings', err))
    const notified = saved.filter((key) => NOTIFIED_KEYS.includes(key))
    if (notified.length) void appSettings.notifyChanged(notified)
    if (!failures.length) toast.success(t('settings.toast.saved'))
  }

  function scheduleSave() {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = setTimeout(persistChanges, 400)
  }

  // Auto-save: persist (debounced) whenever a setting changes.
  watch(settings, () => {
    if (loading.value || !lastSaved) return
    scheduleSave()
  }, { deep: true })

  // Follow a setting saved elsewhere: another window or a backup import (the
  // shared store re-reads on `settings:changed`), or the backend
  // emptying `default_style` when the default response style is deleted (UX-36).
  // Taken into lastSaved too, so the auto-save above does not write it back.
  watch(() => appSettings.settings, (stored) => {
    if (!lastSaved || appSettings.settingsRead <= readFence) return
    const followed = settingsToFollow(stored as Record<string, unknown> | null, settings.value, lastSaved)
    Object.assign(lastSaved, followed)
    Object.assign(settings.value, followed)
  })

  function isUnsaved(key: keyof AppSettings): boolean {
    return !!lastSaved && isUnsavedEdit(settings.value[key], lastSaved[key])
  }

  const form: SettingsForm = { settings, loading, load, persistChanges, isUnsaved }
  provide(SETTINGS_FORM, form)
  return form
}

export function useSettingsForm(): SettingsForm {
  const form = inject(SETTINGS_FORM)
  if (!form) throw new Error('useSettingsForm() needs createSettingsForm() in an ancestor (SettingsView)')
  return form
}
