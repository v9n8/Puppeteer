import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { startAccountsSync } from '@/lib/accountsSync'
import type { ImpactPlan } from '@/lib/impactPlan'
import type { QuotaWarnWindow } from '@/lib/quotaWarn'
import { ref } from 'vue'

export interface ClaudeAccount {
  id: string
  label: string
  config_dir: string
  email: string | null
  auth_method: string | null
  api_provider: string | null
  status: string
  is_default: boolean
  last_checked_at: string | null
  created_at: string
}

export interface ClaudeValidation {
  logged_in: boolean
  status: string
  email: string | null
  auth_method: string | null
  api_provider: string | null
}

export interface AccountBudget {
  source: 'plan' | 'disabled'
  period: string
  percent: number
  is_warning: boolean
  is_over: boolean
  reset: string | null
  captured_at: string | null
  is_stale: boolean
  status: 'allowed' | 'warning' | 'blocked' | null
  /** Badge only: the plan window behind `period` (e.g. `seven_day_opus`). */
  window?: string | null
  rolled_over: boolean
  /** A window reached the quota warning tier (`quota_warn_percent`); never blocks. */
  is_quota_warn?: boolean
  quota_warn_windows?: QuotaWarnWindow[]
}

export interface AccountLoad {
  id: string
  label: string
  load_percent: number
  source: string
  eligible: boolean
}

export interface BalanceRecommendation {
  enabled: boolean
  metric: 'plan' | 'ledger'
  current_default_id: string | null
  recommended_id: string | null
  should_swap: boolean
  threshold_pct: number
  min_swap_minutes: number
  last_swap_at: string | null
  accounts: AccountLoad[]
}

export const useClaudeAccountsStore = defineStore('claudeAccounts', () => {
  const accounts = ref<ClaudeAccount[]>([])
  // Latest auto-balance verdict (which account should be default + the spread).
  const balance = ref<BalanceRecommendation | null>(null)
  const loading = ref(false)
  const error = ref<string | null>(null)
  // Per-account plan-usage verdict, keyed by account id (populated lazily).
  const budgets = ref<Record<string, AccountBudget>>({})
  // Per-account live-probe state for the usage badge refresh button.
  const refreshingUsage = ref<Record<string, boolean>>({})
  const usageErrors = ref<Record<string, string | null>>({})

  // One listener per window from the first load on: a change made in another
  // window (or by the remote) re-reads the list here (lib/accountsSync.ts).
  let syncing = false
  // Session composers resolve the default account from this list, so a reply
  // that a newer read overtook must not replace it, and "not read yet" must
  // stay distinct from "no accounts".
  const loaded = ref(false)
  let generation = 0
  async function fetch() {
    if (!syncing) {
      syncing = true
      void startAccountsSync(listen, 'claude', fetch)
    }
    const mine = ++generation
    loading.value = true
    error.value = null
    try {
      const list = await invoke<ClaudeAccount[]>('list_claude_accounts')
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
      balance.value = await invoke<BalanceRecommendation>('get_claude_balance')
    } catch {
      // Best-effort; leave any prior value.
    }
  }

  async function fetchBudget(id: string) {
    try {
      budgets.value[id] = await invoke<AccountBudget>('get_claude_account_budget', { accountId: id })
    } catch {
      // Best-effort; leave any prior value.
    }
  }

  async function create(label: string): Promise<ClaudeAccount> {
    const account = await invoke<ClaudeAccount>('create_claude_account', { label })
    await fetch()
    return account
  }

  async function rename(id: string, label: string): Promise<ClaudeAccount> {
    const account = await invoke<ClaudeAccount>('rename_claude_account', { id, label })
    await fetch()
    return account
  }

  /** `expectedFingerprint`: the plan the user agreed to; null = no plan shown, not checked. */
  async function remove(id: string, expectedFingerprint: string | null = null): Promise<void> {
    await invoke('delete_claude_account', { id, expectedFingerprint })
    await fetch()
  }

  /** What deleting the account changes (projects, sessions, the default), read only. */
  function previewRemove(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_delete_claude_account', { id })
  }

  // Live-probe /usage for one account, then re-read its snapshot. Backs the
  // per-account refresh button on the usage badge.
  async function refreshUsage(id: string): Promise<void> {
    if (refreshingUsage.value[id]) return
    refreshingUsage.value[id] = true
    usageErrors.value[id] = null
    try {
      await invoke('refresh_plan_usage', { accountId: id })
    } catch (e) {
      usageErrors.value[id] = backendErrorText(e, i18n.global.t)
      // Probe is best-effort; fall back to the latest stored snapshot below.
    } finally {
      refreshingUsage.value[id] = false
      await fetchBudget(id)
    }
  }

  // The plan-usage probe once per app session for every account the startup
  // probe (budget store, default account) leaves out, so each status-bar ring
  // has numbers without a run on that account first. One at a time: each spawns
  // the CLI. Store state, so remounting the status bar doesn't probe again.
  let usageProbed = false
  async function probeOtherAccountsUsageOnce(): Promise<void> {
    if (usageProbed) return
    usageProbed = true
    for (const a of accounts.value.filter((a) => !a.is_default)) await refreshUsage(a.id)
  }

  async function setDefault(id: string): Promise<void> {
    await invoke('set_default_claude_account', { id })
    await fetch()
  }

  // Runs `claude auth login` in the background; resolves once the browser
  // flow finishes (or rejects on cancel/timeout/failure).
  async function login(id: string): Promise<ClaudeValidation> {
    try {
      return await invoke<ClaudeValidation>('login_claude_account', { id })
    } finally {
      await fetch()
    }
  }

  async function submitLoginCode(id: string, code: string): Promise<void> {
    await invoke('submit_claude_login_code', { id, code })
  }

  async function cancelLogin(id: string): Promise<void> {
    await invoke('cancel_claude_account_login', { id })
  }

  async function validate(id: string): Promise<ClaudeValidation> {
    const result = await invoke<ClaudeValidation>('validate_claude_account', { id })
    await fetch()
    return result
  }

  return { accounts, loaded, balance, loading, error, budgets, refreshingUsage, usageErrors, fetch, fetchBudget, fetchBalance, refreshUsage, probeOtherAccountsUsageOnce, create, rename, remove, previewRemove, setDefault, login, submitLoginCode, cancelLogin, validate }
})
