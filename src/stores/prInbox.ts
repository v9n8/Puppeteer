import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { ref } from 'vue'
import { PR_INBOX_UPDATED_EVENT } from '@/lib/prInboxWindow'
import { useFeaturesStore } from '@/stores/features'
import { useGithubAccountsStore } from '@/stores/githubAccounts'
import { PR_GROUP_BY_OPTIONS, type PrGroupBy } from '@/lib/prInboxGrouping'
import { normalizeLogin, sanitizeBotLogins, sanitizeFilters, emptyFilters, type PrFilters } from '@/lib/prInboxFilters'
import { INBOX_TAB_KEY, readInboxTab, writeInboxTab, type InboxTab } from '@/lib/myPrs'
import { hiddenPrKey, pruneHiddenPrKeys, sanitizeHiddenPrKeys } from '@/lib/prInboxHidden'

/** A PR awaiting the user's review — mirrors the Rust `PrInboxItem`. */
export interface PrInboxItem {
  account_id: string
  account_label: string
  owner: string
  repo: string
  number: number
  title: string
  html_url: string
  author_login: string
  author_avatar_url: string | null
  /** GitHub reports the author as a Bot, or the login ends with `[bot]`. */
  author_is_bot: boolean
  draft: boolean
  labels: string[]
  updated_at: string
  mapped: boolean
  project_id: string | null
  repo_id: string | null
  project_name: string | null
  existing_run_id: string | null
  existing_run_status: string | null
  /** All of the user's accounts asked to review this PR (first = `account_id`,
   * the account the Review action runs as). */
  reviewer_accounts: PrInboxReviewerAccount[]
  /** Other pending reviewers (users / teams), excluding the user's accounts.
   * Best-effort — empty when the backend's GraphQL lookup failed. */
  requested_reviewers: PrRequestedReviewer[]
  /** GitHub's head commit this round; null when the GraphQL lookup failed. */
  head_sha: string | null
  /** `head_sha` in the linked review run's task file; null when unknown. */
  reviewed_head_sha: string | null
  /** The PR got new commits since its review → "Re-review". */
  needs_rereview: boolean
  // GitHub facts of the PR (Rust `PrStats`); each null when unknown.
  additions: number | null
  deletions: number | null
  changed_files: number | null
  /** `APPROVED` / `CHANGES_REQUESTED` / `REVIEW_REQUIRED`. */
  review_decision: string | null
  /** Head commit's checks: `SUCCESS` / `FAILURE` / `ERROR` / `PENDING` / `EXPECTED`. */
  ci_state: string | null
  /** Latest time one of the user's accounts was asked to review. */
  review_requested_at: string | null
  /** Label of another own account that already reviewed the PR → hidden by default. */
  reviewed_elsewhere_by: string | null
}

/** Mirrors the Rust `PrInboxReviewerAccount`. */
export interface PrInboxReviewerAccount {
  account_id: string
  account_label: string
}

/** Mirrors the Rust `PrRequestedReviewer`. */
export interface PrRequestedReviewer {
  login_or_slug: string
  kind: 'user' | 'team'
  avatar_url: string | null
}

/** Card layout: the full card, or one compact row per PR. */
export type PrInboxDensity = 'comfortable' | 'compact'

/** An account whose review-request fetch failed — mirrors the Rust
 * `PrInboxAccountError`. Surfaced as a warning so a transiently-missing PR
 * reads as "try again" instead of "no PRs". */
export interface PrInboxAccountError {
  account_id: string
  account_label: string
  message: string
}

/** Aggregated inbox result — mirrors the Rust `PrInboxResult`. */
export interface PrInboxResult {
  items: PrInboxItem[]
  errors: PrInboxAccountError[]
  /** Accounts whose search answered this round. */
  fetched_accounts: string[]
}

/** The backend's last round (`get_cached_pr_inbox`, `refresh_pr_inbox`, the
 * `pr-inbox://updated` event) — mirrors the Rust `CachedPrInbox`. */
export interface CachedPrInbox extends PrInboxResult {
  /** RFC 3339 (UTC) time the round finished. */
  fetched_at: string
}

/** Stable key for a PR across accounts (owner/repo#number). */
export function prKey(item: Pick<PrInboxItem, 'owner' | 'repo' | 'number'>): string {
  return `${item.owner}/${item.repo}#${item.number}`
}

