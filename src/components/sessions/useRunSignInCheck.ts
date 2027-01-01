// The run composer's sign-in check (RunSignInNotice): asked as soon as the
// composer knows the run's engine and account, never on the send path, so a
// slow `auth status` (up to 20 s) delays nothing. lib/signInCheck keeps one
// answer per engine and login source until the app closes, or until the
// account's row changes (the user signed in through Open Accounts). The notice
// names the account and offers another ready one the way the account menu does.
import { computed, ref, watch } from 'vue'
import { invoke } from '@/lib/tauri'
import { accountMenuRows } from '@/lib/accountMenu'
import type { AccountKind } from '@/lib/engineAccounts'
import { accountOf, signInSwitchTarget } from '@/lib/sessionSourceHint'
import { signInChecks, signInKey, type SignInAnswer } from '@/lib/signInCheck'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useRunSession } from './useRunSession'

function checkEngineSignIn(engine: string, accountId: string | null): Promise<SignInAnswer> {
  return invoke<boolean | null>('check_engine_sign_in', { engine, accountId }).catch((e: unknown) => {
    // Could not check: the notice stays hidden, and a failed send still explains itself.
    console.debug('[signInCheck] could not check the sign-in of', engine, e)
    throw e
  })
}

export function useRunSignInCheck() {
  const {
    selection, accountChoices, selectedAccountId, accountDefaults, accountExpired, accountSelectDisabled, handleAccountChange,
  } = useRunSession()
  const claudeStore = useClaudeAccountsStore()
  const codexStore = useCodexAccountsStore()
  const key = computed(() => (selection.value ? signInKey(selection.value.engine, selection.value.accountId) : null))
  // Per source, so an answer that lands after the engine or account changed
  // fills only its own entry: the notice always reads the current source.
  const signedOut = ref<Record<string, boolean>>({})
  // The account lists follow changes made in any window (stores' accounts sync).
  watch([key, () => [claudeStore.accounts, codexStore.accounts]], () => {
    signInChecks.noteAccounts('claude', claudeStore.accounts)
    signInChecks.noteAccounts('codex', codexStore.accounts)
    const sel = selection.value
    if (!sel) return
    const k = signInKey(sel.engine, sel.accountId)
    const pending = signInChecks.ensure(sel.engine, sel.accountId, checkEngineSignIn)
    void pending.then((answer) => {
      // The row changed while this check ran: the newer check decides.
      if (signInChecks.ensure(sel.engine, sel.accountId, checkEngineSignIn) !== pending) return
      signedOut.value[k] = answer === false && !signInChecks.dismissed(k)
    })
  }, { immediate: true, deep: true })

  /** The engine whose login the next run would use is signed out; else null. */
  const signedOutEngine = computed(() => (key.value && signedOut.value[key.value] ? selection.value?.engine ?? null : null))

  const storeOf = (engine: AccountKind) => (engine === 'codex' ? codexStore : claudeStore)
  /** The managed account the check ran for, by name; '' = the CLI's own login (or a pinned account since removed). */
  const accountLabel = computed(() => {
    const sel = selection.value
    return sel ? accountOf(storeOf(sel.engine).accounts, sel.accountId)?.label ?? '' : ''
  })
  /** Another ready account that can run the session, as the account menu offers it; null = none (or the menu is held). */
  const switchTarget = computed(() => {
    const sel = selection.value
    // Held while a send or a switch is saving, as the menu is.
    if (!sel || accountSelectDisabled.value) return null
    const rows = accountMenuRows(accountChoices.value, accountDefaults.value[sel.engine] ?? '', selectedAccountId.value, accountExpired)
    return signInSwitchTarget(rows, storeOf(sel.engine).accounts)
  })

  // The account menu's own switch (set_run_*_account and its toast).
  function switchAccount() {
    const pick = switchTarget.value?.pick
    // '' is a real pick: back to the ★ default account.
    if (pick != null) void handleAccountChange(pick)
  }

  function dismiss() {
    const k = key.value
    if (!k) return
    signInChecks.dismiss(k)
    signedOut.value[k] = false
  }

  return { signedOutEngine, accountLabel, switchTarget, switchAccount, dismiss }
}
