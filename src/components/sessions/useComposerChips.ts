// The composer's permission mode / effort / response style chips (UX-26). A pick
// belongs to the session on screen and goes out with its next start or resume —
// the engines take these only when a turn launches — so changing one while a
// session runs applies from the next turn. Defaults and choices:
// lib/composerChips. Permission mode keeps its shared, remote-synced selector
// (useRunSessionCore); effort and style picks live here, per session. The
// account chip's menu (UX-47) opens here; its rows: useRunComposer.
import { ref, computed, watch } from 'vue'
import { ShieldQuestion, ShieldAlert, ListChecks } from 'lucide-vue-next'
import { invoke } from '@/lib/tauri'
import {
  parsePercentSetting, planUsageRead, type PlanUsageSnapshot, type UsageThresholds,
} from '@/lib/usageRing'
import {
  EFFORT_LEVELS, effortLevelsFor, permissionModeOptions, resolvePermissionMode, type SelectOption,
} from '@/lib/engineOptions'
import { defaultEffortChoices } from '@/lib/sessionDefaults'
import { shownStyles } from '@/lib/responseStyles'
import {
  composerStyleChoices, effectiveEffort, effortForLaunch, inheritedEffort, inheritedStyle,
} from '@/lib/composerChips'
import { markDefault } from '@/lib/defaultMark'
import { sanitizePicks, type QueuedPicks } from '@/lib/queuedPicks'
import { isRemoteMode } from '@/lib/ipc/remote'
import { remotePermissionModeOptions } from '@/lib/remotePermissionModes'
import { useResponseStylesStore } from '@/stores/responseStyles'
import type { RunSessionCore } from './useRunSessionCore'

// The style menu's last row is an action, not a style id.
const NEW_STYLE_ACTION = '__action:new-style'

