// The Side chat's model picker (ComposerModelPicker): its own model, effort,
// account and permission mode, kept in its SideChatState and sent with its next
// turn (useSideChat `deliver`). Rows follow the main composer's rules (★ default,
// locked and expired accounts, unsupported effort) but are built on the side
// chat's picks, so nothing here writes the main session: its selection, chips
// and run row stay as they are.
import { computed, ref } from 'vue'
import {
  accountMenuRows, accountSwitchToastKey, engineAccountChoices, type AccountChoice,
} from '@/lib/accountMenu'
import { effectiveEffort } from '@/lib/composerChips'
import { markDefault } from '@/lib/defaultMark'
import { EFFORT_LEVELS, effortLevelsFor, permissionModeOptions } from '@/lib/engineOptions'
import type { PickerAccountRow, PickerEffortRow, PickerEngine, PickerModelRow } from '@/lib/modelPicker'
import { accountLock, type SessionSelection } from '@/lib/sessionSelection'
import { defaultEffortChoices } from '@/lib/sessionDefaults'
import { SIDE_CHAT_DEFAULT_MODE } from '@/lib/sideChat'
import { engineLabel } from '@/lib/skillRows'
import { useRunSession } from './useRunSession'
import { useSideChat } from './useSideChat'

export function useSideChatPicker() {
  const {
    t, toast, runsStore, modelCatalog, claudeStore, codexStore, projectId, currentRun, accountDefaults, sessionDefaults,
    accountExpired,
  } = useRunSession()
  const { state, side, sideRunning } = useSideChat()
  const savingAccount = ref(false)

  // A side chat runs on its main session's engine; the other one is not offered.
  const engine = computed<PickerEngine>(() => ((side.value?.engine ?? currentRun.value?.engine) === 'codex' ? 'codex' : 'claude'))
  const model = computed(() => state.value?.model ?? '')
  // Its own account pick, else the project / global default (as the main chip).
  const accountId = computed(() => state.value?.account || accountDefaults.value[engine.value])

  // ── Model ──
  const offered = computed(() => modelCatalog.offered(engine.value, null, projectId.value, accountId.value))
  const models = computed<PickerModelRow[]>(() =>
    markDefault(offered.value, modelCatalog.defaultModel(engine.value, projectId.value, accountId.value) ?? '')
      .map((o) => ({ engine: engine.value, id: o.value, description: o.description, isDefault: o.isDefault })))
  const ready = computed(() => !!model.value && offered.value.some((o) => o.value === model.value))
  // Why the next turn cannot run as picked: same copy as the main composer.
  const selectionHint = computed(() => {
    if (!modelCatalog.loaded || ready.value) return ''
    return model.value
      ? t('errors.sessionModelUnavailable', { model: model.value })
      : t('errors.sessionNoModel', { engine: engineLabel(engine.value) })
  })

  // ── Effort: the main chip's rows, on the side chat's model ──
  const levels = computed(() => effortLevelsFor(engine.value, model.value, { codex: modelCatalog.codexModels }))
  const effortLabel = (level: string) =>
    (EFFORT_LEVELS as readonly string[]).includes(level) ? t(`settings.ai.effort.${level}`) : level
  const efforts = computed<PickerEffortRow[]>(() =>
    markDefault(
      defaultEffortChoices(levels.value, state.value?.effort)
        .filter((c) => c.value)
        .map((c) => {
          const label = effortLabel(c.value)
          return c.supported ? { value: c.value, label } : { value: c.value, label, description: t('settings.ai.effortUnsupported') }
        }),
      sessionDefaults.value.effort,
    ))
  const effort = computed(() => effectiveEffort(state.value?.effort ?? '', levels.value, sessionDefaults.value.effort))

  // ── Account: locked when it cannot run the side chat's model ──
  const sideSelection = computed<SessionSelection>(() => ({
    runId: side.value?.id ?? '', projectId: projectId.value, engine: engine.value, accountId: accountId.value,
    model: model.value, locked: true, ready: ready.value,
  }))
  const lockOf = (id: string) => accountLock(sideSelection.value, modelCatalog, id)
  const accounts = computed<Partial<Record<PickerEngine, PickerAccountRow[]>>>(() => {
    const kind = engine.value
    const pick = state.value?.account ?? ''
    const list = (kind === 'codex' ? codexStore : claudeStore).accounts
    // No Claude account set up: the native login, shown but not a choice.
    const choices: AccountChoice[] = kind === 'claude' && !list.length && !pick
      ? [{ value: null, label: t('run.globalClaudeAccount'), usageKey: 'claude' }]
      : engineAccountChoices(kind, list, pick || null, t(kind === 'codex' ? 'run.missingCodexAccount' : 'run.missingClaudeAccount'), lockOf)
    return { [kind]: accountMenuRows(choices, accountDefaults.value[kind] ?? '', pick, accountExpired) }
  })

  const modes = computed(() => markDefault(permissionModeOptions(t), SIDE_CHAT_DEFAULT_MODE))

  const pickerProps = computed(() => ({
    engine: engine.value,
    engines: [engine.value],
    model: model.value,
    models: models.value,
    selectionHint: selectionHint.value,
    // A running side turn keeps going: picks apply from its next turn.
    nextMessageHint: sideRunning.value,
    efforts: efforts.value,
    effort: effort.value,
    accounts: accounts.value,
    // The switch is saved on the side run, so it waits until there is one.
    accountsDisabled: !side.value || savingAccount.value || !!state.value?.sending,
    modes: modes.value,
    mode: state.value?.mode ?? SIDE_CHAT_DEFAULT_MODE,
  }))

  function onModel(pick: { model: string }) {
    if (state.value) state.value.model = pick.model
  }

  function onEffort(level: string) {
    if (state.value) state.value.effort = level
  }

  function onMode(mode: string) {
    if (state.value) state.value.mode = mode
  }

  // Saved on the side run right away, like the main composer's switch; the
  // backend carries the conversation over to the new account.
  async function onAccount(pick: { engine: PickerEngine; pick: string }) {
    const s = side.value
    const st = state.value
    if (!s || !st || savingAccount.value) return
    savingAccount.value = true
    try {
      const outcome = pick.engine === 'codex'
        ? await runsStore.setRunCodexAccount(s.id, pick.pick || null)
        : await runsStore.setRunClaudeAccount(s.id, pick.pick || null)
      st.account = pick.pick
      toast.success(t(accountSwitchToastKey(pick.engine, outcome)))
    } catch (e) {
      toast.error(t(pick.engine === 'codex' ? 'run.codexAccountUpdateFailed' : 'run.claudeAccountUpdateFailed', { error: String(e) }))
    } finally {
      savingAccount.value = false
    }
  }

  return { pickerProps, onModel, onEffort, onMode, onAccount }
}
