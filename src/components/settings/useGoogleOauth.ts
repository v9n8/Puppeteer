// One Google sign-in of Settings → Google (add account, or "Login" on a row),
// for the "Sign in from another machine" path (AU-48). The sign-in itself is
// still the one blocking `add_google_account` / `reauth_google_account` invoke;
// this tracks its attempt id, the consent page the backend announces, and the
// paste / cancel calls. Create one per sign-in spot: it cancels a sign-in still
// waiting when the screen goes away.
import { onMounted, onUnmounted, reactive } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import { canSubmitPaste, googleOauthErrorKey, isCurrentAttempt } from '@/lib/googleOauth'

export interface GoogleOauthState {
  attempt: string | null
  /** The consent page, once the backend has its listener up. */
  url: string | null
  browserOpened: boolean
  error: string | null
  submitting: boolean
  /** A paste was accepted; the token exchange is running. */
  finishing: boolean
}

interface GoogleOauthUrlEvent {
  attempt: string
  url: string
  browserOpened: boolean
}

export function useGoogleOauth() {
  const { t } = useI18n()
  const state = reactive<GoogleOauthState>({
    attempt: null, url: null, browserOpened: true, error: null, submitting: false, finishing: false,
  })
  let unlisten: UnlistenFn | null = null

  /** Start tracking a new sign-in; pass the id to the invoke as `attempt`. */
  function newAttempt(): string {
    const attempt = crypto.randomUUID()
    Object.assign(state, { attempt, url: null, browserOpened: true, error: null, submitting: false, finishing: false })
    return attempt
  }

  /** The invoke of `attempt` settled, however it ended; a stale one is ignored. */
  function end(attempt: string) {
    if (!isCurrentAttempt(state.attempt, attempt)) return
    Object.assign(state, { attempt: null, url: null, error: null, submitting: false, finishing: false })
  }

  async function submit(pasted: string): Promise<void> {
    if (!state.attempt || !canSubmitPaste(pasted)) return
    state.error = null
    state.submitting = true
    try {
      await invoke('submit_google_oauth_redirect', { attempt: state.attempt, pasted })
      state.finishing = true
    } catch (e) {
      // The sign-in keeps waiting: the user may paste again.
      const key = googleOauthErrorKey(e)
      state.error = key ? t(key) : backendErrorText(e, t)
    } finally {
      state.submitting = false
    }
  }

  function cancel(): Promise<void> {
    const attempt = state.attempt
    if (!attempt) return Promise.resolve()
    return invoke('cancel_google_oauth', { attempt }).then(() => {}, () => {})
  }

  onMounted(async () => {
    unlisten = await listen<GoogleOauthUrlEvent>('google_oauth_url', (e) => {
      if (e.payload.attempt !== state.attempt) return
      state.url = e.payload.url
      state.browserOpened = e.payload.browserOpened
    })
  })

  onUnmounted(() => {
    unlisten?.()
    // Don't leave a sign-in waiting behind a screen that's gone.
    void cancel()
  })

  return { state, newAttempt, end, submit, cancel }
}

export type GoogleOauth = ReturnType<typeof useGoogleOauth>
