<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { emit as emitEvent } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { openUrl } from '@tauri-apps/plugin-opener'
import { usePrInboxStore, prKey, type PrInboxItem } from '@/stores/prInbox'
import { useMyPrsStore } from '@/stores/myPrs'
import { useRunsStore } from '@/stores/runs'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useConductorStore } from '@/stores/conductor'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useGithubAccountsStore } from '@/stores/githubAccounts'
import { composerDefaults } from '@/lib/composerChips'
import { backendErrorText } from '@/lib/backendError'
import { useProjectsStore } from '@/stores/projects'
import {
  Button, Skeleton, ContextMenu, DropdownItem, DropdownSeparator, EmptyState, PageHeader, Banner, SegmentedControl,
} from '@/components/ui'
import PrInboxCard from '@/components/prInbox/PrInboxCard.vue'
import MyPrList from '@/components/prInbox/MyPrList.vue'
import PrInboxAccountErrors from '@/components/prInbox/PrInboxAccountErrors.vue'
import PrInboxSectionHeader from '@/components/prInbox/PrInboxSectionHeader.vue'
import PrInboxFiltersPopover, { type PrFilterDimension } from '@/components/prInbox/PrInboxFiltersPopover.vue'
import PrInboxDisplayPopover from '@/components/prInbox/PrInboxDisplayPopover.vue'
import PrInboxSearchBar from '@/components/prInbox/PrInboxSearchBar.vue'
import PrInboxHideBotsToggle from '@/components/prInbox/PrInboxHideBotsToggle.vue'
import PrInboxBotAccountsModal from '@/components/prInbox/PrInboxBotAccountsModal.vue'
import PrInboxRereviewPromptModal from '@/components/prInbox/PrInboxRereviewPromptModal.vue'
import DetachButton from '@/components/app/DetachButton.vue'
import MergeBackButton from '@/components/app/MergeBackButton.vue'
import {
  groupPrInbox,
  isGroupCollapsedByDefault,
  type PrGroup,
} from '@/lib/prInboxGrouping'
import { splitReviewedElsewhere } from '@/lib/prInboxStats'
import { withoutHiddenPrs } from '@/lib/prInboxHidden'
import {
  ambiguousRepoNames,
  applyFilters,
  buildFilterOptions,
  bulkReviewCandidates,
  canStartReview,
  effectiveAccountCount,
  effectiveFilters,
  makeAccountTone,
  hasActiveFilters,
  makeBotPredicate,
  normalizeLogin,
  reviewStatusOf,
  BULK_REVIEW_CAP,
  UNMAPPED_PROJECT_VALUE,
  type PrFilterOption,
  type PrFilters,
} from '@/lib/prInboxFilters'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import { useFloatingWindow } from '@/composables/useFloatingWindow'
import { useRunStatusEvents } from '@/composables/useRunStatusEvents'
import { usePrInboxRereview } from '@/composables/usePrInboxRereview'
import { usePrInboxSearchShortcut } from '@/composables/usePrInboxSearchShortcut'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import { SCREEN_SELECTION } from '@/lib/selectionScreens'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'
import { PR_INBOX_PATH, PR_INBOX_WINDOW_OPEN_ROUTE, prInboxTarget, type PrInboxWindowOpenRoute } from '@/lib/prInboxWindow'
import { visibleInterval } from '@/lib/visibleInterval'
import { updatedAgo } from '@/lib/prInboxPoll'
import {
  GitPullRequest, RefreshCw, Sparkles, User, Bot, ChevronRight, Folder, BookMarked,
  CircleDashed, EyeOff, KeyRound, ExternalLink, SearchX, X, Pin, PinOff,
} from 'lucide-vue-next'

// Named explicitly (devtools / warnings): an inferred name is a build detail
// that minification can change.
defineOptions({ name: 'PrInboxView' })

const props = withDefaults(defineProps<{
  /** Rendered in its own OS window (PrInboxWindow): no router of the app and
   * no liveRuns stream there, so navigation becomes a request to the main
   * window (App.vue) and run status comes from useRunStatusEvents. */
  standalone?: boolean
}>(), { standalone: false })

const { t } = useI18n()
const router = useRouter()
const store = usePrInboxStore()
const myPrs = useMyPrsStore()
const runsStore = useRunsStore()
const live = useLiveRunsStore()
const conductorStore = useConductorStore()
const appSettings = useAppSettingsStore()
const projectsStore = useProjectsStore()
const githubAccounts = useGithubAccountsStore()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()

// Shared clock for relative times + the stale badge, ticking once a minute so
// a long-open inbox doesn't freeze at "just now". The screen now lives in its
// own window (no <KeepAlive>), so plain mount / unmount bound it.
const now = ref(Date.now())
let stopClock: (() => void) | null = null

