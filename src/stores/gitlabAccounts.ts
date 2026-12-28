import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import type { ImpactPlan } from '@/lib/impactPlan'
import { startAccountsSync } from '@/lib/accountsSync'
import { ref } from 'vue'

export interface GitlabAccount {
  id: string
  label: string
  username: string | null
  host: string | null
  email: string | null
  scopes: string[]
  has_pat: boolean
  created_at: string
}

export interface GitlabPatValidation {
  username: string
  email: string | null
  scopes: string[]
}

export const useGitlabAccountsStore = defineStore('gitlabAccounts', () => {
  const accounts = ref<GitlabAccount[]>([])
  const loading = ref(false)
  const error = ref<string | null>(null)

  // One listener per window from the first load on: a change made in another
  // window (or by the remote) re-reads the list here (lib/accountsSync.ts).
  let syncing = false
  async function fetch() {
    if (!syncing) {
      syncing = true
      void startAccountsSync(listen, 'gitlab', fetch)
    }
    loading.value = true
    error.value = null
    try {
      accounts.value = await invoke<GitlabAccount[]>('list_gitlab_accounts')
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
    } finally {
      loading.value = false
    }
  }

  async function create(
    label: string,
    pat: string,
    host?: string,
    email?: string,
  ): Promise<GitlabAccount> {
    const account = await invoke<GitlabAccount>('create_gitlab_account', {
      label,
      pat,
      host: host?.trim() ? host.trim() : null,
      email: email?.trim() ? email.trim() : null,
    })
    await fetch()
    return account
  }

  async function update(
    id: string,
    label: string,
    pat?: string,
    host?: string,
    email?: string,
  ): Promise<GitlabAccount> {
    const account = await invoke<GitlabAccount>('update_gitlab_account', {
      id,
      label,
      pat: pat?.trim() ? pat.trim() : null,
      host: host?.trim() ? host.trim() : null,
      email: email?.trim() ? email.trim() : null,
    })
    await fetch()
    return account
  }

  /** What deleting the account changes in the projects (shown before it). */
  async function previewRemove(id: string): Promise<ImpactPlan> {
    return invoke<ImpactPlan>('preview_delete_gitlab_account', { id })
  }

  async function remove(id: string, expectedFingerprint?: string): Promise<void> {
    await invoke('delete_gitlab_account', { id, expectedFingerprint })
    await fetch()
  }

  async function validate(id: string): Promise<GitlabPatValidation> {
    return invoke<GitlabPatValidation>('validate_gitlab_account', { id })
  }

  return { accounts, loading, error, fetch, create, update, previewRemove, remove, validate }
})
