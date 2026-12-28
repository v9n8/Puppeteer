import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import type { ImpactPlan } from '@/lib/impactPlan'
import { startAccountsSync } from '@/lib/accountsSync'
import { ref } from 'vue'

export interface GithubAccount {
  id: string
  label: string
  username: string | null
  scopes: string[]
  has_pat: boolean
  created_at: string
}

export interface PatValidation {
  username: string
  scopes: string[]
  has_repo_scope: boolean
  /** Absent from older builds: read as classic. */
  token_kind?: 'classic' | 'fine_grained'
  /** Classic token with repo but no org-read scope (team reviewers hidden). */
  missing_read_org?: boolean
}

export const useGithubAccountsStore = defineStore('githubAccounts', () => {
  const accounts = ref<GithubAccount[]>([])
  const loading = ref(false)
  const error = ref<string | null>(null)

  // One listener per window from the first load on: a change made in another
  // window (or by the remote) re-reads the list here (lib/accountsSync.ts).
  let syncing = false
  async function fetch() {
    if (!syncing) {
      syncing = true
      void startAccountsSync(listen, 'github', fetch)
    }
    loading.value = true
    error.value = null
    try {
      accounts.value = await invoke<GithubAccount[]>('list_github_accounts')
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
    } finally {
      loading.value = false
    }
  }

  async function create(label: string, pat: string): Promise<GithubAccount> {
    const account = await invoke<GithubAccount>('create_github_account', { label, pat })
    await fetch()
    return account
  }

  async function update(id: string, label: string, pat?: string): Promise<GithubAccount> {
    const account = await invoke<GithubAccount>('update_github_account', {
      id,
      label,
      pat: pat?.trim() ? pat.trim() : null,
    })
    await fetch()
    return account
  }

  /** What deleting the account changes in the projects (shown before it). */
  async function previewRemove(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_delete_github_account', { id })
  }

  async function remove(id: string, expectedFingerprint?: string): Promise<void> {
    await invoke('delete_github_account', { id, expectedFingerprint })
    await fetch()
  }

  async function validate(id: string): Promise<PatValidation> {
    return invoke<PatValidation>('validate_github_account', { id })
  }

  return { accounts, loading, error, fetch, create, update, previewRemove, remove, validate }
})
