// The Side chat's model picker (ComposerModelPicker): its own model, effort,
// account and permission mode, kept in its tab (SideChatTab) and sent with its next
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
import { accountLock, offeredPickerRows, type SessionSelection } from '@/lib/sessionSelection'
import { defaultEffortChoices } from '@/lib/sessionDefaults'
import { emptyListReason, sessionHint, sourceFacts } from '@/lib/sessionSourceHint'
import { backendErrorText } from '@/lib/backendError'
import { useRunSession } from './useRunSession'
import { useSideChat } from './useSideChat'

export function useSideChatPicker() {
  const {
    t, toast, runsStore, modelCatalog, claudeStore, codexStore, projectId, currentRun, accountDefaults, sessionDefaults,
    accountExpired,
  } = useRunSession()
  const { tab, side, sideRunning } = useSideChat()
  const savingAccount = ref(false)

  // A side chat runs on its main session's engine; the other one is not offered.
  const engine = computed<PickerEngine>(() => ((side.value?.engine ?? currentRun.value?.engine) === 'codex' ? 'codex' : 'claude'))
  const model = computed(() => tab.value?.model ?? '')
  // Its own account pick, else the project / global default (as the main chip).
  const accountId = computed(() => tab.value?.account || accountDefaults.value[engine.value])

  // ── Model ──
  const offered = computed(() => modelCatalog.offered(engine.value, null, projectId.value, accountId.value))
  const models = computed<PickerModelRow[]>(() => offeredPickerRows(engine.value, offered.value,
    modelCatalog.defaultModel(engine.value, projectId.value, accountId.value) ?? ''))
  const ready = computed(() => !!model.value && offered.value.some((o) => o.value === model.value))
  const facts = computed(() => sourceFacts(modelCatalog, (engine.value === 'codex' ? codexStore : claudeStore).accounts,
    engine.value, projectId.value, accountId.value))
  // Why the next turn cannot run as picked: same copy as the main composer.
  // Else, when the seed left the main session's model as it is turned off, which one it uses.
  const selectionHint = computed(() => {
    if (modelCatalog.loaded && !ready.value) {
      const hint = sessionHint(facts.value, model.value)
      return t(hint.key, hint.params)
    }
    const off = tab.value?.offModel
    return off && model.value ? t('run.sideChat.modelOff', { model: off, replacement: model.value }) : ''
  })

  // ── Effort: the main chip's rows, on the side chat's model ──
  const levels = computed(() => effortLevelsFor(engine.value, model.value, { codex: modelCatalog.codexModels }))
  const effortLabel = (level: string) =>
    (EFFORT_LEVELS as readonly string[]).includes(level) ? t(`settings.ai.effort.${level}`) : level
  const efforts = computed<PickerEffortRow[]>(() =>
    markDefault(
      defaultEffortChoices(levels.value, tab.value?.effort)
        .filter((c) => c.value)
        .map((c) => {
          const label = effortLabel(c.value)
          return c.supported ? { value: c.value, label } : { value: c.value, label, description: t('settings.ai.effortUnsupported') }
        }),
      sessionDefaults.value.effort,
    ))
  const effort = computed(() => effectiveEffort(tab.value?.effort ?? '', levels.value, sessionDefaults.value.effort))

  // ── Account: locked when it cannot run the side chat's model ──
  const sideSelection = computed<SessionSelection>(() => ({
    runId: side.value?.id ?? '', projectId: projectId.value, engine: engine.value, accountId: accountId.value,
    model: model.value, locked: true, ready: ready.value,
  }))
  const lockOf = (id: string) => accountLock(sideSelection.value, modelCatalog, id)
  const accounts = computed<Partial<Record<PickerEngine, PickerAccountRow[]>>>(() => {
    const kind = engine.value
    const pick = tab.value?.account ?? ''
    const list = (kind === 'codex' ? codexStore : claudeStore).accounts
    // No Claude account set up: the native login, shown but not a choice.
    const choices: AccountChoice[] = kind === 'claude' && !list.length && !pick
      ? [{ value: null, label: t('run.globalClaudeAccount'), usageKey: 'claude' }]
      : engineAccountChoices(kind, list, pick || null, t(kind === 'codex' ? 'run.missingCodexAccount' : 'run.missingClaudeAccount'), lockOf)
    return { [kind]: accountMenuRows(choices, accountDefaults.value[kind] ?? '', pick, accountExpired) }
  })

  // Why its empty list is empty, under the list's own text (only its engine is
  // on the rail), less what the selection hint already says.
  const emptyReasons = computed<Partial<Record<PickerEngine, string>>>(() => {
    const reason = emptyListReason(facts.value, !!selectionHint.value)
    return reason ? { [engine.value]: t(reason.key, reason.params) } : {}
  })

  const modes = computed(() => markDefault(permissionModeOptions(t), sessionDefaults.value.permissionMode))

  const pickerProps = computed(() => ({
    engine: engine.value,
    engines: [engine.value],
    model: model.value,
    models: models.value,
    selectionHint: selectionHint.value,
    emptyReasons: emptyReasons.value,
    // A running side turn keeps going: picks apply from its next turn.
    nextMessageHint: sideRunning.value,
    efforts: efforts.value,
    effort: effort.value,
    accounts: accounts.value,
    // The switch is saved on the side run, so it waits until there is one.
    accountsDisabled: !side.value || savingAccount.value || !!tab.value?.sending,
    modes: modes.value,
    mode: tab.value?.mode ?? sessionDefaults.value.permissionMode,
  }))

  // The user's own pick: the hint about the turned-off model has done its job.
  function onModel(pick: { model: string }) {
    if (!tab.value) return
    tab.value.model = pick.model
    tab.value.offModel = ''
  }

  function onEffort(level: string) {
    if (tab.value) tab.value.effort = level
  }

  function onMode(mode: string) {
    if (tab.value) tab.value.mode = mode
  }

  // Saved on the side run right away, like the main composer's switch; the
  // backend carries the conversation over to the new account.
  async function onAccount(pick: { engine: PickerEngine; pick: string }) {
    const s = side.value
    const at = tab.value
    if (!s || !at || savingAccount.value) return
    savingAccount.value = true
    try {
      const outcome = pick.engine === 'codex'
        ? await runsStore.setRunCodexAccount(s.id, pick.pick || null)
        : await runsStore.setRunClaudeAccount(s.id, pick.pick || null)
      at.account = pick.pick
      toast.success(t(accountSwitchToastKey(pick.engine, outcome)))
    } catch (e) {
      toast.error(t(pick.engine === 'codex' ? 'run.codexAccountUpdateFailed' : 'run.claudeAccountUpdateFailed', { error: backendErrorText(e, t) }))
    } finally {
      savingAccount.value = false
    }
  }

  return { pickerProps, onModel, onEffort, onMode, onAccount }
}
