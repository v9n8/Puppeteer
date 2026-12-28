// The run composer's sign-in check (RunSignInNotice): asked as soon as the
// composer knows the run's engine and account, never on the send path, so a
// slow `auth status` (up to 20 s) delays nothing. lib/signInCheck keeps one
// answer per engine and login source until the app closes, or until the
// account's row changes (the user signed in through Open Accounts).
import { computed, ref, watch } from 'vue'
import { invoke } from '@/lib/tauri'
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
  const { selection } = useRunSession()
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

  function dismiss() {
    const k = key.value
    if (!k) return
    signInChecks.dismiss(k)
    signedOut.value[k] = false
  }

  return { signedOutEngine, dismiss }
}