onMounted(async () => {
  // The configured account list decides whether cards show the "review as"
  // account chip. This window has its own Pinia, so Settings edits made in the
  // main window only arrive on a re-fetch (see the focus resync below).
  if (githubAccounts.accounts.length === 0) githubAccounts.fetch()
  stopClock = visibleInterval(() => { now.value = Date.now() }, 60_000)
  // The backend's cached round shows at once; opening the inbox still asks
  // GitHub once (both lists, one round), never twice while a round runs.
  await store.startSync()
  if (!store.loading) void store.refresh()
})

// "Updated 3 min ago" next to the title, on the shared clock: the round of the
// tab shown (each list keeps its own `fetched_at`).
const updatedLabel = computed(() => {
  const at = store.tab === 'mine' ? myPrs.lastRefreshedAt : store.lastRefreshedAt
  if (!at) return null
  const ago = updatedAgo(at, now.value)
  return t('prInbox.updatedAgo', { time: t(ago.key, ago.params) })
})
onBeforeUnmount(() => {
  stopClock?.()
  stopClock = null
})

// "To review" keeps its search, filters and bulk actions; "My PRs" has none;
// "All" shows both lists, without search or filters.
const tabOptions = computed(() => [
  { value: 'all' as const, label: t('prInbox.tabs.all') },
  { value: 'review' as const, label: t('prInbox.tabs.review') },
  { value: 'mine' as const, label: t('prInbox.tabs.mine') },
])
const headerCount = computed(() => {
  if (store.tab === 'mine') return myPrs.items.length > 0 ? myPrs.items.length : null
  if (store.tab === 'all') {
    const sum = grouped.value.visibleCount + myPrs.items.length
    return sum > 0 ? sum : null
  }
  if (store.loading || store.items.length === 0) return null
  return grouped.value.visibleCount > 0 ? grouped.value.visibleCount : null
})

// Standalone window: a light status feed (run:activated / run:done:<id>) for
// the PRs' linked review runs, instead of the main window's liveRuns.
const windowRuns = props.standalone
  ? useRunStatusEvents(() => store.items
    .filter(i => i.existing_run_id)
    .map(i => ({ id: i.existing_run_id!, status: i.existing_run_status })))
  : null

// Effective status for a PR's linked review run: a live streaming status (the
// liveRuns store, or the window's status feed) wins over the DB snapshot taken
// at refresh time.
function runStatus(item: PrInboxItem): string | null {
  if (!item.existing_run_id) return null
  const liveStatus = windowRuns
    ? windowRuns.status(item.existing_run_id)
    : live.get(item.existing_run_id)?.status
  return liveStatus ?? item.existing_run_status
}

// Standalone window: same window-priority behaviour as the other pop-outs
// (on top while focused, or pinned), and resync on focus — the inbox plus the
// GitHub account list (its own Pinia here). Throttled on the last ATTEMPT, not
// the last success: a refresh is a GitHub search per account, and a failing
// one must not re-fire on every focus.
const floating = props.standalone ? useFloatingWindow() : null
const FOCUS_REFRESH_MS = 60_000
let unlistenFocus: (() => void) | null = null
if (props.standalone) {
  onMounted(async () => {
    try {
      unlistenFocus = await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (!focused || store.loading || bulk.value !== null) return
        if (Date.now() - store.lastAttemptAt <= FOCUS_REFRESH_MS) return
        void store.refresh()
        void githubAccounts.fetch()
      })
    } catch {
      /* outside the Tauri shell */
    }
  })
  onBeforeUnmount(() => unlistenFocus?.())
}

// --- Filtering + grouping ---------------------------------------------------
// Pure logic lives in lib/prInboxFilters + lib/prInboxGrouping (unit-tested);
// this only wires it to the store and the live run status.

const isBot = computed(() => makeBotPredicate(store.botLogins))
const statusOf = (item: PrInboxItem) => reviewStatusOf(item, runStatus(item))
// Not persisted: a search is a one-off lookup, not a reading preference.
const search = ref('')

// PRs the user hid leave first, so the list, its count, the filter options
// and "Review all" never see them (restored from the Display popover).
const reviewItems = computed(() => withoutHiddenPrs(store.items, store.hiddenPrs))
// PRs already reviewed with another own account leave the list before
// filtering (a summary row below brings them back).
const elsewhere = computed(() => splitReviewedElsewhere(reviewItems.value, store.showReviewedElsewhere))
// Filter options come from what the user can see — hidden bots don't add
// options or inflate counts.
const filterOptions = computed(() => buildFilterOptions(
  store.hideBots ? elsewhere.value.visible.filter(i => !isBot.value(i)) : elsewhere.value.visible,
  statusOf,
))
const activeFilters = computed(() => effectiveFilters(store.filters, filterOptions.value))
// Search and filters apply on "To review" only: on "All" their controls are
// not shown, so they would hide PRs with no visible cause.
const filtering = computed(() => store.tab === 'review' && (hasActiveFilters(activeFilters.value) || search.value.trim() !== ''))
const filtered = computed(() => store.tab === 'review'
  ? applyFilters(elsewhere.value.visible, activeFilters.value, search.value, statusOf)
  : elsewhere.value.visible)
