// The Claude / Codex account a session runs on: the account menu's rows, the
// project defaults, and the switch (UR-55). Split out of useRunComposer, which
// hands in the send state and the model picker's locks.
import { ref, computed, type Ref } from 'vue'
import { errorText } from '@/lib/featureGate'
import { accountSwitchToastKey, engineAccountChoices, type AccountChoice } from '@/lib/accountMenu'
import type { RunSessionCore } from './useRunSessionCore'
import type { useSessionModelPicker } from './useSessionModelPicker'

export interface ComposerAccountDeps {
  picker: Pick<ReturnType<typeof useSessionModelPicker>, 'lockOf'>
  sendingFollowUp: Ref<boolean>
}

export function useComposerAccount(core: RunSessionCore, deps: ComposerAccountDeps) {
  const { t, runsStore, claudeStore, codexStore, toast, accountDefaults, effectiveEngine, currentRun } = core
  const { picker, sendingFollowUp } = deps
  const savingAccount = ref(false)

  const effectiveProjectClaudeAccountId = computed(() => accountDefaults.value.claude ?? '')
  const selectedClaudeAccountId = computed(() => {
    const run = currentRun.value
    if (!run) return ''
    // Empty = no pick (follows project/global). Only a run-level
    // override pins a concrete account for this session.
    return run.claude_account_id || ''
  })
  const showClaudeAccountSelect = computed(() =>
    !!currentRun.value
    && effectiveEngine.value === 'claude'
    && (claudeStore.accounts.length > 0 || !!currentRun.value.claude_account_id),
  )
  // Codex works like Claude: no pick follows project → default account.
  const effectiveProjectCodexAccountId = computed(() => accountDefaults.value.codex ?? '')
  // The picked row of the Account tab, for either engine.
  const selectedAccountId = computed(() =>
    effectiveEngine.value === 'codex' ? currentRun.value?.codex_account_id || '' : selectedClaudeAccountId.value,
  )
  // The account menu's accounts (UR-55; ✓ / ★ / locked rows: lib/accountMenu).
  // `value` null: the native Claude login, shown but not a choice.
  const accountChoices = computed<AccountChoice[]>(() => {
    const codex = effectiveEngine.value === 'codex'
    if (!codex && !showClaudeAccountSelect.value) return [{ value: null, label: t('run.globalClaudeAccount'), usageKey: 'claude' }]
    const run = currentRun.value
    return engineAccountChoices(codex ? 'codex' : 'claude', (codex ? codexStore : claudeStore).accounts,
      (codex ? run?.codex_account_id : run?.claude_account_id) ?? null,
      t(codex ? 'run.missingCodexAccount' : 'run.missingClaudeAccount'), picker.lockOf)
  })
  // Allowed while a turn runs: the switch is stored and the next turn resumes
  // under the new account (set_run_*_account copies nothing mid-turn).
  const accountSelectDisabled = computed(() => sendingFollowUp.value || savingAccount.value)

  async function handleAccountChange(value: string) {
    const run = currentRun.value
    if (!run) return
    const next = value.trim() || null
    const codex = effectiveEngine.value === 'codex'
    if (((codex ? run.codex_account_id : run.claude_account_id) ?? null) === next) return
    await switchRunAccount(run.id, codex ? 'codex' : 'claude', next ?? '')
  }

  // Put run `runId` on another `engine` account ('' = follow the default, for
  // both engines). False when it did not change.
  async function switchRunAccount(runId: string, engine: string, value: string): Promise<boolean> {
    if (savingAccount.value) return false
    const codex = engine === 'codex'
    savingAccount.value = true
    try {
      const outcome = codex
        ? await runsStore.setRunCodexAccount(runId, value || null)
        : await runsStore.setRunClaudeAccount(runId, value || null)
      toast.success(t(accountSwitchToastKey(codex ? 'codex' : 'claude', outcome)))
      return true
    } catch (e) {
      toast.error(t(codex ? 'run.codexAccountUpdateFailed' : 'run.claudeAccountUpdateFailed', { error: errorText(e, t) }))
      return false
    } finally {
      savingAccount.value = false
    }
  }

  return {
    savingAccount, effectiveProjectClaudeAccountId, effectiveProjectCodexAccountId, selectedAccountId, accountChoices,
    accountSelectDisabled, handleAccountChange, switchRunAccount,
  }
}
