// The main composer's model picker (modelPicker/ComposerModelPicker): its rows
// from the session's own state and what a pick does. The rows are the computeds
// the old chips bound (the session menu, the chips' effort and permission mode,
// the account menu), so the default / ★ / ✓ / lock logic stays where it was.
// `/model` and `/effort` open it on their part (useRunSettingsSlash).
import { computed, ref, watch } from 'vue'
import { accountMenuRows, engineAccountChoices, type AccountChoice } from '@/lib/accountMenu'
import type { PickerAccountRow, PickerEngine } from '@/lib/modelPicker'
import { accountFor, pickValue } from '@/lib/sessionSelection'
import { emptyListReason, sourceFacts } from '@/lib/sessionSourceHint'
import type ComposerModelPicker from './modelPicker/ComposerModelPicker.vue'
import { useRunSession } from './useRunSession'
import { watchRunSettingsSlash } from './useRunSettingsSlash'

type PickerAccounts = Partial<Record<PickerEngine, readonly PickerAccountRow[]>>

export function useComposerModelPicker() {
  const {
    t, selection, currentRun, currentRunId, currentStatus, turnBusy, claudeStore, codexStore, modelCatalog, accountDefaults,
    pickerModels, railEngines, onModelSelect, selectionHint,
    effortLevelsNow, effortOptions, effortValue, effortPick, modeOptions, modeValue, permissionMode,
    accountChoices, selectedAccountId, accountExpired, accountSelectDisabled, handleAccountChange, switchRunAccount,
    effectiveProjectClaudeAccountId, effectiveProjectCodexAccountId, runSettingsSlash, composerEl,
  } = useRunSession()
  const modelPicker = ref<InstanceType<typeof ComposerModelPicker> | null>(null)

  // ★ = the account a run with no pick runs on: the Project's, else the global default.
  const defaultAccountOf = (kind: PickerEngine) =>
    (kind === 'codex' ? effectiveProjectCodexAccountId.value : effectiveProjectClaudeAccountId.value)

  // The other engine's accounts, for its tab before the first start: a model
  // picked there brings its account along. No lock: a lock judges an account
  // against the session's model, which belongs to the engine in use.
  function otherAccountRows(kind: PickerEngine): PickerAccountRow[] {
    const run = currentRun.value
    if (!run) return []
    const accounts = (kind === 'codex' ? codexStore : claudeStore).accounts
    const picked = run[`${kind}_account_id`] || null
    // No Claude account set up: the native login, shown but not a choice (as accountChoices).
    const choices: AccountChoice[] = kind === 'claude' && !accounts.length && !picked
      ? [{ value: null, label: t('run.globalClaudeAccount'), usageKey: 'claude' }]
      : engineAccountChoices(kind, accounts, picked, t(kind === 'codex' ? 'run.missingCodexAccount' : 'run.missingClaudeAccount'), () => null)
    return accountMenuRows(choices, defaultAccountOf(kind), picked ?? '', accountExpired)
  }

  // A started session's other tab is disabled, so only its own engine needs rows.
  const accounts = computed<PickerAccounts>(() => {
    const choice = selection.value
    if (!choice) return {}
    const rows: PickerAccounts = {
      [choice.engine]: accountMenuRows(accountChoices.value, defaultAccountOf(choice.engine), selectedAccountId.value, accountExpired),
    }
    const other: PickerEngine = choice.engine === 'claude' ? 'codex' : 'claude'
    if (!choice.locked) rows[other] = otherAccountRows(other)
    return rows
  })

  // Why a tab's list is empty (its account has to sign in again, or its scan
  // runs, failed or found nothing), for the tab on screen, whichever engine.
  // The session's own engine leaves to the selection hint what it already says.
  const emptyReasons = computed(() => {
    const run = currentRun.value
    const reasons: Partial<Record<PickerEngine, string>> = {}
    if (!run) return reasons
    for (const kind of ['claude', 'codex'] as const) {
      const accounts = (kind === 'codex' ? codexStore : claudeStore).accounts
      const facts = sourceFacts(modelCatalog, accounts, kind, run.project_id, accountFor(run, accountDefaults.value, kind))
      const reason = emptyListReason(facts, kind === selection.value?.engine && !!selectionHint.value)
      if (reason) reasons[kind] = t(reason.key, reason.params)
    }
    return reasons
  })

  const pickerProps = computed(() => ({
    engine: selection.value?.engine ?? 'claude',
    model: selection.value?.model ?? '',
    disabled: !selection.value,
    models: pickerModels.value,
    engines: railEngines.value,
    locked: !!selection.value?.locked,
    modelsDisabled: currentStatus.value === 'running' && !turnBusy.value,
    nextMessageHint: turnBusy.value,
    selectionHint: selectionHint.value,
    emptyReasons: emptyReasons.value,
    // A model without levels gets the picker's explanatory line, not a stale
    // pick's lone "unsupported" row (the old effort chip hid then).
    efforts: effortLevelsNow.value.length ? effortOptions.value : [],
    effort: effortValue.value,
    accounts: accounts.value,
    accountsDisabled: accountSelectDisabled.value,
    modes: modeOptions.value,
    mode: modeValue.value,
  }))

  // A pick on the other engine's tab switches the engine; its account follows (onModelSelect).
  function onSelectModel(pick: { engine: PickerEngine; model: string }) {
    onModelSelect(pickValue(pick.engine, pick.model))
  }
  function onSelectEffort(level: string) {
    effortPick.value = level
  }
  function onSelectMode(mode: string) {
    permissionMode.value = mode
  }
  function onSelectAccount({ engine, pick }: { engine: PickerEngine; pick: string }) {
    const run = currentRun.value
    if (!run) return
    if (engine === selection.value?.engine) void handleAccountChange(pick)
    else void switchRunAccount(run.id, engine, pick)
  }

  const onPickerClosed = watchRunSettingsSlash(runSettingsSlash, { picker: modelPicker, effortLevels: effortLevelsNow, composer: composerEl })
  // Another session on screen: an open picker would show the last one's rows.
  watch(currentRunId, () => modelPicker.value?.close())

  return { modelPicker, pickerProps, onSelectModel, onSelectEffort, onSelectAccount, onSelectMode, onPickerClosed }
}