const grouped = computed(() => groupPrInbox(filtered.value, {
  groupBy: store.groupBy,
  hideBots: store.hideBots,
  isBot: isBot.value,
}))

// "All" with nothing in either list falls back to the review list's empty
// state; otherwise each list gets a section title.
const allEmpty = computed(() => store.items.length === 0 && myPrs.loaded && myPrs.items.length === 0
  && !myPrs.error && myPrs.warnings.length === 0)
const showAllSections = computed(() => store.tab === 'all' && !allEmpty.value)

// Card context: bare `repo #num` unless the repo name is ambiguous across
// owners, and the "review as" account chip only when there is a choice.
const ambiguousRepos = computed(() => ambiguousRepoNames(store.items))
const showAccountChip = computed(() => effectiveAccountCount(githubAccounts.accounts, store.items) > 1)
const accountTone = computed(() => makeAccountTone(githubAccounts.accounts))

function setFilter(dimension: PrFilterDimension, values: string[]) {
  store.setFilters({ ...store.filters, [dimension]: values })
}

// Filters picked in the popover wait here until "Search"; the chips and the
// list use the stored (applied) ones.
const searchBar = ref<InstanceType<typeof PrInboxSearchBar> | null>(null)
const draftFilters = ref<PrFilters>({ ...store.filters })
watch(() => store.filters, f => { draftFilters.value = { ...f } })

function draftFilter(dimension: PrFilterDimension, values: string[]) {
  draftFilters.value = { ...draftFilters.value, [dimension]: values }
}

function applySearchAndFilters(text: string) {
  search.value = text
  store.setFilters(draftFilters.value)
}

function clearAllFilters() {
  store.clearFilters()
  draftFilters.value = { ...store.filters }
  search.value = ''
  searchBar.value?.reset()
}

function filterOptionLabel(dimension: PrFilterDimension, o: PrFilterOption): string {
  if (dimension === 'statuses') return t(`prInbox.status.${o.value}`)
  if (dimension === 'projects' && o.value === UNMAPPED_PROJECT_VALUE) return t('prInbox.notInPuppeteerGroup')
  return o.label
}

const FILTER_TITLE_KEYS: Record<PrFilterDimension, string> = {
  projects: 'prInbox.filters.project',
  authors: 'prInbox.filters.author',
  accounts: 'prInbox.filters.account',
  statuses: 'prInbox.filters.status',
}

// Removable chips for every filter value that currently applies.
const activeFilterChips = computed(() => (Object.keys(FILTER_TITLE_KEYS) as PrFilterDimension[]).flatMap(dimension =>
  (activeFilters.value[dimension] as string[]).map(value => {
    const option = filterOptions.value[dimension].find(o => o.value === value)
    return {
      key: `${dimension}:${value}`,
      dimension,
      value,
      title: t(FILTER_TITLE_KEYS[dimension]),
      label: option ? filterOptionLabel(dimension, option) : value,
    }
  }),
))

function removeFilterValue(dimension: PrFilterDimension, value: string) {
  setFilter(dimension, (store.filters[dimension] as string[]).filter(v => v !== value))
}

function isCollapsed(group: PrGroup): boolean {
  return store.collapsedGroups[group.key] ?? isGroupCollapsedByDefault(group)
}

function toggleGroup(group: PrGroup) {
  store.setGroupCollapsed(group.key, !isCollapsed(group))
}

// ⌘F puts the cursor in the search box (no in-page find bar on this screen).
const contentEl = ref<HTMLElement | null>(null)
usePrInboxSearchShortcut(contentEl, () => searchBar.value?.focus() ?? false)

// Selected text in the list gets the shared selection toolbar. It renders
// titles and names as plain text, so Copy MD copies the selection as is.
useSelectionSurface({ el: contentEl, allow: SCREEN_SELECTION.prInbox })

function groupLabel(group: PrGroup): string {
  if (group.kind === 'unmapped') return t('prInbox.notInPuppeteerGroup')
  if (group.kind === 'bots') return t('prInbox.botsGroup')
  return group.label || t('prInbox.unknownGroup')
}

// --- Bots ---------------------------------------------------------------------

const botAccountsOpen = ref(false)

function isCustomBot(login: string): boolean {
  return store.botLogins.includes(normalizeLogin(login))
}

// Card menu (⋯ button / right-click). Teleported ContextMenu, since the card's
// overflow-hidden would clip an anchored dropdown.
const menu = ref<{ open: boolean; x: number; y: number; item: PrInboxItem | null }>({
  open: false, x: 0, y: 0, item: null,
})

