import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { startAccountsSync } from '@/lib/accountsSync'
import type { ImpactPlan } from '@/lib/impactPlan'
import { ref } from 'vue'
import type { AccountBudget, BalanceRecommendation } from '@/stores/claudeAccounts'

// Codex (ChatGPT) accounts, each signed in with `codex login` under its own
// CODEX_HOME. As for Claude, the first account added is the default; the global
// `~/.codex` login is used only while there is no account.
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
  // As in the Claude store: a stale reply never replaces a newer list.
  const loaded = ref(false)
  let generation = 0
  async function fetch() {
    if (!syncing) {
      syncing = true
      void startAccountsSync(listen, 'codex', fetch)
    }
    const mine = ++generation
    loading.value = true
    error.value = null
    try {
      const list = await invoke<CodexAccount[]>('list_codex_accounts')
      if (mine !== generation) return
      accounts.value = list
      loaded.value = true
      await Promise.all(list.map(a => fetchBudget(a.id)))
      await fetchBalance()
    } catch (e) {
      if (mine === generation) error.value = backendErrorText(e, i18n.global.t)
    } finally {
      if (mine === generation) loading.value = false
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
      usageErrors.value[id] = backendErrorText(e, i18n.global.t)
      // Probe is best-effort; fall back to the latest stored snapshot below.
    } finally {
      refreshingUsage.value[id] = false
      await fetchBudget(id)
    }
  }

  // Every account once per app session (the startup probe covers only the
  // global ~/.codex login), one at a time. See the Claude store.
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

  /** `expectedFingerprint`: the plan the user agreed to; null = no plan shown, not checked. */
  async function remove(id: string, expectedFingerprint: string | null = null): Promise<void> {
    await invoke('delete_codex_account', { id, expectedFingerprint })
    await fetch()
  }

  /** What deleting the account changes (projects, sessions, the default), read only. */
  function previewRemove(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_delete_codex_account', { id })
  }

  async function setDefault(id: string): Promise<void> {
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
    accounts, loaded, balance, loading, error, budgets, refreshingUsage, usageErrors,
    fetch, fetchBudget, fetchBalance, refreshUsage, probeAccountsUsageOnce, create, rename, remove, previewRemove, setDefault, login, cancelLogin, validate,
  }
})
