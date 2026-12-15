// The run-settings model menu of a session and which accounts can run its model,
// built from the session's own selection (lib/sessionSelection): only engines
// with eligible models of this session's account, only the recorded engine once
// it started. Split out of useRunComposer.
import { computed } from 'vue'
import type { AccountKind } from '@/lib/engineAccounts'
import { accountFor, accountLock, parsePick, pickValue, sessionModelGroups, type AccountLock } from '@/lib/sessionSelection'
import type { RunSessionCore } from './useRunSessionCore'

const ENGINE_LABELS: Record<AccountKind, string> = { claude: 'Claude', codex: 'Codex' }

export function useSessionModelPicker(core: RunSessionCore) {
  const { t, modelCatalog, selection, currentRun, accountDefaults, sessionDefaults, pickModel } = core

  const modelOptions = computed(() => {
    const choice = selection.value
    const run = currentRun.value
    if (!choice || !run) return []
    // ★: what this session runs on without a pick of its own.
    const engine: AccountKind = sessionDefaults.value.engine === 'codex' ? 'codex' : 'claude'
    const model = modelCatalog.defaultModel(engine, run.project_id, accountFor(run, accountDefaults.value, engine))
    return sessionModelGroups(choice, run, accountDefaults.value, modelCatalog, ENGINE_LABELS, model ? { engine, model } : null)
  })
  const selectedPick = computed(() => (selection.value?.model ? pickValue(selection.value.engine, selection.value.model) : ''))

  // Before the first start a pick may change the engine; the account and model
  // follow it together. Once started, only the recorded engine is listed.
  function onModelSelect(value: string) {
    const pick = parsePick(value)
    const run = currentRun.value
    if (pick && run && (!selection.value?.locked || pick.engine === selection.value.engine)) {
      pickModel(run.id, pick.engine, pick.model)
    }
  }

  // Why the session cannot send as it is: its model left the account's list,
  // or the engine has no eligible model at all.
  const selectionHint = computed(() => {
    const choice = selection.value
    if (!choice || choice.ready) return ''
    return choice.model
      ? t('errors.sessionModelUnavailable', { model: choice.model })
      : t('errors.sessionNoModel', { engine: ENGINE_LABELS[choice.engine] })
  })

  // The other engine a started session can hand off to (a new session), if it has models.
  const otherEngine = computed<AccountKind | ''>(() => {
    const choice = selection.value
    const run = currentRun.value
    if (!choice?.locked || !run || run.run_type !== 'session') return ''
    const other: AccountKind = choice.engine === 'claude' ? 'codex' : 'claude'
    return modelCatalog.offered(other, null, run.project_id, accountFor(run, accountDefaults.value, other)).length ? other : ''
  })

  // Why an account of the session's engine cannot run its model; null = it can (or nothing is selected yet).
  function lockOf(accountId: string): AccountLock | null {
    return selection.value ? accountLock(selection.value, modelCatalog, accountId) : null
  }

  return { modelOptions, selectedPick, onModelSelect, selectionHint, otherEngine, engineNames: ENGINE_LABELS, lockOf }
}
