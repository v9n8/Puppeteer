<script setup lang="ts">
// Stats › Sessions: every Session in History one by one, with what purging it
// would remove, filtered, sorted and paged by the backend. Pick rows (or every
// match of the filter) and move them to the Trash; the backend checks the keep
// rule again when they go, so a Session pinned or started meanwhile stays.
// A project's "Manage sessions…" opens it with `projectId` set, and a new
// `openKey` (lib/statsTab `sessionsOpenKey`) on each request.
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronLeft, ChevronRight, ListX, RefreshCw, Trash2 } from 'lucide-vue-next'
import { AppSelect, Badge, Button, Card, Checkbox, DatePicker, EmptyState, InfoTip, Input, Spinner } from '@/components/ui'
import { errorText } from '@/lib/featureGate'
import { isRemoteMode } from '@/lib/ipc/remote'
import { formatSize } from '@/lib/ipc/nativeCore'
import { formatRunTimestamp } from '@/lib/runDisplay'
import { BUCKET_SECTION_STARTS, TIME_BUCKETS, bucketWindow, keptReasons, type TimeBucket } from '@/lib/storageFilter'
import {
  DEFAULT_SORT, PAGE_SIZE, SORTS, canMove, emptySelection, hasMirrored, isPicked, listKey, pageCount, pageSelectState, selectAll,
  selectableOnPage, selectionCount, sessionFilter, sortOf, toggleRow, togglePage, trashTarget,
  type Selection, type SessionControls, type SessionListFilter, type SessionPage, type SessionRow, type SortId,
} from '@/lib/sessionList'
import { listStorageSessions, trashStorageSessions } from '@/stores/stats'
import { useProjectsStore } from '@/stores/projects'
import { useSessionTabsStore } from '@/stores/sessionTabs'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'

const props = defineProps<{ projectId?: string | null; openKey?: string | null }>()

const { t } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const projectsStore = useProjectsStore()
const sessionTabs = useSessionTabsStore()
const live = useLiveRunsStore()

// Both commands are local-only: a remote desktop gets a notice instead.
const local = !isRemoteMode()

const engine = ref('') // '' = all
const projectId = ref(props.projectId ?? '')
// "All": a project's link must show every Session of the project.
const bucket = ref<TimeBucket>('all')
const customFrom = ref('')
const customTo = ref('')
const runType = ref('')
const search = ref('')
// The search the list asks for, 300 ms after the last key.
const searched = ref('')
const sort = ref<SortId>(DEFAULT_SORT)
const pageNo = ref(1)

const result = ref<SessionPage | null>(null)
// The filter the rows on screen were read with: "all matching" sends it.
const shown = ref<SessionListFilter | null>(null)
const loading = ref(false)
const loadError = ref<string | null>(null)
const acting = ref(false)
const selection = ref<Selection>(emptySelection())
let ticket = 0
let searchTimer: ReturnType<typeof setTimeout> | undefined

const engineOptions = computed(() => [
  { value: '', label: t('stats.engine.all') },
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'Codex' },
])
const projectOptions = computed(() => [
  { value: '', label: t('stats.project.all') },
  ...projectsStore.projects.map((p) => ({ value: p.id, label: p.name })),
])
const typeOptions = computed(() => {
  const types = result.value?.types ?? []
  const all = runType.value && !types.includes(runType.value) ? [...types, runType.value] : types
  return [{ value: '', label: t('stats.sessions.filter.typeAll') }, ...all.map((x) => ({ value: x, label: x }))]
})
const bucketOptions = computed(() => TIME_BUCKETS.map((b) => ({
  value: b, label: t(`storageCleanup.selection.bucket.${b}`), separator: BUCKET_SECTION_STARTS.has(b),
})))
const sortOptions = computed(() => SORTS.map((s) => ({ value: s, label: t(`stats.sessions.sort.${s}`) })))

