<script setup lang="ts">
// Stats › Storage: the filter card (engine, project, age of last activity) and
// the tree it drives, with "Clean selected". One row per kind of data, grouped
// by how a cleanup takes it: Sessions go to the Trash, data no session owns is
// deleted for good. The shown-only rows live in StorageTab's unfiltered
// "View only" card instead. Its own filter state (not the Usage tab's) and its
// own `storage:cleaned` listener.
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ChevronDown, ChevronRight, RefreshCw, Trash2, TriangleAlert } from 'lucide-vue-next'
import { AppSelect, Banner, Button, Card, Checkbox, InfoTip, SectionLabel, Spinner } from '@/components/ui'
import DatePicker from '@/components/ui/DatePicker.vue'
import { errorText } from '@/lib/featureGate'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import {
  bucketWindow, cleanErrorKey, keepSelectable, keptReasons, selectableIds, selectAllState, tableIsCurrent, toggleAll, toggleGroup,
  BUCKET_SECTION_STARTS, DEFAULT_BUCKET, GROUP_SESSIONS, GROUP_SHOWN_ONLY, RESUME_WARNING_ROWS, TIME_BUCKETS, rowFreedBytes, rowPaths,
  type BreakdownGroup, type BreakdownRow, type FilterControls, type SelectionOutcome, type StorageBreakdown, type StorageFilter, type TimeBucket,
} from '@/lib/storageFilter'
import { cleanStorageSelection, getStorageBreakdown } from '@/stores/stats'
import { useProjectsStore } from '@/stores/projects'
import { useRunsStore } from '@/stores/runs'
import { useSessionTabsStore } from '@/stores/sessionTabs'
import { useLiveRunsStore } from '@/stores/liveRuns'

const { t, te } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const projectsStore = useProjectsStore()
const runsStore = useRunsStore()
const sessionTabs = useSessionTabsStore()
const live = useLiveRunsStore()

const engine = ref('') // '' = all
const projectId = ref('') // '' = all
const bucket = ref<TimeBucket>(DEFAULT_BUCKET)
const customFrom = ref('')
const customTo = ref('')

const breakdown = ref<StorageBreakdown | null>(null)
// The controls and the filter the table on screen was read with: "Clean
// selected" sends that filter, so what is cleaned is what the user saw (the
// backend plans again within it), and only while the controls still show it.
const shown = ref<{ controls: FilterControls; filter: StorageFilter } | null>(null)
const loading = ref(false)
const loadError = ref<string | null>(null)
const selected = ref<string[]>([])
// Groups the user closed; kept across rescans and filter changes.
const collapsed = ref<string[]>([])
const cleaning = ref(false)
let ticket = 0
let unlistenCleaned: UnlistenFn | null = null

const engineOptions = computed(() => [
  { value: '', label: t('stats.engine.all') },
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'Codex' },
])
const projectOptions = computed(() => [
  { value: '', label: t('stats.project.all') },
  ...projectsStore.projects.map((p) => ({ value: p.id, label: p.name })),
])
const bucketOptions = computed(() => TIME_BUCKETS.map((b) => ({
  value: b, label: t(`storageCleanup.selection.bucket.${b}`), separator: BUCKET_SECTION_STARTS.has(b),
})))

const controls = computed<FilterControls>(() => ({
  engine: engine.value, projectId: projectId.value, bucket: bucket.value, from: customFrom.value, to: customTo.value,
}))
const tableCurrent = computed(() => tableIsCurrent({
  controls: controls.value, shown: shown.value?.controls ?? null, loading: loading.value, loadFailed: !!loadError.value,
}))

const orderError = computed(() => {
  if (bucket.value !== 'custom') return false
  return 'error' in bucketWindow('custom', new Date(), { from: customFrom.value, to: customTo.value })
})

/** The filter for now, `null` while the custom range is the wrong way round. */
function currentFilter(): StorageFilter | null {
  const window = bucketWindow(bucket.value, new Date(), { from: customFrom.value, to: customTo.value })
  if ('error' in window) return null
  return { engine: engine.value || null, project_id: projectId.value || null, ...window }
}

/** The tree's groups: the shown-only one is in the unfiltered "View only" card. */
const groups = computed(() => (breakdown.value?.groups ?? []).filter((g) => g.id !== GROUP_SHOWN_ONLY))
const selectable = computed(() => selectableIds(groups.value))
const allState = computed(() => selectAllState(selectable.value, selected.value))
const selectedRows = computed(() =>
  groups.value.flatMap((g) =>
    g.rows.filter((r) => selected.value.includes(r.id)).map((row) => ({ row, group: g.id }))),
)

