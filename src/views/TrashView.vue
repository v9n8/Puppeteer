<script setup lang="ts">
// Trash: everything deleted in the app, one tab per data kind. Sessions and
// projects come from `list_trash` (TrashSessionsTab), the other kinds from
// `list_trash_items` (TrashItemList); each source loads and fails on its own.
// The search box and the sort apply to the open tab; the counts follow the search.
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Trash2, RefreshCw } from 'lucide-vue-next'
import { Banner, Button, EmptyState, InfoTip, PageHeader, Skeleton } from '@/components/ui'
import TrashItemList from '@/components/trash/TrashItemList.vue'
import TrashKindTabs from '@/components/trash/TrashKindTabs.vue'
import TrashSessionsTab from '@/components/trash/TrashSessionsTab.vue'
import TrashToolbar from '@/components/trash/TrashToolbar.vue'
import { useTrashActions } from '@/components/trash/useTrashActions'
import { backendErrorText } from '@/lib/backendError'
import { invoke } from '@/lib/tauri'
import {
  CMD_LIST_TRASH,
  EVT_TRASH_CHANGED,
  filterTrash,
  groupTrash,
  parseTrashSort,
  type TrashListing,
  type TrashRun,
  type TrashSort,
} from '@/lib/trash'
import { TRASH_COMMANDS, TRASH_KIND_LABEL_KEY, type TrashItem, type TrashKind } from '@/lib/trashKinds'
import {
  filterTrashItems,
  itemsOfTab,
  nonEmptyTabs,
  parseTrashTab,
  purgeTargets,
  purgeTrash,
  sessionsTabCount,
  sortTrashItems,
  tabCounts,
  tabsTotal,
  type TrashTab,
} from '@/lib/trashTabs'
import { useDebouncedSearch } from '@/composables/useDebouncedSearch'
import { useConfirm } from '@/composables/useConfirm'

defineOptions({ name: 'TrashView' })

const { t, te } = useI18n()
const { confirm } = useConfirm()

const listing = shallowRef<TrashListing>({ projects: [], runs: [] })
const items = shallowRef<TrashItem[]>([])
const sessionsLoading = ref(false)
const itemsLoading = ref(false)
const sessionsError = ref<string | null>(null)
const itemsError = ref<string | null>(null)
const loading = computed(() => sessionsLoading.value || itemsLoading.value)

// The sort choice and the open tab are per-viewer conveniences, kept in this browser only.
const SORT_KEY = 'puppeteer.trashSort'
const TAB_KEY = 'puppeteer.trashTab'
function stored(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}
function store(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    /* storage unavailable: the choice lasts for this view only */
  }
}
const sort = ref<TrashSort>(parseTrashSort(stored(SORT_KEY)))
function setSort(value: TrashSort) {
  sort.value = value
  store(SORT_KEY, value)
}
const tab = ref<TrashTab>(parseTrashTab(stored(TAB_KEY)))
watch(tab, (value) => store(TAB_KEY, value))

const { typed: query, applied: appliedQuery, flush: applyQuery } = useDebouncedSearch()

// Name search filters 1 s after the last key (Enter: at once).
const searching = computed(() => appliedQuery.value.trim() !== '')
const groups = computed(() => groupTrash(listing.value, sort.value))
const entries = computed(() => filterTrash(groups.value, appliedQuery.value, runLabel))
const foundItems = computed(() => filterTrashItems(sortTrashItems(items.value, sort.value), appliedQuery.value, kindLabel))

const totals = computed(() => tabCounts({
  sessions: sessionsError.value ? null : sessionsTabCount(groups.value, [], false),
  items: itemsError.value ? null : items.value,
}))
const shownCounts = computed(() => searching.value
  ? tabCounts({
      sessions: sessionsError.value ? null : sessionsTabCount(groups.value, entries.value, true),
      items: itemsError.value ? null : foundItems.value,
    })
  : totals.value)
const total = computed(() => tabsTotal(totals.value))
const wholeEmpty = computed(() => !loading.value && !sessionsError.value && !itemsError.value && total.value === 0)

const isSessions = computed(() => tab.value === 'sessions')
const tabError = computed(() => (isSessions.value ? sessionsError.value : itemsError.value))
const tabLoading = computed(() => (isSessions.value ? sessionsLoading.value : itemsLoading.value))
const tabTotal = computed(() => totals.value[tab.value] ?? 0)

async function loadSessions() {
  sessionsLoading.value = true
  try {
    listing.value = await invoke<TrashListing>(CMD_LIST_TRASH)
    sessionsError.value = null
  } catch (e) {
    sessionsError.value = backendErrorText(e, t)
  } finally {
    sessionsLoading.value = false
  }
}
async function loadItems() {
  itemsLoading.value = true
  try {
    items.value = await invoke<TrashItem[]>(TRASH_COMMANDS.list)
    itemsError.value = null
  } catch (e) {
    itemsError.value = backendErrorText(e, t)
  } finally {
    itemsLoading.value = false
  }
}
async function load() {
  await Promise.all([loadSessions(), loadItems()])
}
function retryTab() {
  void (isSessions.value ? loadSessions() : loadItems())
}

const actions = useTrashActions(load)
const { busy, act, purgeSessionGroups, purgeKind, toastPurgeReport } = actions
const purgers = { groups: purgeSessionGroups, kind: purgeKind }
/** The loaded lists; a source that failed to load is `null`, so a purge leaves it alone. */
function loadedSources() {
  return { groups: sessionsError.value ? null : groups.value, items: itemsError.value ? null : items.value }
}