const controls = computed<SessionControls>(() => ({
  engine: engine.value, projectId: projectId.value, bucket: bucket.value, from: customFrom.value, to: customTo.value,
  runType: runType.value, search: searched.value,
}))
const orderError = computed(() =>
  bucket.value === 'custom' && 'error' in bucketWindow('custom', new Date(), { from: customFrom.value, to: customTo.value }))

const rows = computed(() => result.value?.rows ?? [])
const pages = computed(() => pageCount(result.value?.total ?? 0, PAGE_SIZE))
const pageState = computed(() => pageSelectState(rows.value, selection.value))
const pageHasSelectable = computed(() => selectableOnPage(rows.value).length > 0)
const picked = computed(() => selectionCount(selection.value, result.value))
const allMode = computed(() => selection.value.mode === 'all')
const movable = computed(() => canMove({
  picked: picked.value, loading: loading.value, acting: acting.value, listed: !!shown.value,
  search: search.value, searched: searched.value,
}))

async function load() {
  if (!local) return
  const filter = sessionFilter(controls.value, new Date())
  if (!filter) {
    ticket++ // a read still running answers a filter that is gone
    loading.value = false
    loadError.value = null
    result.value = null
    shown.value = null
    return
  }
  const mine = ++ticket
  loading.value = true
  try {
    const page = await listStorageSessions(filter, sortOf(sort.value), pageNo.value, PAGE_SIZE)
    if (mine !== ticket) return
    result.value = page
    shown.value = filter
    pageNo.value = page.page
    loadError.value = null
  } catch (e) {
    if (mine !== ticket) return
    loadError.value = t('stats.sessions.loadFailed', { error: errorText(e, t) })
    result.value = null
    shown.value = null
  } finally {
    if (mine === ticket) loading.value = false
  }
}

// Every request, the same project again too: the filter may have been changed by hand since.
watch(() => props.openKey, () => { if (props.projectId) projectId.value = props.projectId })
watch(search, (text) => {
  clearTimeout(searchTimer)
  searchTimer = setTimeout(() => { searched.value = text }, 300)
})
// Another filter is another set of Sessions: page 1, nothing picked. Another
// sort keeps the picks.
watch(() => listKey(controls.value), () => {
  selection.value = emptySelection()
  pageNo.value = 1
  load().catch(() => {})
})
watch(sort, () => {
  pageNo.value = 1
  load().catch(() => {})
})

function goPage(n: number) {
  pageNo.value = n
  load().catch(() => {})
}

function setRow(r: SessionRow, on: boolean) {
  selection.value = toggleRow(r, selection.value, on)
}

function rowTitle(r: SessionRow): string {
  return r.title || t('tray.untitledSession')
}

function reasonText(reason: string | null): string {
  return keptReasons(reason).map((x) => t(`storageCleanup.selection.reason.${x}`)).join(', ')
}

async function moveToTrash() {
  const page = result.value
  const filter = shown.value
  if (!page || !filter || !movable.value) return
  const sel = selection.value
  const target = trashTarget(sel, filter)
  if (!target) return
  const n = selectionCount(sel, page)
  const parts = [t('stats.sessions.confirm.message')]
  if (hasMirrored(sel, page)) parts.push(t('stats.sessions.confirm.mirrored'))
  const ok = await confirm({
    title: t('stats.sessions.confirm.title', { n }, n),
    message: parts.join('\n\n'),
    confirmLabel: t('stats.sessions.confirm.confirm'),
    variant: 'destructive',
  })
  // The list changed behind the dialog: what was confirmed is not on screen any more.
  if (!ok || selection.value !== sel || shown.value !== filter) return
  acting.value = true
  try {
    const outcome = await trashStorageSessions(target)
    // A trashed Session has no History row left: its tab and unseen finish go too.
    sessionTabs.forget(outcome.moved_ids)
    for (const id of outcome.moved_ids) live.discard(id)
    const text = t('stats.sessions.done', { moved: outcome.moved, kept: outcome.kept, failed: outcome.failed })
    if (outcome.failed > 0) toast.error(text, 8000)
    else toast.success(text, 6000)
    selection.value = emptySelection()
    await load()
  } catch (e) {
    const busy = String(e) === 'busy'
    toast.error(busy ? t('storageCleanup.selection.error.busy') : t('stats.sessions.moveFailed', { error: errorText(e, t) }), 6000)
  } finally {
    acting.value = false
  }
}