/** No table: nothing on screen may be cleaned under a filter it was not read with. */
function dropTable() {
  breakdown.value = null
  shown.value = null
  selected.value = []
}

async function load() {
  const asked = controls.value
  const filter = currentFilter()
  if (!filter) {
    ticket++ // a read still running answers a filter that is gone
    loading.value = false
    loadError.value = null
    dropTable()
    return
  }
  const mine = ++ticket
  loading.value = true
  try {
    const result = await getStorageBreakdown(filter)
    if (mine !== ticket) return
    breakdown.value = result
    shown.value = { controls: asked, filter }
    loadError.value = null
    selected.value = keepSelectable(selectableIds(result.groups), selected.value)
  } catch (e) {
    if (mine !== ticket) return
    loadError.value = t('storageCleanup.selection.loadFailed', { error: errorText(e, t) })
    dropTable()
  } finally {
    if (mine === ticket) loading.value = false
  }
}

watch([engine, projectId, bucket, customFrom, customTo], () => { load().catch(() => {}) })

function setRow(id: string, on: boolean) {
  selected.value = on ? [...selected.value.filter((x) => x !== id), id] : selected.value.filter((x) => x !== id)
}

function onSelectAll() {
  selected.value = toggleAll(selectable.value, selected.value)
}

function groupState(g: BreakdownGroup) {
  return selectAllState(selectableIds([g]), selected.value)
}

function onSelectGroup(g: BreakdownGroup) {
  selected.value = toggleGroup(g, selected.value)
}

function toggleCollapsed(id: string) {
  collapsed.value = collapsed.value.includes(id) ? collapsed.value.filter((x) => x !== id) : [...collapsed.value, id]
}

function groupLabel(id: string): string {
  return t(`storageCleanup.selection.group.${id}.label`)
}

function fmtNum(n: number): string {
  return n.toLocaleString('en-US')
}

