// Sign-ins of the Settings accounts (Claude and Codex), shared by the account
// list ("Sign in again") and the "Add account" dialog. Each one runs the
// engine's own CLI in the background (`claude auth login`, `codex login`) and
// settles when it exits; the page link it prints, Codex's device code and
// what Claude's CLI says on stderr while waiting (e.g. a pasted code it can't
// read, shown as a muted note) arrive as events. Create it once per screen: it cancels whatever is still
// running when that screen goes away.
import { onMounted, onUnmounted, reactive } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { accountKey, isCodexDeviceAuthRefusal, type AccountKind } from '@/lib/engineAccounts'
import { logIgnored } from '@/lib/globalErrors'

export interface LoginRun {
  state: 'running' | 'done' | 'failed' | 'cancelled'
  /** The sign-in page the CLI printed: Claude's manual page, Codex's fallback or device page. */
  url: string | null
  /** Codex `--device-auth`: the one-time code to enter on `url`. */
  code: string | null
  deviceAuth: boolean
  email: string | null
  /** The CLI's latest message while it waits; not a failure. */
  note: string | null
  error: string | null
}

export function useAccountLogin() {
  const { t } = useI18n()
  const claudeStore = useClaudeAccountsStore()
  const codexStore = useCodexAccountsStore()

  const runs = reactive<Record<string, LoginRun>>({})
  const pending = new Map<string, Promise<boolean>>()
  const unlisten: UnlistenFn[] = []

  function running(kind: AccountKind, id: string): LoginRun | null {
    const run = runs[accountKey(kind, id)]
    return run?.state === 'running' ? run : null
  }

  /** Resolves with whether the account ended up signed in; never rejects. */
  async function start(kind: AccountKind, id: string, deviceAuth = false): Promise<boolean> {
    const key = accountKey(kind, id)
    const prev = pending.get(key)
    if (prev) {
      if (runs[key]?.deviceAuth === deviceAuth) return prev
      // Switching flow (Codex browser → device code): the CLI allows one login
      // per account, so the old one has to end first.
      await stop(kind, id)
    }
    const run = reactive<LoginRun>({ state: 'running', url: null, code: null, deviceAuth, email: null, note: null, error: null })
    runs[key] = run
    const done = (async () => {
      try {
        const result = kind === 'claude' ? await claudeStore.login(id) : await codexStore.login(id, deviceAuth)
        run.email = result.email
        run.state = result.logged_in ? 'done' : 'failed'
        if (!result.logged_in) run.error = t('settings.accounts.login.notSignedIn')
        return result.logged_in
      } catch (e) {
        const msg = String(e)
        if (msg.includes('cancelled')) {
          run.state = 'cancelled'
        } else {
          run.state = 'failed'
          // OpenAI refuses the device code unless the account turned it on:
          // say how, instead of the CLI's raw output.
          run.error = kind === 'codex' && deviceAuth && isCodexDeviceAuthRefusal(msg, !!run.code)
            ? t('accountLogin.deviceAuthOff')
            : backendErrorText(e, t)
        }
        return false
      } finally {
        if (runs[key] === run) pending.delete(key)
      }
    })()
    pending.set(key, done)
    return done
  }

  function cancel(kind: AccountKind, id: string): Promise<void> {
    const store = kind === 'claude' ? claudeStore : codexStore
    return store.cancelLogin(id).catch((err) => logIgnored('accountLogin.cancel', err))
  }

  /** Cancel and wait until the CLI is gone (before deleting the account, or a restart). */
  async function stop(kind: AccountKind, id: string): Promise<void> {
    const p = pending.get(accountKey(kind, id))
    if (!p) return
    await cancel(kind, id)
    await p
  }

  /** Claude only: the code the manual sign-in page shows, for the waiting CLI. */
  async function submitCode(id: string, code: string): Promise<void> {
    const run = running('claude', id)
    if (!run || !code.trim()) return
    run.note = null
    run.error = null
    try {
      await claudeStore.submitLoginCode(id, code.trim())
    } catch (e) {
      run.error = backendErrorText(e, t)
    }
  }

  function clear(kind: AccountKind, id: string) {
    const key = accountKey(kind, id)
    if (runs[key]?.state !== 'running') delete runs[key]
  }

  onMounted(async () => {
    unlisten.push(
      await listen<{ accountId: string; url: string }>('claude_login_url', (e) => {
        const run = running('claude', e.payload.accountId)
        if (run) run.url = e.payload.url
      }),
      await listen<{ accountId: string; url: string }>('codex_login_url', (e) => {
        const run = running('codex', e.payload.accountId)
        if (run) run.url = e.payload.url
      }),
      await listen<{ accountId: string; code: string }>('codex_login_code', (e) => {
        const run = running('codex', e.payload.accountId)
        if (run) run.code = e.payload.code
      }),
      // The CLI keeps waiting after such a message, so the run stays running
      // and the message is a note, not an error; the latest one replaces it.
      await listen<{ accountId: string; text: string }>('claude_login_output', (e) => {
        const run = running('claude', e.payload.accountId)
        if (run) run.note = e.payload.text
      }),
    )
  })

  onUnmounted(() => {
    for (const fn of unlisten) fn()
    // Don't leave a background login behind a screen that's gone.
    for (const [key, run] of Object.entries(runs)) {
      if (run.state !== 'running') continue
      const i = key.indexOf(':')
      void cancel(key.slice(0, i) as AccountKind, key.slice(i + 1))
    }
  })

  return { runs, running, start, cancel, stop, submitCode, clear }
}

export type AccountLogin = ReturnType<typeof useAccountLogin>