function openMenu(item: PrInboxItem, x: number, y: number) {
  menu.value = { open: true, x, y, item }
}

function closeMenu() {
  menu.value = { ...menu.value, open: false }
}

function openPr(item: PrInboxItem) {
  openUrl(item.html_url).catch(() => { /* opener unavailable */ })
}

// --- Review actions -------------------------------------------------------

// Open the review session already linked to this PR.
// From the standalone window this asks the main window to show the run — its
// session pop-out if it has one, else the main window (WINDOW_OPEN_RUN, the
// Slack / Notes windows' mechanism, handled in App.vue).
function openRun(item: PrInboxItem) {
  if (!item.project_id || !item.existing_run_id) return
  if (props.standalone) {
    emitEvent(WINDOW_OPEN_RUN, {
      projectId: item.project_id,
      runId: item.existing_run_id,
    } satisfies WindowOpenRun).catch(() => {})
    return
  }
  router.push(`/projects/${item.project_id}/run/${item.existing_run_id}`)
}

// "Re-review" (new commits since the review): continue the same session.
const { rereview } = usePrInboxRereview(runStatus, (id) => {
  if (windowRuns) windowRuns.noteRunning(id)
  else live.setStatus(id, 'running')
})
const rereviewPromptOpen = ref(false)

// "Add to puppeteer": the project screen lives in the main window.
function openProjects() {
  if (props.standalone) {
    emitEvent(PR_INBOX_WINDOW_OPEN_ROUTE, { path: '/projects' } satisfies PrInboxWindowOpenRoute).catch(() => {})
    return
  }
  router.push('/projects')
}

// Create + launch a review run for a mapped PR with no linked run. Throws on
// failure; returns false when there was nothing to start (unmapped, already
// linked, or already being started).
async function startReview(item: PrInboxItem): Promise<boolean> {
  if (!item.mapped || !item.project_id || !item.repo_id || item.existing_run_id) return false
  const key = prKey(item)
  if (store.reviewingKeys.has(key)) return false
  store.setReviewing(key, true)
  try {
    // Allow reviewing a PR even when no linked issue can be resolved — the PR
    // inbox should run the review regardless of issue linkage.
    // Title the session with the PR's author and original title so inbox reviews
    // are told apart at a glance.
    const title = [`PR #${item.number}`, item.author_login && `@${item.author_login}`, item.title?.trim()]
      .filter(Boolean)
      .join(' · ')
    const run = await runsStore.fetchPr(
      item.project_id,
      item.repo_id,
      item.number,
      undefined,
      true,
      title,
      // Review as the account that was asked to review, not the project default.
      item.account_id,
    )
    // Link before starting: if the start fails, the next click opens this run
    // instead of creating a second one.
    store.linkRun(key, run.id, 'fetched')
    // Every session is a conductor: launch it like RunView's Issue/PR Run button
    // — empty goal (default review prompt, labelled "PR #N"), default worker cap,
    // and the effective permission mode (this screen has no per-run pick): the
    // project's default, else the global one (UX-19).
    // This window may not have loaded the projects yet.
    if (!projectsStore.projects.some((p) => p.id === item.project_id)) await projectsStore.fetchProjects().catch(() => {})
    const project = projectsStore.projects.find((p) => p.id === item.project_id)
    await conductorStore.start(run.id, '', {
      permissionModeOverride: composerDefaults({
        settings: appSettings.settings,
        project: project?.session_defaults,
      }).permissionMode,
    })
    // The run streams in the background (liveRuns / ActiveRunsDock) — stay on this screen.
    store.linkRun(key, run.id, 'running')
    return true
  } finally {
    store.setReviewing(key, false)
  }
}

// Start a review, or resume the linked one. A PR that already has a review run
// (in DB or just created) never spawns a second session — we navigate to it.
async function handleReview(item: PrInboxItem) {
  if (item.existing_run_id) { openRun(item); return }
  try {
    if (await startReview(item)) {
      // Stay on this screen (no focus jump — the window is for multitasking):
      // the button turns into "Reviewing" / "View review", which opens it.
      toast.success(t('prInbox.reviewing', { repo: item.repo, number: item.number }))
    }
  } catch (e) {
    toastError(e, { summary: t('prInbox.reviewFailed') })
  }
}

// "AI review all" on a group header: confirm, then start the group's eligible
// PRs one at a time (sequential keeps the conductor + GitHub load sane), capped
// per click. One failure is reported and skipped, never stops the batch.
// Only PR keys are snapshotted: each item is re-resolved from the store right
// before it starts, so a refresh (which replaces store.items) can't feed a
// stale `existing_run_id = null` object back in and spawn a duplicate run.
// Refresh is also disabled while a batch runs.
const bulk = ref<{ groupKey: string; done: number; total: number } | null>(null)

function bulkCandidates(group: PrGroup) {
  return bulkReviewCandidates(group.items, item => store.reviewingKeys.has(prKey(item)))
}