function fmtBytes(n: number): string {
  if (n <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(Math.floor(Math.log(n) / Math.log(1024)), units.length - 1)
  const v = n / Math.pow(1024, i)
  return `${v.toFixed(i === 0 ? 0 : v >= 100 ? 0 : 1)} ${units[i]}`
}

const paths = computed(() => rowPaths(breakdown.value?.data_root))

function rowText(id: string, part: 'label' | 'description'): string {
  const key = `storageCleanup.selection.row.${id}.${part}`
  if (!te(key)) return part === 'label' ? id : ''
  return t(key, { location: breakdown.value?.data_root?.tasks_in_text ?? '.puppeteer/tasks' })
}

function sizeText(row: BreakdownRow): string {
  if (!row.enabled) return '—'
  return row.estimated && row.size_bytes ? t('storageCleanup.about', { size: fmtBytes(row.size_bytes) }) : fmtBytes(row.size_bytes)
}

function freedText(group: string, row: BreakdownRow): string {
  const n = rowFreedBytes(group, row)
  if (n === null) return '—'
  return row.estimated && n ? t('storageCleanup.about', { size: fmtBytes(n) }) : fmtBytes(n)
}

function groupFreedBytes(g: BreakdownGroup): number {
  return g.rows.reduce((n, r) => n + (rowFreedBytes(g.id, r) ?? 0), 0)
}

function reasonsText(reason: string | null | undefined): string {
  return keptReasons(reason).map((r) => t(`storageCleanup.selection.reason.${r}`)).join(', ')
}

function keptNote(row: BreakdownRow): string {
  const reasons = reasonsText(row.kept_reason)
  return reasons ? t('storageCleanup.selection.keptNote', { n: fmtNum(row.kept_items), reasons }) : t('storageCleanup.kept', { n: fmtNum(row.kept_items) })
}

function groupBytes(rows: BreakdownRow[]): number {
  return rows.reduce((n, r) => n + r.size_bytes, 0)
}

const treeBytes = computed(() => groups.value.reduce((n, g) => n + groupBytes(g.rows), 0))

/** "Clean selected": confirm what goes where, clean, then say what happened. */
async function cleanSelected() {
  const table = shown.value
  const picked = selectedRows.value
  if (!table || !tableCurrent.value || !picked.length) return
  const line = ({ row }: { row: BreakdownRow }) => `• ${rowText(row.id, 'label')} — ${sizeText(row)}`
  const toTrash = picked.filter((p) => p.group === GROUP_SESSIONS)
  const permanent = picked.filter((p) => p.group !== GROUP_SESSIONS)
  const parts: string[] = [scopeText(table.controls)]
  if (toTrash.length) parts.push([t('storageCleanup.selection.confirm.toTrash'), ...toTrash.map(line)].join('\n'))
  if (permanent.length) parts.push([t('storageCleanup.selection.confirm.permanent'), ...permanent.map(line)].join('\n'))
  parts.push(t('storageCleanup.selection.confirm.total', { size: fmtBytes(picked.reduce((n, p) => n + p.row.size_bytes, 0)) }))
  if (toTrash.length) parts.push(t('storageCleanup.selection.confirm.trashNote'))
  const ok = await confirm({
    title: t('storageCleanup.selection.confirm.title'),
    message: parts.join('\n\n'),
    confirmLabel: t('storageCleanup.selection.confirm.confirm'),
    variant: 'destructive',
  })
  // The table may have been rescanned or the filter changed while the dialog was open.
  if (!ok || shown.value !== table || !tableCurrent.value) return

  cleaning.value = true
  // History of the open Project: which of its sessions this cleanup trashes.
  const openProject = runsStore.loadedProjectId
  const before = openProject ? runsStore.runs.map((r) => r.id) : []
  try {
    const outcome = await cleanStorageSelection(table.filter, picked.map((p) => p.row.id))
    if (outcome.trashed_sessions > 0 && openProject) await forgetTrashed(openProject, before)
    showOutcome(outcome)
    selected.value = []
    // The table rescans on `storage:cleaned`.
  } catch (e) {
    const err = cleanErrorKey(e)
    const row = err.row ? rowText(err.row, 'label') : ''
    const reason = err.reason ? t(`storageCleanup.selection.disabled.${err.reason}`) : ''
    toast.error(t(`storageCleanup.selection.error.${err.key}`, { row, reason, error: err.error ?? '' }), 6000)
  } finally {
    cleaning.value = false
  }
}

/** The confirm's first line: the engine, Project and time range being cleaned. */
function scopeText(c: FilterControls): string {
  const label = (options: { value: string; label: string }[], value: string) => options.find((o) => o.value === value)?.label ?? value
  const time = c.bucket === 'custom'
    ? t('storageCleanup.selection.confirm.range', { from: c.from || '…', to: c.to || '…' })
    : t(`storageCleanup.selection.bucket.${c.bucket}`)
  return t('storageCleanup.selection.confirm.scope', {
    engine: label(engineOptions.value, c.engine), project: label(projectOptions.value, c.projectId), time,
  })
}

// History itself reloads on `trash:changed`; its tabs and the Dock badge do
// not, as on the Project overview's "Clear all sessions".
async function forgetTrashed(project: string, before: string[]) {
  await runsStore.refreshMeta(project)
  if (runsStore.loadedProjectId !== project) return
  const kept = new Set(runsStore.runs.map((r) => r.id))
  const trashed = before.filter((id) => !kept.has(id))
  sessionTabs.forget(trashed)
  for (const id of trashed) live.discard(id)
}

function showOutcome(o: SelectionOutcome) {
  // The count shows formatted ("1,234"); vue-i18n picks the singular or plural form only from a number.
  const s = (key: string, params: Record<string, unknown>, plural = 1) => t(`storageCleanup.selection.done.${key}`, params, plural)
  const parts: string[] = []
  if (o.trashed_sessions) parts.push(s('trashed', { n: fmtNum(o.trashed_sessions) }, o.trashed_sessions))
  if (o.purged_sessions) parts.push(s('purged', { n: fmtNum(o.purged_sessions) }, o.purged_sessions))
  if (o.deleted_files || o.freed_bytes) parts.push(s('deleted', { files: fmtNum(o.deleted_files), size: fmtBytes(o.freed_bytes) }, o.deleted_files))
  if (!parts.length) parts.push(s('nothing', {}))
  if (o.kept.length) {
    const kept = o.kept.map((k) => {
      const reasons = reasonsText(k.reason)
      const n = fmtNum(k.items)
      return `${rowText(k.row_id, 'label')}: ${reasons ? `${n} (${reasons})` : n}`
    })
    parts.push(s('kept', { list: kept.join('; ') }))
  }
  const errors = o.errors.reduce((n, e) => n + e.items, 0)
  if (errors) parts.push(s('errors', { n: fmtNum(errors) }, errors))
  const text = parts.join(' ')
  if (errors) toast.error(text, 8000)
  else toast.success(text, 6000)
}

onMounted(async () => {
  if (projectsStore.projects.length === 0) projectsStore.fetchProjects().catch(() => {})
  await load()
  // A cleanup (this table, Clean now or the daily one) changed what is on disk.
  unlistenCleaned = await listen('storage:cleaned', () => { load().catch(() => {}) })
})

onUnmounted(() => {
  ticket++
  if (unlistenCleaned) unlistenCleaned()
})
</script>

<template>
  <Card body-class="p-4">
    <SectionLabel as="h2" class="mb-3">{{ t('storageCleanup.selection.filter.title') }}</SectionLabel>
    <!-- items-start: a date's error line under its field must not shift the other controls. -->
    <div class="flex flex-wrap items-start gap-2">
      <AppSelect v-model="engine" :options="engineOptions" class="w-[150px]" :aria-label="t('storageCleanup.selection.filter.engine')" />
      <AppSelect v-model="projectId" :options="projectOptions" class="w-[150px]" :aria-label="t('storageCleanup.selection.filter.project')" />
      <AppSelect v-model="bucket" :options="bucketOptions" class="w-[170px]" :aria-label="t('storageCleanup.selection.filter.time')" />
      <template v-if="bucket === 'custom'">
        <DatePicker
          v-model="customFrom"
          :placeholder="t('storageCleanup.selection.filter.from')"
          :aria-label="t('storageCleanup.selection.filter.from')"
        />
        <span class="text-xs leading-8 text-muted-foreground">–</span>
        <DatePicker
          v-model="customTo"
          :placeholder="t('storageCleanup.selection.filter.to')"
          :aria-label="t('storageCleanup.selection.filter.to')"
        />
      </template>
    </div>
    <Banner v-if="orderError" tone="destructive" live class="mt-3">{{ t('storageCleanup.selection.filter.orderError') }}</Banner>
  </Card>

  <Card body-class="p-4">
    <div class="flex items-center justify-between gap-2 mb-3">
      <div class="flex min-w-0 items-center gap-1.5">
        <SectionLabel as="h2">
          {{ t('storageCleanup.selection.title') }}
          <span v-if="breakdown">{{ t('stats.storage.totalSuffix', { bytes: fmtBytes(treeBytes) }) }}</span>
        </SectionLabel>
        <InfoTip :text="t('storageCleanup.selection.note')" />
      </div>
      <div class="flex items-center gap-1">
        <Button variant="outline" size="sm" :disabled="!selected.length || cleaning || !tableCurrent" @click="cleanSelected">
          <Spinner v-if="cleaning" size="sm" />
          <Trash2 v-else class="h-3.5 w-3.5" />
          {{ cleaning ? t('storageCleanup.selection.cleaning') : t('storageCleanup.selection.cleanSelected') }}
        </Button>
        <Button variant="ghost" size="sm" :disabled="loading" @click="load">
          <Spinner v-if="loading" size="sm" />
          <RefreshCw v-else class="h-3.5 w-3.5" />
          {{ t('stats.storage.rescan') }}
        </Button>
      </div>
    </div>

    <Banner v-if="loadError" tone="destructive" live class="mb-3">{{ loadError }}</Banner>

    <div v-if="!breakdown && loading" class="text-xs text-muted-foreground py-4">
      {{ t('stats.storage.scanning') }}
    </div>

    <div v-else-if="breakdown" class="-mx-1 overflow-x-auto px-1">
      <table class="data-table w-full text-xs" :class="loading && 'opacity-60'">
        <thead>
          <tr class="text-muted-foreground text-left">
            <th class="font-normal">
              <span class="flex items-center gap-1.5">
                <!-- Lines the select-all box up with the group boxes, which follow a chevron. -->
                <span class="w-4 shrink-0" />
                <Checkbox
                  :model-value="allState === 'all'"
                  :indeterminate="allState === 'some'"
                  :disabled="!selectable.length || !tableCurrent"
                  :label="t('storageCleanup.selection.selectAll')"
                  @update:model-value="onSelectAll"
                />
                {{ t('stats.storage.category') }}
              </span>
            </th>
            <th class="font-normal text-right">{{ t('stats.storage.files') }}</th>
            <th class="font-normal text-right">{{ t('stats.storage.size') }}</th>
            <th class="font-normal text-right">
              <span class="inline-flex items-center gap-1">
                {{ t('storageCleanup.selection.freed') }}
                <InfoTip :text="t('storageCleanup.selection.freedHint')" />
              </span>
            </th>
          </tr>
        </thead>
        <tbody v-for="g in groups" :key="g.id">
          <tr class="border-t border-border">
            <td class="pt-3 pb-1 font-medium text-muted-foreground">
              <span class="flex items-center gap-1.5">
                <button
                  type="button"
                  class="flex h-4 w-4 shrink-0 items-center justify-center rounded hover:bg-accent"
                  :aria-expanded="!collapsed.includes(g.id)"
                  :title="t(`storageCleanup.selection.groupToggle.${collapsed.includes(g.id) ? 'expand' : 'collapse'}`, { group: groupLabel(g.id) })"
                  :aria-label="t(`storageCleanup.selection.groupToggle.${collapsed.includes(g.id) ? 'expand' : 'collapse'}`, { group: groupLabel(g.id) })"
                  @click="toggleCollapsed(g.id)"
                >
                  <ChevronRight v-if="collapsed.includes(g.id)" class="h-3.5 w-3.5" />
                  <ChevronDown v-else class="h-3.5 w-3.5" />
                </button>
                <Checkbox
                  :model-value="groupState(g) === 'all'"
                  :indeterminate="groupState(g) === 'some'"
                  :disabled="!selectableIds([g]).length || !tableCurrent"
                  :label="t('storageCleanup.selection.groupToggle.selectGroup', { group: groupLabel(g.id) })"
                  @update:model-value="onSelectGroup(g)"
                />
                {{ groupLabel(g.id) }}
                <InfoTip :text="t(`storageCleanup.selection.group.${g.id}.description`)" />
              </span>
            </td>
            <td />
            <td class="pt-3 pb-1 text-right tabular-nums text-muted-foreground">{{ fmtBytes(groupBytes(g.rows)) }}</td>
            <td class="pt-3 pb-1 text-right tabular-nums text-muted-foreground">{{ fmtBytes(groupFreedBytes(g)) }}</td>
          </tr>
          <template v-if="!collapsed.includes(g.id)">
            <tr
              v-for="r in g.rows"
              :key="r.id"
              :class="!r.enabled && 'opacity-50'"
              :title="r.disabled_reason ? t(`storageCleanup.selection.disabled.${r.disabled_reason}`) : undefined"
            >
              <td class="py-2 pl-[2.75rem]">
                <div class="flex items-start gap-1.5">
                  <!-- A disabled row keeps the box's room so its label lines up. -->
                  <span class="w-4 shrink-0">
                    <Checkbox
                      v-if="r.enabled"
                      :model-value="selected.includes(r.id)"
                      :disabled="!tableCurrent"
                      :label="rowText(r.id, 'label')"
                      @update:model-value="(v: boolean) => setRow(r.id, v)"
                    />
                  </span>
                  <div class="min-w-0">
                    <div class="flex items-center gap-1.5">
                      <span>{{ rowText(r.id, 'label') }}</span>
                      <InfoTip v-if="rowText(r.id, 'description')" :text="rowText(r.id, 'description')" />
                    </div>
                    <p v-if="paths[r.id]" class="font-mono text-2xs text-muted-foreground mt-0.5">{{ paths[r.id] }}</p>
                    <p v-if="r.enabled && RESUME_WARNING_ROWS.has(r.id)" class="flex items-start gap-1 text-2xs text-warning mt-0.5">
                      <TriangleAlert class="h-3 w-3 shrink-0 mt-px" />
                      {{ t('storageCleanup.selection.resumeWarning') }}
                    </p>
                    <p v-if="r.enabled && r.kept_items" class="text-2xs text-warning mt-0.5">{{ keptNote(r) }}</p>
                  </div>
                </div>
              </td>
              <td class="py-2 text-right tabular-nums text-muted-foreground align-top">{{ r.enabled ? fmtNum(r.file_count) : '—' }}</td>
              <td class="py-2 text-right tabular-nums align-top">{{ sizeText(r) }}</td>
              <td class="py-2 text-right tabular-nums text-muted-foreground align-top">{{ freedText(g.id, r) }}</td>
            </tr>
          </template>
        </tbody>
      </table>
    </div>
  </Card>
</template>