let unlisten: UnlistenFn | null = null
let disposed = false
onMounted(async () => {
  void load()
  try {
    const un = await listen(EVT_TRASH_CHANGED, () => void load())
    if (disposed) un()
    else unlisten = un
  } catch {
    // Outside the Tauri shell (browser dev): no live refresh.
  }
})
onBeforeUnmount(() => {
  disposed = true
  unlisten?.()
})

function runLabel(run: TrashRun): string {
  if (run.title?.trim()) return run.title.trim()
  if (run.run_type === 'session') return t('run.labelSession')
  return `${run.run_type === 'analyze_issue' ? t('run.labelIssue') : t('run.labelPr')} #${run.ref_number}`
}

/** A kind's name in the UI language; a kind this build does not know shows as it came. */
function kindLabel(kind: string): string {
  const key = TRASH_KIND_LABEL_KEY[kind as TrashKind]
  return key && te(key) ? t(key) : kind
}

/** Purges the whole open tab, not only what the search shows. */
function purgeTab() {
  void act(async () => {
    const which = tab.value
    // Taken before the confirm: a reload while it is open must not widen what goes.
    const targets = purgeTargets(which, loadedSources())
    const count = targets.counts[which] ?? 0
    const message = t('trash.confirm.purgeTabMessage', { tab: t(`trash.tab.${which}`), count }, count)
    if (!(await confirm({
      title: t('trash.confirm.purgeTitle'),
      message: searching.value ? `${message} ${t('trash.confirm.purgeTabWholeNote')}` : message,
      confirmLabel: t('trash.purge'),
    }))) return
    toastPurgeReport(await purgeTrash(targets, purgers), t('trash.toast.purged'))
  })
}

/** Purges every tab whose list loaded; a tab that failed to load is named in the confirm and the toast. */
function emptyTrash() {
  void act(async () => {
    const targets = purgeTargets('all', loadedSources())
    const tabNames = (tabs: TrashTab[]) => tabs.map((k) => t(`trash.tab.${k}`)).join(', ')
    const list = nonEmptyTabs(targets.counts).map((k) => `${t(`trash.tab.${k}`)}: ${targets.counts[k]}`).join(', ')
    const message = t('trash.confirm.emptyAllMessage', { list })
    if (!(await confirm({
      title: t('trash.emptyTrash'),
      message: targets.skipped.length ? `${message} ${t('trash.confirm.emptySkipNote', { tabs: tabNames(targets.skipped) })}` : message,
      confirmLabel: t('trash.emptyTrash'),
    }))) return
    toastPurgeReport(await purgeTrash(targets, purgers), t('trash.toast.emptied'), targets.skipped)
  })
}
</script>

<template>
  <div class="flex flex-col h-full">
    <PageHeader :title="t('trash.title')" :count="total || null" :count-title="t('trash.itemCount', { count: total }, total)">
      <template #meta><InfoTip :text="t('trash.hint')" /></template>
      <template #actions>
        <Button variant="ghost" size="icon-xs" :disabled="loading" :title="t('trash.refresh')" :aria-label="t('trash.refresh')" @click="load">
          <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
        </Button>
        <Button variant="destructive-solid" size="xs" :disabled="busy || total === 0" @click="emptyTrash">
          <Trash2 class="h-3.5 w-3.5" />
          {{ t('trash.emptyTrash') }}
        </Button>
      </template>
    </PageHeader>

    <div v-if="wholeEmpty" class="flex-1 overflow-auto p-6">
      <EmptyState fill :icon="Trash2" :title="t('trash.empty.title')" :hint="t('trash.empty.hint')" />
    </div>

    <template v-else>
      <TrashKindTabs v-model="tab" :counts="shownCounts" />
      <TrashToolbar
        v-model:query="query"
        :placeholder="isSessions ? t('trash.search.placeholder') : t('trash.search.placeholderItems')"
        :sort="sort"
        @update:sort="setSort"
        @submit="applyQuery"
      />

      <div :id="`trash-panel-${tab}`" role="tabpanel" :aria-labelledby="`trash-tab-${tab}`" class="flex-1 overflow-auto p-6">
        <div class="max-w-4xl space-y-4">
          <Banner v-if="tabError" tone="destructive">
            {{ tabError }}
            <template #actions>
              <Button variant="outline" size="xs" :disabled="tabLoading" @click="retryTab">{{ t('common.retry') }}</Button>
            </template>
          </Banner>
          <div v-else-if="tabLoading && tabTotal === 0" class="space-y-2" aria-busy="true">
            <Skeleton v-for="n in 3" :key="n" class="h-14 w-full" />
          </div>
          <template v-else>
            <div v-if="tabTotal > 0" class="flex justify-end">
              <Button variant="destructive-ghost" size="xs" :disabled="busy" @click="purgeTab">
                <Trash2 class="h-3 w-3" />
                {{ t('trash.purgeTab') }}
              </Button>
            </div>
            <TrashSessionsTab
              v-if="tab === 'sessions'"
              :groups="groups"
              :entries="entries"
              :query="appliedQuery"
              :label-of="runLabel"
              :actions="actions"
            />
            <TrashItemList
              v-else
              :tab="tab"
              :items="itemsOfTab(foundItems, tab)"
              :query="appliedQuery"
              :kind-label="kindLabel"
              :actions="actions"
            />
          </template>
        </div>
      </div>
    </template>
  </div>
</template>