onMounted(() => {
  if (projectsStore.projects.length === 0) projectsStore.fetchProjects().catch(() => {})
  load().catch(() => {})
})

onUnmounted(() => {
  ticket++
  clearTimeout(searchTimer)
})
</script>

<template>
  <Card v-if="!local" body-class="p-4">
    <p class="text-xs text-muted-foreground">{{ t('stats.sessions.localOnly') }}</p>
  </Card>

  <template v-else>
    <Card body-class="p-4">
      <!-- items-start: a date's error line under its field must not shift the other controls. -->
      <div class="flex flex-wrap items-start gap-2">
        <AppSelect v-model="engine" :options="engineOptions" class="w-[130px]" :aria-label="t('storageCleanup.selection.filter.engine')" />
        <AppSelect v-model="projectId" :options="projectOptions" class="w-[150px]" :aria-label="t('storageCleanup.selection.filter.project')" />
        <AppSelect v-model="runType" :options="typeOptions" class="w-[130px]" :aria-label="t('stats.sessions.filter.type')" />
        <AppSelect v-model="bucket" :options="bucketOptions" class="w-[170px]" :aria-label="t('storageCleanup.selection.filter.time')" />
        <template v-if="bucket === 'custom'">
          <DatePicker v-model="customFrom" :placeholder="t('storageCleanup.selection.filter.from')" />
          <span class="text-xs leading-8 text-muted-foreground">–</span>
          <DatePicker v-model="customTo" :placeholder="t('storageCleanup.selection.filter.to')" />
        </template>
        <Input v-model="search" class="w-[200px]" :placeholder="t('stats.sessions.filter.search')" :aria-label="t('stats.sessions.filter.search')" />
        <AppSelect v-model="sort" :options="sortOptions" class="w-[150px]" :aria-label="t('stats.sessions.filter.sort')" />
      </div>
      <p v-if="orderError" class="text-xs text-destructive mt-3">{{ t('storageCleanup.selection.filter.orderError') }}</p>
    </Card>

    <Card body-class="p-4">
      <div class="flex flex-wrap items-center justify-between gap-2 mb-3">
        <h2 class="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          {{ t('stats.sessions.title') }}
          <InfoTip :text="t('stats.sessions.note')" />
        </h2>
        <div class="flex items-center gap-1">
          <Button variant="outline" size="sm" :disabled="!movable" @click="moveToTrash">
            <Spinner v-if="acting" size="sm" />
            <Trash2 v-else class="h-3.5 w-3.5" />
            {{ acting ? t('stats.sessions.moving') : t('stats.sessions.moveToTrash') }}
          </Button>
          <Button variant="ghost" size="sm" :disabled="loading" @click="load">
            <Spinner v-if="loading" size="sm" />
            <RefreshCw v-else class="h-3.5 w-3.5" />
            {{ t('stats.storage.rescan') }}
          </Button>
        </div>
      </div>

      <!-- Selection bar: count, "every match of the filter", clear. -->
      <div v-if="result && (picked || result.selectable_total)" class="flex flex-wrap items-center gap-3 mb-3 text-xs">
        <span v-if="allMode" class="text-foreground">{{ t('stats.sessions.allMatching', { n: picked }) }}</span>
        <span v-else-if="picked" class="text-foreground">{{ t('stats.sessions.selected', { n: picked }) }}</span>
        <Button
          v-if="!allMode && result.selectable_total > picked"
          variant="ghost"
          size="xs"
          :disabled="loading || acting"
          @click="selection = selectAll()"
        >
          {{ t('stats.sessions.selectAllMatching', { n: result.selectable_total }) }}
        </Button>
        <Button v-if="picked" variant="ghost" size="xs" :disabled="acting" @click="selection = emptySelection()">
          {{ t('stats.sessions.clearSelection') }}
        </Button>
      </div>

      <div v-if="loadError" class="flex items-center gap-2 mb-3">
        <p class="text-xs text-destructive">{{ loadError }}</p>
        <Button variant="outline" size="xs" @click="load">{{ t('common.retry') }}</Button>
      </div>

      <div v-if="!result && loading" class="flex items-center gap-2 text-xs text-muted-foreground py-4">
        <Spinner size="sm" />
        {{ t('stats.sessions.loading') }}
      </div>

      <EmptyState v-else-if="result && !result.total" :icon="ListX" :hint="t('stats.sessions.empty')" />

      <template v-else-if="result">
        <table class="w-full text-xs" :class="loading && 'opacity-60'">
          <thead>
            <tr class="text-muted-foreground/70 text-left">
              <th class="font-normal pb-2 w-6">
                <Checkbox
                  :model-value="pageState === 'all'"
                  :indeterminate="pageState === 'some'"
                  :disabled="allMode || !pageHasSelectable || loading || acting"
                  :label="t('stats.sessions.selectPage')"
                  @update:model-value="selection = togglePage(rows, selection)"
                />
              </th>
              <th class="font-normal pb-2">{{ t('stats.sessions.col.title') }}</th>
              <th class="font-normal pb-2">{{ t('stats.sessions.col.project') }}</th>
              <th class="font-normal pb-2">{{ t('stats.sessions.col.engine') }}</th>
              <th class="font-normal pb-2">{{ t('stats.sessions.col.type') }}</th>
              <th class="font-normal pb-2">{{ t('stats.sessions.col.activity') }}</th>
              <th class="font-normal pb-2 text-right">{{ t('stats.sessions.col.size') }}</th>
              <th class="font-normal pb-2 pl-3">{{ t('stats.sessions.col.kept') }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="r in rows" :key="r.id" class="border-t border-border/40" :class="r.kept_reason && 'text-muted-foreground'">
              <td class="py-1.5">
                <Checkbox
                  :model-value="isPicked(r, selection)"
                  :disabled="!!r.kept_reason || allMode || acting"
                  :label="t('stats.sessions.selectRow', { title: rowTitle(r) })"
                  @update:model-value="setRow(r, $event)"
                />
              </td>
              <td class="py-1.5 pr-2 max-w-[18rem] truncate" :title="rowTitle(r)">{{ rowTitle(r) }}</td>
              <td class="py-1.5 pr-2 max-w-[10rem] truncate" :title="r.project_name">{{ r.project_name }}</td>
              <td class="py-1.5 pr-2">{{ r.engine }}</td>
              <td class="py-1.5 pr-2">{{ r.run_type }}</td>
              <td class="py-1.5 pr-2 whitespace-nowrap tabular-nums">{{ r.active_at ? formatRunTimestamp(r.active_at) : '—' }}</td>
              <td class="py-1.5 text-right whitespace-nowrap tabular-nums">{{ formatSize(r.size_bytes) }}</td>
              <td class="py-1.5 pl-3">
                <Badge v-if="r.kept_reason" tone="neutral">{{ reasonText(r.kept_reason) }}</Badge>
              </td>
            </tr>
          </tbody>
        </table>

        <div class="flex items-center justify-end gap-2 mt-3 text-xs text-muted-foreground">
          <span class="tabular-nums">{{ t('stats.sessions.page', { page: result.page, pages, total: result.total }) }}</span>
          <Button variant="ghost" size="xs" :disabled="loading || result.page <= 1" :aria-label="t('stats.sessions.prev')" @click="goPage(result.page - 1)">
            <ChevronLeft class="h-3.5 w-3.5" />
            {{ t('stats.sessions.prev') }}
          </Button>
          <Button variant="ghost" size="xs" :disabled="loading || result.page >= pages" :aria-label="t('stats.sessions.next')" @click="goPage(result.page + 1)">
            {{ t('stats.sessions.next') }}
            <ChevronRight class="h-3.5 w-3.5" />
          </Button>
        </div>
      </template>
    </Card>
  </template>
</template>