// Inbox view preferences — lasting reading choices, persisted like uiLayout's.
const GROUP_BY_KEY = 'puppeteer.prInbox.groupBy'
const HIDE_BOTS_KEY = 'puppeteer.prInbox.hideBots'
const COLLAPSED_KEY = 'puppeteer.prInbox.collapsedGroups'
const FILTERS_KEY = 'puppeteer.prInbox.filters'
const DENSITY_KEY = 'puppeteer.prInbox.density'
const BOT_LOGINS_KEY = 'puppeteer.prInbox.botLogins'
const SHOW_REVIEWED_ELSEWHERE_KEY = 'puppeteer.prInbox.showReviewedElsewhere'
const HIDDEN_PRS_KEY = 'puppeteer.prInbox.hiddenPrs'

/** Read + JSON-parse a stored value, or undefined when missing/corrupt. */
function readJson(key: string): unknown {
  try {
    const raw = localStorage.getItem(key)
    return raw == null ? undefined : JSON.parse(raw)
  } catch {
    return undefined
  }
}

function writeStorage(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    /* storage unavailable — keep the in-memory choice */
  }
}

function loadDensity(): PrInboxDensity {
  try {
    if (localStorage.getItem(DENSITY_KEY) === 'compact') return 'compact'
  } catch {
    /* storage unavailable — fall through to the default */
  }
  return 'comfortable'
}

function loadGroupBy(): PrGroupBy {
  try {
    const v = localStorage.getItem(GROUP_BY_KEY)
    if (v && (PR_GROUP_BY_OPTIONS as readonly string[]).includes(v)) return v as PrGroupBy
  } catch {
    /* storage unavailable — fall through to the default */
  }
  return 'project'
}

function loadHideBots(): boolean {
  try {
    // Only the two values setHideBots writes count; anything else → default on.
    const v = localStorage.getItem(HIDE_BOTS_KEY)
    if (v === '0') return false
  } catch {
    /* storage unavailable — fall through to the default */
  }
  return true
}

function loadShowReviewedElsewhere(): boolean {
  try {
    return localStorage.getItem(SHOW_REVIEWED_ELSEWHERE_KEY) === '1'
  } catch {
    return false
  }
}

/** Explicit per-group collapsed overrides (group key → collapsed). Groups not
 * listed fall back to their default (see `isGroupCollapsedByDefault`). */
function loadCollapsed(): Record<string, boolean> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? '{}')
    if (parsed && typeof parsed === 'object' && Object.getPrototypeOf(parsed) === Object.prototype) {
      // Keep only well-formed entries so a hand-edited / stale value can't
      // leak non-boolean collapse states into the view.
      const out: Record<string, boolean> = {}
      for (const [key, value] of Object.entries(parsed)) {
        if (typeof value === 'boolean') out[key] = value
      }
      return out
    }
  } catch {
    /* corrupt or unavailable — start fresh */
  }
  return {}
}

