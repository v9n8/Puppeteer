// The model picker's rows and rail for a session and which accounts can run its
// model, built from the session's own selection (lib/sessionSelection): only
// engines with eligible models of this session's account (before the first
// start, also of another ready account), only the recorded engine pickable once
// it started. Split out of useRunComposer.
import { computed } from 'vue'
import type { AccountKind } from '@/lib/engineAccounts'
import {
  accountLock, parsePick, pickerModelRows, sessionModelGroups, sessionPickerEngines, type AccountLock,
} from '@/lib/sessionSelection'
import type { RunSessionCore } from './useRunSessionCore'
import { sessionHint, sourceFacts } from '@/lib/sessionSourceHint'

const ENGINE_LABELS: Record<AccountKind, string> = { claude: 'Claude', codex: 'Codex' }

export function useSessionModelPicker(core: RunSessionCore) {
  const { t, modelCatalog, selection, currentRun, accountDefaults, pickModel } = core

  const modelOptions = computed(() => {
    const choice = selection.value
    const run = currentRun.value
    // ★ per engine group: lib/sessionSelection sessionModelGroups.
    return choice && run ? sessionModelGroups(choice, run, accountDefaults.value, modelCatalog, ENGINE_LABELS) : []
  })
  const pickerModels = computed(() => pickerModelRows(modelOptions.value))
  // The rail: a started session shows the other engine too, disabled with the reason. Before the
  // first start an engine another ready account can serve shows too: its tab switches the account.
  const railEngines = computed(() => (currentRun.value
    ? sessionPickerEngines(currentRun.value, accountDefaults.value, modelCatalog,
      { claude: core.claudeStore.accounts, codex: core.codexStore.accounts })
    : []))

  // Before the first start a pick may change the engine; the account and model
  // follow it together. Once started, only the recorded engine is listed.
  function onModelSelect(value: string) {
    const pick = parsePick(value)
    const run = currentRun.value
    if (pick && run && (!selection.value?.locked || pick.engine === selection.value.engine)) {
      pickModel(run.id, pick.engine, pick.model)
    }
  }

  // Why the session cannot send as it is, by its real cause: its account has to
  // sign in again, its scan runs or failed, its model left the account's list,
  // or the engine has no eligible model at all (lib/sessionSourceHint).
  const selectionHint = computed(() => {
    const choice = selection.value
    if (!choice || choice.ready) return ''
    const accounts = (choice.engine === 'codex' ? core.codexStore : core.claudeStore).accounts
    const hint = sessionHint(sourceFacts(modelCatalog, accounts, choice.engine, choice.projectId, choice.accountId), choice.model)
    return t(hint.key, hint.params)
  })

  // Why an account of the session's engine cannot run its model; null = it can (or nothing is selected yet).
  function lockOf(accountId: string): AccountLock | null {
    return selection.value ? accountLock(selection.value, modelCatalog, accountId) : null
  }

  return { pickerModels, railEngines, onModelSelect, selectionHint, lockOf }
}