async function reviewAll(group: PrGroup) {
  if (bulk.value) return
  const { items, total } = bulkCandidates(group)
  if (items.length === 0) return
  const keys = items.map(prKey)
  let message = t('prInbox.bulk.confirmBody', { count: items.length, group: groupLabel(group) }, items.length)
  if (total > items.length) message += `\n${t('prInbox.bulk.capped', { cap: BULK_REVIEW_CAP, total })}`
  const ok = await confirm({
    title: t('prInbox.bulk.confirmTitle'),
    message,
    confirmLabel: t('prInbox.bulk.confirmAction', items.length),
    cancelLabel: t('common.cancel'),
    variant: 'primary',
  })
  if (!ok) return
  const progress = { groupKey: group.key, done: 0, total: keys.length }
  bulk.value = { ...progress }
  let started = 0
  let failed = 0
  try {
    for (const key of keys) {
      const item = store.items.find(i => prKey(i) === key)
      // Gone, already linked to a run, or being started elsewhere → skip.
      if (canStartReview(item, store.reviewingKeys.has(key))) {
        try {
          if (await startReview(item)) started += 1
        } catch (e) {
          failed += 1
          toast.error(t('prInbox.bulk.itemFailed', { repo: item.repo, number: item.number, error: backendErrorText(e, t) }))
        }
      }
      progress.done += 1
      bulk.value = { ...progress }
    }
  } finally {
    bulk.value = null
  }
  if (started > 0) toast.success(t('prInbox.bulk.started', { count: started }, started))
  if (failed > 0 && started === 0) toast.error(t('prInbox.bulk.allFailed', { count: failed }, failed))
}
</script>

