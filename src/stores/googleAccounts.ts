import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { startAccountsSync } from '@/lib/accountsSync'
import { ref } from 'vue'
import type { GoogleAccount } from '@/stores/googleCalendar'

// Google accounts (Drive / Gmail / Calendar via OAuth) as Settings → Connections
// lists them: shared by the list, its nav badge and the Google editor, so an
// add or delete in the editor shows in the list at once. The Calendar keeps its
// own copy (googleCalendar), with its per-account visibility.
export const useGoogleAccountsStore = defineStore('googleAccounts', () => {
  const accounts = ref<GoogleAccount[]>([])

  // One listener per window from the first load on: a change made in another
  // window (or by the remote) re-reads the list here (lib/accountsSync.ts).
  let syncing = false
  async function fetch() {
    if (!syncing) {
      syncing = true
      void startAccountsSync(listen, 'google', fetch)
    }
    accounts.value = await invoke<GoogleAccount[]>('list_google_accounts')
  }

  /** Whether an OAuth client (Client ID / Secret) is saved, so a sign-in needs no re-entry. */
  async function hasClient(): Promise<boolean> {
    return (await invoke<{ has_client: boolean }>('google_client_status')).has_client
  }

  /**
   * Sign in a new account (the Calendar's first-run wizard). `scopeSet: 'calendar'`
   * asks Google for Calendar + email only; the client pair is sent only when entered.
   */
  async function add(args: {
    label: string
    attempt: string
    scopeSet: 'calendar'
    clientId?: string
    clientSecret?: string
  }): Promise<GoogleAccount> {
    // This list follows through the accounts-changed event the backend emits.
    return invoke<GoogleAccount>('add_google_account', args)
  }

  return { accounts, fetch, hasClient, add }
})