export function useComposerChips(core: RunSessionCore) {
  const {
    t, modelCatalog, projectId, currentRunId, currentRun, selection,
    effectiveEngine, sessionDefaults: defaults, modelOverride, permissionMode, modePicks, claudeStore, codexStore, appSettings,
  } = core
  const stylesStore = useResponseStylesStore()

  const chipEngine = effectiveEngine
  function effortLevels(engine: string) {
    const model = modelOverride.value
    return effortLevelsFor(engine, model, { codex: modelCatalog.codexModels })
  }

  // Picks per session ('' = none: the default applies). A pick is sent with the
  // next launch, which stores the effort on the run; the pick itself lasts as
  // long as this view.
  const effortPicks = ref<Record<string, string>>({})
  const stylePicks = ref<Record<string, string>>({})
  function currentPick(picks: typeof effortPicks) {
    return computed({
      get: () => (currentRunId.value ? picks.value[currentRunId.value] ?? '' : ''),
      set: (value: string) => {
        if (currentRunId.value) picks.value = { ...picks.value, [currentRunId.value]: value }
      },
    })
  }
  const effortPick = currentPick(effortPicks)
  const stylePick = currentPick(stylePicks)

  // What a launch on `engine` sends. Read before a launch switches the session
  // on screen (an engine handoff), so the picks follow it.
  function chipOverrides(engine: string): { effort?: string; style?: string } {
    return { effort: effortForLaunch(effortPick.value, effortLevels(engine)), style: stylePick.value || undefined }
  }
  function carryPicks(fromRunId: string, toRunId: string) {
    if (fromRunId === toRunId) return
    effortPicks.value = { ...effortPicks.value, [toRunId]: effortPicks.value[fromRunId] ?? '' }
    stylePicks.value = { ...stylePicks.value, [toRunId]: stylePicks.value[fromRunId] ?? '' }
    modePicks.value = { ...modePicks.value, [toRunId]: modePicks.value[fromRunId] ?? '' }
  }

  function chipTitle(name: string, value: string, fromDefault: boolean) {
    return t(fromDefault ? 'run.chipTitleDefault' : 'run.chipTitle', { name, value })
  }

  // ── Permission mode ──
  const modeValue = computed(() => resolvePermissionMode(permissionMode.value, defaults.value.permissionMode))
  const modeChipLabel = computed(() => t(`run.chipModeShort.${modeValue.value}`))
  const modeChipIcon = computed(() =>
    modeValue.value === 'bypassPermissions' ? ShieldAlert : modeValue.value === 'plan' ? ListChecks : ShieldQuestion,
  )
  // ★ marks the project's (else the global) default; the ✓ the value in force.
  // A remote desktop is not offered the modes the Host refuses from a paired device.
  const modeOptions = computed(() =>
    markDefault(isRemoteMode() ? remotePermissionModeOptions(t) : permissionModeOptions(t), defaults.value.permissionMode),
  )
  const modeChipTitle = computed(() => {
    const full = modeOptions.value.find((o) => o.value === modeValue.value)?.label ?? modeChipLabel.value
    return chipTitle(t('run.chipMode'), full, !permissionMode.value)
  })

  // What a message queued now on `runId` goes out with later (UX-172), on screen
  // or not: the mode as the chip shows it, never empty, so its resume can't fall
  // back to a looser default. Null (a legacy item) while the selection isn't ready.
  function picksNow(runId: string): QueuedPicks | null {
    const choice = selection.value
    if (!choice?.ready || choice.runId !== runId) return null
    return sanitizePicks({
      engine: choice.engine, permissionMode: modeValue.value, model: choice.model, ...chipOverrides(choice.engine),
    })
  }

  // ── Effort ──
  const effortLevelsNow = computed(() => effortLevels(chipEngine.value))
  // No pick: the level the run last ran with (a resume keeps it), else the default.
  const effortDefault = computed(() => inheritedEffort(currentRun.value?.effort, defaults.value.effort))
  const effortValue = computed(() => effectiveEffort(effortPick.value, effortLevelsNow.value, effortDefault.value))
  const effortLabel = (level: string) =>
    (EFFORT_LEVELS as readonly string[]).includes(level) ? t(`settings.ai.effort.${level}`) : level
  // The levels alone: the chip ticks the level in force, the default included.
  const effortOptions = computed(() =>
    markDefault<SelectOption>(
      defaultEffortChoices(effortLevelsNow.value, effortPick.value)
        .filter((c) => c.value)
        .map((c) => {
          const label = effortLabel(c.value)
          return c.supported ? { value: c.value, label } : { value: c.value, label, description: t('settings.ai.effortUnsupported') }
        }),
      defaults.value.effort,
    ),
  )
  const effortChipLabel = computed(() => (effortValue.value ? effortLabel(effortValue.value) : t('run.chipEffortEngine')))
  const effortChipTitle = computed(() =>
    chipTitle(t('run.chipEffort'), effortValue.value ? effortLabel(effortValue.value) : t('settings.ai.effortEngineDefault'), !effortPick.value),
  )

  // ── Response style ──
  watch(projectId, (id) => {
    stylesStore.load(id ?? null).catch(() => {})
  }, { immediate: true })
  const knownStyle = computed(() =>
    stylesStore.loaded
      ? (id: string) => stylesStore.styles.some((s) => s.id === id && (s.project_id === null || s.project_id === projectId.value))
      : null,
  )
  // No pick: the run's stored style (a resume keeps it), else the defaults.
  const styleValue = computed(() =>
    stylePick.value || inheritedStyle(currentRun.value?.style, defaults.value.styles, knownStyle.value),
  )
  // The global styles and this project's under their own headings.
  const styleOptions = computed(() => {
    const out: (SelectOption & { header?: boolean; separator?: boolean })[] = []
    let group = ''
    const heading = (id: string, label: string) => {
      if (group === id) return
      group = id
      out.push({ value: `__group:${id}`, label, header: true })
    }
    for (const c of composerStyleChoices(shownStyles(stylesStore.styles, t), projectId.value, styleValue.value)) {
      if (c.kind === 'none') {
        out.push({ value: c.value, label: t('settings.ai.styleNone'), description: t('settings.ai.styleNoneHint') })
      } else if (c.kind === 'mine' || c.kind === 'project') {
        heading(c.kind, c.kind === 'mine' ? t('responseStyles.mineTitle') : t('run.chipStyleProject'))
        out.push(c.description ? { value: c.value, label: c.name, description: c.description } : { value: c.value, label: c.name })
      } else {
        // Before the list loads a style id cannot be named yet; after, it is gone.
        out.push({ value: c.value, label: stylesStore.loaded ? t('settings.ai.styleMissing') : '…' })
      }
    }
    // Last row: not a style but an action (see pickStyle).
    if (projectId.value) out.push({ value: NEW_STYLE_ACTION, label: t('run.styleCreateForProject'), separator: true })
    return markDefault(out, inheritedStyle(null, defaults.value.styles, knownStyle.value))
  })
  // "+ Style for this project" opens the dialog; the style it saves is picked.
  const styleDialogOpen = ref(false)
  function pickStyle(value: string) {
    if (value === NEW_STYLE_ACTION) styleDialogOpen.value = true
    else stylePick.value = value
  }
  function onStyleSaved(style: { id: string }) {
    stylePick.value = style.id
  }
  const styleChipLabel = computed(() => styleOptions.value.find((o) => !o.header && o.value === styleValue.value)?.label ?? '')
  const styleChipTitle = computed(() => chipTitle(t('run.chipStyle'), styleChipLabel.value, !stylePick.value))

  // ── Account (UX-47, V3-34) ──
  // The menu lists accounts only; the model lives in Run options. The
  // data-account-menu-trigger attribute keeps the outside-click below from
  // closing it before another trigger's click toggles it.
  const accountMenuOpen = ref(false)
  const accountMenuRoot = ref<HTMLElement | null>(null)
  function toggleAccountMenu() {
    accountMenuOpen.value = !accountMenuOpen.value
  }
  function closeAccountMenu() {
    accountMenuOpen.value = false
  }
  function onAccountMenuPointerDown(e: MouseEvent) {
    if (!accountMenuOpen.value) return
    const target = e.target
    if (!(target instanceof Element)) return
    if (accountMenuRoot.value?.contains(target)) return
    if (target.closest('[data-account-menu-trigger]')) return
    closeAccountMenu()
  }

  // Plan usage per row key (`claude:<id>`, `claude`, `codex`, `codex:<id>`, as
  // the status bar's usage block keys them), read from the stored snapshots for
  // the quota notice: local reads, no engine call. The account menu shows names
  // only (UR-55); the figures live in the status bar's usage panel.
  const usageSnapshots = ref<Record<string, PlanUsageSnapshot | null>>({})
  async function loadUsage(key: string) {
    try {
      const read = planUsageRead(key)
      usageSnapshots.value[key] = await invoke<PlanUsageSnapshot | null>(read.cmd, read.args)
    } catch {
      // keep the previous figures on a transient error
    }
  }
  // A login that needs signing in again (the accounts' stored check result).
  function accountExpired(usageKey: string | null) {
    const [engine, id] = (usageKey ?? '').split(':')
    if (!id) return false
    const accounts = engine === 'codex' ? codexStore.accounts : claudeStore.accounts
    return accounts.find((a) => a.id === id)?.status === 'needs_login'
  }
  const usageThresholds = computed<UsageThresholds>(() => ({
    warnPercent: parsePercentSetting(appSettings.settings?.quota_warn_percent),
    block5hPercent: parsePercentSetting(appSettings.settings?.budget_5h_percent),
    blockWeekPercent: parsePercentSetting(appSettings.settings?.budget_week_percent),
  }))

  return {
    chipOverrides, carryPicks, picksNow,
    accountMenuOpen, accountMenuRoot, toggleAccountMenu, closeAccountMenu, onAccountMenuPointerDown,
    accountExpired, usageSnapshots, usageThresholds, loadUsage,
    modeValue, modeOptions, modeChipLabel, modeChipIcon, modeChipTitle,
    effortPick, effortValue, effortLevelsNow, effortOptions, effortChipLabel, effortChipTitle,
    stylePick, styleValue, styleOptions, styleChipLabel, styleChipTitle,
    styleDialogOpen, pickStyle, onStyleSaved,
  }
}
