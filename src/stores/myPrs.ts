import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { computed, ref } from 'vue'
import { invoke } from '@/lib/tauri'
import { MY_PRS_UPDATED_EVENT } from '@/lib/prInboxWindow'
import { isOlderRound } from '@/lib/myPrs'
import { useFeaturesStore } from '@/stores/features'
import { usePrInboxStore, type PrInboxAccountError } from '@/stores/prInbox'

/** Mirrors the Rust `MyPrGroup`, in display order (lib/myPrs `MY_PR_GROUPS`). */
export type MyPrGroup = 'action' | 'ready' | 'waiting' | 'draft'

/** Mirrors the Rust `ReviewState`. */
export type MyPrReviewState = 'approved' | 'approved_stale' | 'changes_requested' | 'commented' | 'pending'

/** Mirrors the Rust `MyPrReviewer`: a user / bot login, or a team slug. */
export interface MyPrReviewer {
  login: string
  kind: 'user' | 'team'
  avatar_url: string | null
  is_bot: boolean
  state: MyPrReviewState
}

/** An open PR one of the user's accounts authored — mirrors the Rust `MyPrItem`. */
export interface MyPrItem {
  /** `owner/repo#number`, lowercased. */
  key: string
  account_id: string
  account_label: string
  owner: string
  repo: string
  number: number
  title: string
  html_url: string
  draft: boolean
  updated_at: string
  group: MyPrGroup
  review_decision: string | null
  /** Head commit's checks; null for none or unknown. */
  ci_state: string | null
  conflict: boolean
  reviewers: MyPrReviewer[]
  /** Unresolved threads started by a person. */
  open_threads: number
}

/** The My PRs part of the backend's last round (`get_cached_my_prs`, the
 * `my-prs://updated` event) — mirrors the Rust `CachedMyPrs`. */
export interface CachedMyPrs {
  items: MyPrItem[]
  errors: PrInboxAccountError[]
  fetched_accounts: string[]
  /** RFC 3339 (UTC) time the round finished. */
  fetched_at: string
  /** This part failed (e.g. timed out); `items` are the last ones that loaded. */
  error: string | null
}

export const useMyPrsStore = defineStore('myPrs', () => {
  const inbox = usePrInboxStore()
  const items = ref<MyPrItem[]>([])
  const warnings = ref<PrInboxAccountError[]>([])
  const error = ref<string | null>(null)
  // `fetched_at` of the round shown; null before the first.
  const lastRefreshedAt = ref<string | null>(null)
  /** A round's result arrived (the skeleton shows until then). */
  const loaded = computed(() => lastRefreshedAt.value !== null)
  // One round fetches both lists: the review list's refresh is this one's.
  const loading = computed(() => inbox.loading)

  /** Show a round; an older one arriving late (event vs cache read) is ignored. */
  function apply(mine: CachedMyPrs) {
    if (isOlderRound(lastRefreshedAt.value, mine.fetched_at)) return
    items.value = mine.items
    warnings.value = mine.errors
    error.value = mine.error
    lastRefreshedAt.value = mine.fetched_at
  }

  async function readCache() {
    try {
      const cached = await invoke<CachedMyPrs | null>('get_cached_my_prs')
      if (cached) apply(cached)
    } catch (err) {
      // The review list's refresh shows errors (switch off, backend down).
      console.warn('[myPrs] cannot read the cached list', err)
    }
  }

  let syncing: Promise<void> | null = null
  /** Once per window: follow the backend's rounds, then show the cached list
   * if there is one (no GitHub call). */
  function startSync(): Promise<void> {
    syncing ??= (async () => {
      try {
        await listen<CachedMyPrs>(MY_PRS_UPDATED_EVENT, (ev) => apply(ev.payload))
      } catch {
        /* outside the Tauri shell */
      }
      if (!(await useFeaturesStore().isOnAfterLoad('code_hosting.pr_inbox'))) return
      await readCache()
    })()
    return syncing
  }

  /** Run a round (both lists) or join the one running, then show its My PRs. */
  async function refresh() {
    await inbox.refresh()
    await readCache()
  }

  return { items, warnings, error, lastRefreshedAt, loaded, loading, apply, startSync, refresh }
})