export const usePrInboxStore = defineStore('prInbox', () => {
  const items = ref<PrInboxItem[]>([])
  const loading = ref(false)
  const error = ref<string | null>(null)
  // Per-account fetch failures (partial success): the inbox still shows the PRs
  // it did load, but warns that some accounts failed so a missing PR doesn't
  // read as "no PRs".
  const warnings = ref<PrInboxAccountError[]>([])
  // `fetched_at` of the round shown (the backend's cache); null before the first.
  const lastRefreshedAt = ref<string | null>(null)
  // Epoch ms of the last refresh ATTEMPT (success or not) — what throttles
  // automatic refreshes, so a failing one (rate limit, network, bad PAT)
  // doesn't re-fire every search on each trigger.
  const lastAttemptAt = ref(0)
  // Keys of PRs currently being turned into a review run (button disabled state).
  const reviewingKeys = ref<Set<string>>(new Set())
  const groupBy = ref<PrGroupBy>(loadGroupBy())
  const hideBots = ref(loadHideBots())
  const showReviewedElsewhere = ref(loadShowReviewedElsewhere())
  const tab = ref<InboxTab>(readInboxTab(() => localStorage))
  const collapsedGroups = ref<Record<string, boolean>>(loadCollapsed())
  // Values are validated on load; ones no longer present in the inbox are
  // ignored at filter time (prInboxFilters.effectiveFilters), not deleted.
  const filters = ref<PrFilters>(sanitizeFilters(readJson(FILTERS_KEY)))
  const density = ref<PrInboxDensity>(loadDensity())
  // Extra logins the user treats as bots, on top of GitHub's own bot flag.
  const botLogins = ref<string[]>(sanitizeBotLogins(readJson(BOT_LOGINS_KEY)))
  // PRs hidden one by one from the review list (lib/prInboxHidden keys).
  const hiddenPrs = ref<string[]>(sanitizeHiddenPrKeys(readJson(HIDDEN_PRS_KEY)))

  /** Configured GitHub account ids for the prune rule; null while this window
   * has not loaded them (an empty list reads the same: with no account a round
   * lists nothing, and keeping the keys costs nothing). */
  function githubAccountIds(): string[] | null {
    const ids = useGithubAccountsStore().accounts.map(a => a.id)
    return ids.length > 0 ? ids : null
  }

  /** Show a round; an older one arriving late (event vs command answer) is ignored. */
  function apply(inbox: CachedPrInbox) {
    if (lastRefreshedAt.value && inbox.fetched_at < lastRefreshedAt.value) return
    items.value = inbox.items
    warnings.value = inbox.errors
    lastRefreshedAt.value = inbox.fetched_at
    // Here, not in the view: the main window applies rounds too, so keys of
    // PRs that left the list are dropped even while the PR Inbox is closed
    // (once that window has loaded the GitHub accounts).
    const kept = pruneHiddenPrKeys(hiddenPrs.value, inbox, githubAccountIds())
    if (kept.length !== hiddenPrs.value.length) setHiddenPrs(kept)
  }

  /** Ask the backend for a round (or join the one running); every window gets it
   * through `pr-inbox://updated`, this one through the answer too. */
  async function refresh() {
    loading.value = true
    lastAttemptAt.value = Date.now()
    error.value = null
    try {
      apply(await invoke<CachedPrInbox>('refresh_pr_inbox'))
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
    } finally {
      loading.value = false
    }
  }

  // The hide-bots switch, the bot list and the hidden PRs live in
  // localStorage, shared by the windows: another window's change arrives as a
  // `storage` event, so the main window's badge follows a choice made in the
  // PR Inbox window.
  function onStorage(change: StorageEvent) {
    if (change.key === HIDE_BOTS_KEY) hideBots.value = loadHideBots()
    else if (change.key === BOT_LOGINS_KEY) botLogins.value = sanitizeBotLogins(readJson(BOT_LOGINS_KEY))
    else if (change.key === SHOW_REVIEWED_ELSEWHERE_KEY) showReviewedElsewhere.value = loadShowReviewedElsewhere()
    else if (change.key === INBOX_TAB_KEY) tab.value = readInboxTab(() => localStorage)
    else if (change.key === HIDDEN_PRS_KEY) hiddenPrs.value = sanitizeHiddenPrKeys(readJson(HIDDEN_PRS_KEY))
  }

  let syncing: Promise<void> | null = null
  /** Once per window: follow the backend's rounds and the other windows' bot
   * settings, then show the cached round if there is one (no GitHub call). */
  function startSync(): Promise<void> {
    syncing ??= (async () => {
      window.addEventListener('storage', onStorage)
      try {
        await listen<CachedPrInbox>(PR_INBOX_UPDATED_EVENT, (ev) => apply(ev.payload))
      } catch {
        /* outside the Tauri shell */
      }
      if (!(await useFeaturesStore().isOnAfterLoad('code_hosting.pr_inbox'))) return
      try {
        const cached = await invoke<CachedPrInbox | null>('get_cached_pr_inbox')
        if (cached) apply(cached)
      } catch (err) {
        // The screen's own refresh shows errors; the badge just stays empty.
        console.warn('[prInbox] cannot read the cached inbox', err)
      }
    })()
    return syncing
  }

  function setReviewing(key: string, on: boolean) {
    const next = new Set(reviewingKeys.value)
    if (on) next.add(key)
    else next.delete(key)
    reviewingKeys.value = next
  }

  /** Attach a just-created review run to its PR so the button reflects the
   * linked session immediately, without waiting for a refresh. */
  function linkRun(key: string, runId: string, status: string) {
    const item = items.value.find(i => prKey(i) === key)
    if (item) {
      item.existing_run_id = runId
      item.existing_run_status = status
    }
  }

  /** The prompt the next re-review sends (the user's own, or the default). */
  function loadRereviewPrompt(): Promise<string> {
    return invoke<string>('get_pr_inbox_rereview_prompt')
  }

  /** A re-review failed after re-fetching the task file: put the reviewed
   * `head_sha` back so the PR stays flagged. */
  function restoreReviewedHead(runId: string, headSha: string): Promise<void> {
    return invoke<void>('restore_pr_task_head_sha', { runId, headSha })
  }

  /** A re-review just resumed the PR's run: show it as reviewing the new head
   * until the next round reads the re-fetched task file. */
  function markRereviewStarted(key: string) {
    const item = items.value.find(i => prKey(i) === key)
    if (item) {
      item.existing_run_status = 'running'
      item.needs_rereview = false
      item.reviewed_head_sha = item.head_sha
    }
  }

  function setGroupBy(value: PrGroupBy) {
    groupBy.value = value
    try {
      localStorage.setItem(GROUP_BY_KEY, value)
    } catch {
      /* storage unavailable — keep the in-memory choice */
    }
  }

  function setHideBots(value: boolean) {
    hideBots.value = value
    try {
      localStorage.setItem(HIDE_BOTS_KEY, value ? '1' : '0')
    } catch {
      /* storage unavailable — keep the in-memory choice */
    }
  }

  function setShowReviewedElsewhere(value: boolean) {
    showReviewedElsewhere.value = value
    writeStorage(SHOW_REVIEWED_ELSEWHERE_KEY, value ? '1' : '0')
  }

  function setTab(value: InboxTab) {
    tab.value = value
    writeInboxTab(() => localStorage, value)
  }

  function setGroupCollapsed(key: string, collapsed: boolean) {
    collapsedGroups.value = { ...collapsedGroups.value, [key]: collapsed }
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify(collapsedGroups.value))
    } catch {
      /* storage unavailable — keep the in-memory choice */
    }
  }

  function setFilters(next: PrFilters) {
    filters.value = sanitizeFilters(next)
    writeStorage(FILTERS_KEY, JSON.stringify(filters.value))
  }

  function clearFilters() {
    setFilters(emptyFilters())
  }

  function setDensity(value: PrInboxDensity) {
    density.value = value
    writeStorage(DENSITY_KEY, value)
  }

  function setBotLogins(logins: string[]) {
    botLogins.value = sanitizeBotLogins(logins)
    writeStorage(BOT_LOGINS_KEY, JSON.stringify(botLogins.value))
  }

  function addBotLogin(login: string) {
    setBotLogins([...botLogins.value, login])
  }

  function removeBotLogin(login: string) {
    const n = normalizeLogin(login)
    setBotLogins(botLogins.value.filter(l => l !== n))
  }

  function setHiddenPrs(keys: readonly string[]) {
    hiddenPrs.value = sanitizeHiddenPrKeys(keys)
    writeStorage(HIDDEN_PRS_KEY, JSON.stringify(hiddenPrs.value))
  }

  function hidePr(item: Pick<PrInboxItem, 'owner' | 'repo' | 'number'>) {
    setHiddenPrs([...hiddenPrs.value, hiddenPrKey(item)])
  }

  function unhidePr(key: string) {
    setHiddenPrs(hiddenPrs.value.filter(k => k !== key))
  }

  function unhideAllPrs() {
    setHiddenPrs([])
  }

  return {
    items, loading, error, warnings, lastRefreshedAt, lastAttemptAt, reviewingKeys,
    groupBy, hideBots, showReviewedElsewhere, tab, collapsedGroups, filters, density, botLogins, hiddenPrs,
    refresh, startSync, setReviewing, linkRun, loadRereviewPrompt, restoreReviewedHead, markRereviewStarted, setGroupBy, setHideBots,
    setShowReviewedElsewhere, setTab, setGroupCollapsed,
    setFilters, clearFilters, setDensity, setBotLogins, addBotLogin, removeBotLogin,
    hidePr, unhidePr, unhideAllPrs,
  }
})
