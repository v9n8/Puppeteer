import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { startAccountsSync } from '@/lib/accountsSync'
import { computed, ref } from 'vue'
import { showSharedCodexLogin } from '@/lib/engineAccounts'
import type { AccountBudget, BalanceRecommendation } from '@/stores/claudeAccounts'

// Codex (ChatGPT) accounts, each signed in with `codex login` under its own
// CODEX_HOME. No account is the default until the user picks one: Codex runs
// then use the shared `~/.codex` login.
export interface CodexAccount {
  id: string
  label: string
  home_dir: string
  email: string | null
  auth_method: string | null
  status: string
  is_default: boolean
  last_checked_at: string | null
  created_at: string
}

export interface CodexValidation {
  logged_in: boolean
  status: string
  email: string | null
  auth_method: string | null
}

export const useCodexAccountsStore = defineStore('codexAccounts', () => {
  const accounts = ref<CodexAccount[]>([])
  const sharedAuthFile = ref<boolean | null>(null)
  const sharedLoginVisible = computed(() => showSharedCodexLogin(accounts.value, sharedAuthFile.value))
  // Latest auto-balance verdict (which account should be default + the spread).
  const balance = ref<BalanceRecommendation | null>(null)
  const loading = ref(false)
  const error = ref<string | null>(null)
  // Per-account plan-usage verdict, keyed by account id (UX-41).
  const budgets = ref<Record<string, AccountBudget>>({})
  // Per-account live-probe state for the usage ring's refresh button.
  const refreshingUsage = ref<Record<string, boolean>>({})
  const usageErrors = ref<Record<string, string | null>>({})

  // One listener per window from the first load on: a change made in another
  // window (or by the remote) re-reads the list here (lib/accountsSync.ts).
  let syncing = false
  async function fetch() {
    if (!syncing) {
      syncing = true
      void startAccountsSync(listen, 'codex', fetch)
    }
    loading.value = true
    error.value = null
    try {
      const [list] = await Promise.all([invoke<CodexAccount[]>('list_codex_accounts'), refreshSharedLogin()])
      accounts.value = list
      await Promise.all(accounts.value.map(a => fetchBudget(a.id)))
      await fetchBalance()
    } catch (e) {
      error.value = String(e)
    } finally {
      loading.value = false
    }
  }

  async function refreshSharedLogin() {
    try {
      sharedAuthFile.value = await invoke<boolean>('has_shared_codex_login')
    } catch {
      // Older Hosts may not provide this status.
    }
  }

  // Read-only balance verdict (lightest account + whether a swap is suggested).
  async function fetchBalance() {
    try {
      balance.value = await invoke<BalanceRecommendation>('get_codex_balance')
    } catch {
      // Best-effort; leave any prior value.
    }
  }

  async function fetchBudget(id: string) {
    try {
      budgets.value[id] = await invoke<AccountBudget>('get_codex_budget_status', { accountId: id })
    } catch {
      // Best-effort; leave any prior value.
    }
  }

  // Probe Codex for one account's rate limits (under its CODEX_HOME), then
  // re-read its verdict.
  async function refreshUsage(id: string): Promise<void> {
    if (refreshingUsage.value[id]) return
    refreshingUsage.value[id] = true
    usageErrors.value[id] = null
    try {
      await invoke('refresh_codex_plan_usage', { accountId: id })
    } catch (e) {
      usageErrors.value[id] = String(e)
      // Probe is best-effort; fall back to the latest stored snapshot below.
    } finally {
      refreshingUsage.value[id] = false
      await fetchBudget(id)
    }
  }

  // Every account once per app session (the startup probe covers only the
  // shared ~/.codex login), one at a time. See the Claude store.
  let usageProbed = false
  async function probeAccountsUsageOnce(): Promise<void> {
    if (usageProbed) return
    usageProbed = true
    for (const a of accounts.value) await refreshUsage(a.id)
  }

  async function create(label: string): Promise<CodexAccount> {
    const account = await invoke<CodexAccount>('create_codex_account', { label })
    await fetch()
    return account
  }

  async function rename(id: string, label: string): Promise<CodexAccount> {
    const account = await invoke<CodexAccount>('rename_codex_account', { id, label })
    await fetch()
    return account
  }

  async function remove(id: string): Promise<void> {
    await invoke('delete_codex_account', { id })
    await fetch()
  }

  /** `null` clears the default: Codex runs go back to the shared `~/.codex` login. */
  async function setDefault(id: string | null): Promise<void> {
    await invoke('set_default_codex_account', { id })
    await fetch()
  }

  // Runs `codex login` (or `codex login --device-auth`) in the background;
  // resolves once the CLI exits (or rejects on cancel/timeout/failure).
  async function login(id: string, deviceAuth = false): Promise<CodexValidation> {
    try {
      return await invoke<CodexValidation>('login_codex_account', { id, deviceAuth })
    } finally {
      await fetch()
    }
  }

  async function cancelLogin(id: string): Promise<void> {
    await invoke('cancel_codex_account_login', { id })
  }

  async function validate(id: string): Promise<CodexValidation> {
    const result = await invoke<CodexValidation>('validate_codex_account', { id })
    await fetch()
    return result
  }

  return {
    accounts, balance, loading, error, budgets, refreshingUsage, usageErrors, sharedAuthFile, sharedLoginVisible, refreshSharedLogin,
    fetch, fetchBudget, fetchBalance, refreshUsage, probeAccountsUsageOnce, create, rename, remove, setDefault, login, cancelLogin, validate,
  }
})