<template>
  <div class="flex flex-col h-full">
    <!-- Page header -->
    <PageHeader
      :title="t('prInbox.title')"
      :count="headerCount"
    >
      <template v-if="updatedLabel" #meta>
        <span class="truncate text-xs text-muted-foreground">{{ updatedLabel }}</span>
      </template>
      <template #actions>
        <!-- Standalone window: pin on top (same control as the Slack window) -->
        <Button
          v-if="floating"
          :variant="floating.pinned.value ? 'primary' : 'outline'"
          size="icon"
          :aria-pressed="floating.pinned.value"
          :title="floating.pinned.value ? t('item.unpin') : t('item.pin')"
          :aria-label="floating.pinned.value ? t('item.unpin') : t('item.pin')"
          @click="floating.togglePin()"
        >
          <component :is="floating.pinned.value ? Pin : PinOff" class="h-3.5 w-3.5" />
        </Button>
        <Button variant="outline" size="icon" :disabled="store.loading || bulk !== null" :title="t('common.refresh')" :aria-label="t('common.refresh')" @click="store.refresh()">
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': store.loading }" />
        </Button>
        <MergeBackButton v-if="standalone" screen="pr-inbox" :path="PR_INBOX_PATH" />
        <DetachButton v-else :target="prInboxTarget" />
      </template>
    </PageHeader>

    <div class="shrink-0 px-6 pt-3">
      <SegmentedControl
        :model-value="store.tab"
        :options="tabOptions"
        :stretch="false"
        radio
        :aria-label="t('prInbox.title')"
        @update:model-value="store.setTab"
      />
    </div>

    <!-- Search row: the text and the filters apply on "Search" / Enter, not
         while typing. Filters / Display popovers sit in its trailing slot. -->
    <PrInboxSearchBar
      v-if="store.tab === 'review' && store.items.length > 0"
      ref="searchBar"
      :applied="search"
      @apply="applySearchAndFilters"
      @clear="search = ''"
    >
      <template #trailing>
        <PrInboxHideBotsToggle />
        <PrInboxFiltersPopover
          :options="filterOptions"
          :model-value="draftFilters"
          :active-count="activeFilterChips.length"
          :can-clear="filtering || hasActiveFilters(draftFilters)"
          :option-label="filterOptionLabel"
          @update="draftFilter"
          @search="searchBar?.submit()"
          @clear="clearAllFilters"
        />
        <PrInboxDisplayPopover @manage-bots="botAccountsOpen = true" @edit-rereview-prompt="rereviewPromptOpen = true" />
      </template>
    </PrInboxSearchBar>

    <!-- Active filters: one removable chip per applied value. -->
    <div
      v-if="store.tab === 'review' && activeFilterChips.length > 0"
      class="flex flex-wrap items-center gap-1.5 px-6 py-2 border-b border-border/60 shrink-0"
    >
      <span
        v-for="chip in activeFilterChips"
        :key="chip.key"
        class="inline-flex max-w-full items-center gap-1 rounded-md bg-muted py-1 pl-2 pr-1 text-2xs text-foreground"
      >
        <span class="shrink-0 text-muted-foreground">{{ chip.title }}:</span>
        <span class="min-w-0 truncate max-w-40" :title="chip.label">{{ chip.label }}</span>
        <button
          type="button"
          class="shrink-0 rounded p-0.5 cursor-pointer text-muted-foreground hover:bg-accent hover:text-foreground transition-colors"
          :title="t('prInbox.filters.remove', { filter: `${chip.title}: ${chip.label}` })"
          :aria-label="t('prInbox.filters.remove', { filter: `${chip.title}: ${chip.label}` })"
          @click="removeFilterValue(chip.dimension, chip.value)"
        >
          <X class="h-3 w-3" />
        </button>
      </span>
      <button
        type="button"
        class="ml-1 text-2xs font-medium text-primary hover:underline cursor-pointer"
        @click="clearAllFilters"
      >
        {{ t('prInbox.filters.clearAll') }}
      </button>
    </div>

    <!-- Content -->
    <div ref="contentEl" class="flex-1 overflow-auto p-6">
      <PrInboxSectionHeader
        v-if="showAllSections"
        :title="t('prInbox.tabs.review')"
        :count="grouped.visibleCount"
        @open="store.setTab('review')"
      >
        <PrInboxHideBotsToggle v-if="store.items.length > 0" />
      </PrInboxSectionHeader>
      <!-- "To review" and "All": "My PRs" shows its own (MyPrList). -->
      <template v-if="store.tab !== 'mine'">
        <!-- Partial-failure warning: some accounts failed to load (rate limit,
             network, bad PAT). Shown above the list so a missing PR reads as
             "some accounts failed, try refresh" rather than "no PRs". -->
        <Banner v-if="store.warnings.length > 0" tone="warning" class="mb-4">
          <p class="font-medium text-warning">{{ t('prInbox.partialFailTitle', store.warnings.length) }}</p>
          <PrInboxAccountErrors :errors="store.warnings" />
          <template #actions>
            <Button
              variant="ghost"
              size="icon-xs"
              :disabled="store.loading || bulk !== null"
              :title="t('common.refresh')"
              :aria-label="t('common.refresh')"
              @click="store.refresh()"
            >
              <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': store.loading }" />
            </Button>
          </template>
        </Banner>

        <!-- Error: its own row, so a failed refresh keeps the PRs already listed. -->
        <Banner v-if="store.error" tone="destructive" class="mb-4">
          {{ store.error }}
          <template #actions>
            <Button variant="outline" size="xs" :disabled="store.loading || bulk !== null" @click="store.refresh()">{{ t('common.retry') }}</Button>
          </template>
        </Banner>
      </template>

      <!-- "My PRs" tab: its own banners, skeleton and empty state. -->
      <MyPrList v-if="store.tab === 'mine'" :now="now" />

      <!-- Loading skeleton — mirrors the PR card layout so the wait reads as
           "content incoming". Rows cascade in with a small stagger. -->
      <div v-else-if="store.loading && store.items.length === 0" class="flex flex-col gap-3">
        <div
          v-for="(w, i) in [72, 54, 80, 60, 66]" :key="i"
          class="animate-fade-rise flex items-center gap-4 rounded-lg border border-border/60 bg-card p-4"
          :style="{ animationDelay: `${i * 70}ms` }"
        >
          <Skeleton class="h-9 w-9 shrink-0 rounded-lg" />
          <div class="min-w-0 flex-1 space-y-2.5">
            <Skeleton class="h-3.5 rounded" :style="{ width: `${w}%` }" />
            <div class="flex items-center gap-2">
              <Skeleton class="h-2.5 w-28 rounded" />
              <Skeleton class="h-2.5 w-16 rounded" />
              <Skeleton class="h-2.5 w-20 rounded" />
            </div>
          </div>
          <Skeleton class="h-7 w-24 shrink-0 rounded-md" />
        </div>
      </div>

      <!-- "All": an empty review section is one line, My PRs follow below. -->
      <p
        v-else-if="store.tab === 'all' && store.items.length === 0 && !store.error && !allEmpty"
        class="text-xs text-muted-foreground"
      >
        {{ t('prInbox.all.reviewEmpty') }}
      </p>

      <!-- Empty state (not when loading failed: the banner above says why) -->
      <EmptyState
        v-else-if="store.items.length === 0 && !store.error"
        fill
        :icon="GitPullRequest"
        :title="t('prInbox.emptyTitle')"
        :hint="t('prInbox.emptyBody')"
      >
        <Button @click="store.refresh()">
          <RefreshCw class="h-3.5 w-3.5" />
          {{ t('common.refresh') }}
        </Button>
      </EmptyState>

      <!-- PR list, grouped per the toolbar. `none` mode is one headerless
           group. When every PR is hidden (bot, or reviewed with another
           account) there are no groups, only the notice rows below — not
           the "no PRs" empty state. -->
      <!-- `@container/list`: group headers and PrInboxCard size themselves
           against the list width (36rem / 44rem / 52rem steps). -->
      <div v-else-if="store.items.length > 0" class="@container/list flex flex-col gap-5">
        <!-- Filters / search matched nothing (hidden bots aside). Clears the
             search too, hence its own label (the chip row's "Clear filters"
             leaves the search alone). -->
        <div
          v-if="grouped.groups.length === 0 && filtering"
          class="flex items-center gap-2 rounded-lg border border-dashed border-border/60 px-3 py-3 text-xs text-muted-foreground"
        >
          <SearchX class="h-4 w-4 shrink-0" />
          <span>{{ t('prInbox.filters.noMatch') }}</span>
        </div>
        <!-- Every PR is a hidden bot: say so rather than leave the list blank. -->
        <div
          v-else-if="grouped.groups.length === 0 && !filtering && elsewhere.hiddenCount === 0"
          class="flex items-center gap-2 rounded-lg border border-dashed border-border/60 px-3 py-3 text-xs text-muted-foreground"
        >
          <span>{{ t('prInbox.nothingShown') }}</span>
        </div>

        <section v-for="group in grouped.groups" :key="group.key" class="flex flex-col gap-2">
          <!-- Header: the name truncates first (counts stay); "N unreviewed"
               drops below 36rem, "AI review all" goes icon-only below 44rem,
               "Mark as bot" takes no space until hover / keyboard focus. -->
          <div v-if="group.kind !== 'all'" class="group/header flex min-h-8 items-center gap-2 min-w-0">
            <button
              type="button"
              class="-ml-1.5 flex min-h-8 min-w-0 flex-1 items-center gap-2 rounded-sm px-1.5 text-left cursor-pointer hover:bg-accent"
              :aria-expanded="!isCollapsed(group)"
              @click="toggleGroup(group)"
            >
              <ChevronRight
                class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
                :class="{ 'rotate-90': !isCollapsed(group) }"
              />
              <img
                v-if="group.avatarUrl"
                :src="group.avatarUrl"
                alt=""
                class="h-4 w-4 shrink-0 rounded-full bg-muted"
              />
              <Bot v-else-if="group.kind === 'bots'" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <CircleDashed v-else-if="group.kind === 'unmapped'" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <Folder v-else-if="store.groupBy === 'project'" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <BookMarked v-else-if="store.groupBy === 'repo'" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <KeyRound v-else-if="store.groupBy === 'reviewer_account'" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <User v-else class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <span
                class="min-w-0 text-md font-semibold truncate group-hover/header:text-primary transition-colors"
                :class="{ 'font-mono': store.groupBy === 'repo' && group.kind === 'normal' }"
              >
                {{ groupLabel(group) }}
              </span>
              <span class="flex h-4 min-w-4 shrink-0 items-center justify-center rounded-full bg-muted px-1.5 text-2xs font-medium text-muted-foreground">
                {{ group.items.length }}
              </span>
              <span v-if="group.unreviewedCount > 0" class="hidden @[36rem]/list:inline shrink-0 text-2xs text-warning">
                {{ t('prInbox.unreviewed', group.unreviewedCount) }}
              </span>
            </button>

            <div class="flex items-center gap-1 shrink-0">
              <!-- Author group: treat this login as a bot from now on. Space is
                   reserved (visibility, not display) so the group name doesn't
                   shift on hover; revealed on hover or when the header holds
                   keyboard focus. The card ⋯ menu offers the same action. -->
              <Button
                v-if="store.groupBy === 'author' && group.kind === 'normal' && group.label"
                variant="ghost"
                size="icon-sm"
                class="invisible group-hover/header:visible group-focus-within/header:visible"
                :title="t('prInbox.markAsBot')"
                :aria-label="t('prInbox.markAsBot')"
                @click="store.addBotLogin(group.label)"
              >
                <Bot class="h-3.5 w-3.5" />
              </Button>
              <!-- Bots group: hide them all. Same reveal as above, plus touch
                   screens, where hover never fires (AF-43). -->
              <Button
                v-if="group.kind === 'bots'"
                variant="ghost"
                size="icon-sm"
                class="invisible group-hover/header:visible group-focus-within/header:visible pointer-coarse:visible"
                :title="t('prInbox.hideBots')"
                :aria-label="t('prInbox.hideBots')"
                @click="store.setHideBots(true)"
              >
                <EyeOff class="h-3.5 w-3.5" />
              </Button>
              <!-- Bulk review: eligible = mapped, no linked run, not starting -->
              <Button
                v-if="bulk?.groupKey === group.key"
                variant="outline"
                size="xs"
                disabled
                :title="t('prInbox.bulk.progress', { done: bulk.done, total: bulk.total })"
              >
                <RefreshCw class="h-3 w-3 animate-spin" />
                <span class="hidden @[44rem]/list:inline">{{ t('prInbox.bulk.progress', { done: bulk.done, total: bulk.total }) }}</span>
                <span class="tabular-nums @[44rem]/list:hidden">{{ bulk.done }}/{{ bulk.total }}</span>
              </Button>
              <Button
                v-else-if="bulkCandidates(group).total > 0"
                variant="outline"
                size="xs"
                :disabled="bulk !== null"
                :title="t('prInbox.bulk.action', { count: Math.min(bulkCandidates(group).total, BULK_REVIEW_CAP) })"
                :aria-label="t('prInbox.bulk.action', { count: Math.min(bulkCandidates(group).total, BULK_REVIEW_CAP) })"
                @click="reviewAll(group)"
              >
                <Sparkles class="h-3 w-3" />
                <span class="hidden @[44rem]/list:inline">
                  {{ t('prInbox.bulk.action', { count: Math.min(bulkCandidates(group).total, BULK_REVIEW_CAP) }) }}
                </span>
              </Button>
            </div>
          </div>

          <div
            v-if="group.kind === 'all' || !isCollapsed(group)"
            class="flex flex-col"
            :class="store.density === 'compact' ? 'gap-1.5' : group.kind === 'all' ? 'gap-3' : 'gap-2'"
          >
            <!-- Keyed per group: in reviewer-account mode one PR can sit in
                 two groups, but never twice in the same one. -->
            <PrInboxCard
              v-for="(item, i) in group.items"
              :key="`${group.key}:${prKey(item)}`"
              :item="item"
              :density="store.density"
              :group-by="group.kind === 'normal' ? store.groupBy : 'none'"
              :show-owner="ambiguousRepos.has(item.repo.toLowerCase())"
              :show-account="showAccountChip"
              :account-tone="accountTone"
              :grouped="group.kind !== 'all'"
              :is-bot="isBot(item)"
              :run-status="runStatus(item)"
              :reviewing="store.reviewingKeys.has(prKey(item))"
              :now="now"
              :index="i"
              @review="handleReview"
              @open-run="openRun"
              @rereview="rereview"
              @add-to-puppeteer="openProjects"
              @menu="openMenu"
            />
          </div>
        </section>

        <div
          v-if="elsewhere.hiddenCount > 0"
          class="flex items-center gap-2 rounded-lg border border-dashed border-border/60 px-3 py-2 text-2xs text-muted-foreground"
        >
          <EyeOff class="h-3.5 w-3.5 shrink-0" />
          <span>{{ t('prInbox.reviewedElsewhere.summary', elsewhere.hiddenCount) }}</span>
          <span class="text-muted-foreground/50">·</span>
          <button
            type="button"
            class="font-medium text-primary hover:underline cursor-pointer"
            @click="store.setShowReviewedElsewhere(true)"
          >
            {{ t('prInbox.reviewedElsewhere.show') }}
          </button>
        </div>
      </div>

      <!-- "All": My PRs below the review list. -->
      <template v-if="showAllSections">
        <PrInboxSectionHeader
          class="mt-6"
          :title="t('prInbox.tabs.mine')"
          :count="myPrs.items.length"
          @open="store.setTab('mine')"
        />
        <MyPrList embedded :now="now" />
      </template>
    </div>

    <!-- Card menu (⋯ / right-click) -->
    <ContextMenu :open="menu.open" :x="menu.x" :y="menu.y" @close="closeMenu">
      <template v-if="menu.item">
        <DropdownItem @click="openPr(menu.item)">
          <ExternalLink class="h-3.5 w-3.5" />
          {{ t('prInbox.openOnGitHub') }}
        </DropdownItem>
        <DropdownItem @click="store.hidePr(menu.item)">
          <EyeOff class="h-3.5 w-3.5" />
          {{ t('prInbox.hidePr') }}
        </DropdownItem>
        <DropdownSeparator />
        <DropdownItem v-if="isCustomBot(menu.item.author_login)" @click="store.removeBotLogin(menu.item.author_login)">
          <User class="h-3.5 w-3.5" />
          {{ t('prInbox.unmarkBot', { login: menu.item.author_login }) }}
        </DropdownItem>
        <DropdownItem v-else-if="!menu.item.author_is_bot" @click="store.addBotLogin(menu.item.author_login)">
          <Bot class="h-3.5 w-3.5" />
          {{ t('prInbox.markLoginAsBot', { login: menu.item.author_login }) }}
        </DropdownItem>
        <DropdownItem v-else disabled>
          <Bot class="h-3.5 w-3.5" />
          {{ t('prInbox.detectedBot') }}
        </DropdownItem>
      </template>
    </ContextMenu>

    <PrInboxBotAccountsModal :open="botAccountsOpen" @close="botAccountsOpen = false" />
    <PrInboxRereviewPromptModal :open="rereviewPromptOpen" @close="rereviewPromptOpen = false" />
  </div>
</template>
