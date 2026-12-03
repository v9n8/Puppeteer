<script setup lang="ts">
// Stats › Storage (StatsView's second tab): the filter and its tree
// (StorageBreakdown), then the "View only" card: what this tab never cleans,
// read unfiltered, with Compact and the auto-clean's "Clean now". Self-contained:
// its own scan, messages and the `storage:cleaned` listener, so it never waits
// for the Usage data or holds it up.
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { RefreshCw, Trash2, Eye, Database } from 'lucide-vue-next'
import StorageBreakdown from '@/components/stats/StorageBreakdown.vue'
import StorageCleanupDialog from '@/components/stats/StorageCleanupDialog.vue'
import { Button, Card, InfoTip, Spinner } from '@/components/ui'
import { errorText } from '@/lib/featureGate'
import { isRemoteMode } from '@/lib/ipc/remote'
import { useConfirm } from '@/composables/useConfirm'
import { type CleanupOutcome, type CleanupPreview, cleanOutsideCard, formatModified, freedBytes, previewRows } from '@/lib/storageCleanup'
import { VIEW_ONLY_ROWS, rowPaths } from '@/lib/storageFilter'
import { getStorageStats, previewStorageCleanup, compactDatabase, type StorageStats } from '@/stores/stats'

const { t, te } = useI18n()

const storage = ref<StorageStats | null>(null)
const storageLoading = ref(false)
const preview = ref<CleanupPreview | null>(null)
const previewLoading = ref(false)
const cleanupOpen = ref(false)
const compacting = ref(false)
const actionMsg = ref<string | null>(null)
// Cleaning and compacting are local-only: a remote desktop only looks.
const canClean = !isRemoteMode()
let unlistenCleaned: UnlistenFn | null = null
const { confirm } = useConfirm()

/** The view-only rows, in their fixed order; the tree above has the rest. */
const viewRows = computed(() => {
  const byId = new Map((storage.value?.categories ?? []).map((c) => [c.id, c]))
  return VIEW_ONLY_ROWS.flatMap((id) => byId.get(id) ?? [])
})
const viewBytes = computed(() => viewRows.value.reduce((n, c) => n + c.size_bytes, 0))
const compactBytes = computed(() => viewRows.value.find((c) => c.id === 'database')?.freeable_bytes ?? 0)
const cleanBytes = computed(() => (preview.value ? previewRows(preview.value.categories).bytes : 0))
const outsideBytes = computed(() => (preview.value ? cleanOutsideCard(preview.value.categories) : 0))

function fmtFreed(c: StorageStats['categories'][number]): string {
  const n = freedBytes(c, preview.value?.categories)
  return n === null ? '—' : fmtBytes(n)
}

const paths = computed(() => rowPaths(storage.value?.data_root))

/** Same wording as the tree's rows; the backend's text if a row has none. */
function rowText(c: { id: string; label: string; description: string }, part: 'label' | 'description'): string {
  const key = `storageCleanup.selection.row.${c.id}.${part}`
  return te(key) ? t(key, { location: storage.value?.data_root?.tasks_in_text ?? '.puppeteer/tasks' }) : c[part]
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

async function loadStorage() {
  storageLoading.value = true
  try {
    storage.value = await getStorageStats()
  } catch (e) {
    actionMsg.value = t('stats.action.storageReadFailed', { error: String(e) })
  } finally {
    storageLoading.value = false
  }
}

/** What "Clean now" would take: its button, the card's Freed column and its dialog. */
async function loadPreview() {
  previewLoading.value = true
  try {
    preview.value = await previewStorageCleanup()
  } catch (e) {
    actionMsg.value = t('storageCleanup.previewFailed', { error: errorText(e, t) })
  } finally {
    previewLoading.value = false
  }
}

function openCleanup() {
  cleanupOpen.value = true
  loadPreview()
}

// The table rescans on `storage:cleaned`.
function onCleaned(outcome: CleanupOutcome) {
  cleanupOpen.value = false
  const params = { size: fmtBytes(outcome.bytes), files: fmtNum(outcome.files), errors: outcome.errors }
  actionMsg.value = t(outcome.errors ? 'storageCleanup.doneWithErrors' : 'storageCleanup.done', params)
}

async function compact() {
  const ok = await confirm({
    title: t('storageCleanup.compactConfirm.title'),
    message: t('storageCleanup.compactConfirm.message'),
    confirmLabel: t('storageCleanup.compactConfirm.confirm'),
    variant: 'destructive',
  })
  if (!ok) return
  compacting.value = true
  try {
    const r = await compactDatabase()
    actionMsg.value = t('storageCleanup.compactDone', { before: fmtBytes(r.before_bytes), after: fmtBytes(r.after_bytes) })
    await loadStorage()
  } catch (e) {
    const code = String(e)
    actionMsg.value =
      code === 'runs_active' ? t('storageCleanup.compactRunsActive')
        : code === 'db_busy' ? t('storageCleanup.compactDbBusy')
          : code === 'busy' ? t('storageCleanup.busy')
            : t('storageCleanup.compactFailed', { error: errorText(e, t) })
  } finally {
    compacting.value = false
  }
}

function loadAll() {
  return Promise.all([loadStorage(), loadPreview()])
}

onMounted(async () => {
  await loadAll()
  // A cleanup (this button or the daily one) changed what is on disk.
  unlistenCleaned = await listen('storage:cleaned', () => { loadAll().catch(() => {}) })
})

onUnmounted(() => {
  if (unlistenCleaned) unlistenCleaned()
})
</script>

<template>
  <div class="space-y-5">
    <p v-if="actionMsg" class="text-xs text-muted-foreground">{{ actionMsg }}</p>

    <StorageBreakdown />

    <Card body-class="p-4">
      <div class="flex items-center justify-between mb-3">
        <h2 class="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
          <Eye class="h-3.5 w-3.5" /> {{ t('storageCleanup.viewOnly.title') }}
          <span v-if="storage" class="text-muted-foreground/60">
            {{ t('stats.storage.totalSuffix', { bytes: fmtBytes(viewBytes) }) }}
          </span>
          <InfoTip :text="t('storageCleanup.viewOnly.note')" />
        </h2>
        <div class="flex items-center gap-1">
          <template v-if="canClean">
            <Button variant="destructive" size="sm" :disabled="compacting || storageLoading || compactBytes <= 0" @click="compact">
              <Spinner v-if="compacting" size="sm" />
              <Database v-else class="h-3.5 w-3.5" />
              {{ t('storageCleanup.compact') }} · {{ fmtBytes(compactBytes) }}
            </Button>
            <Button
              variant="destructive"
              size="sm"
              :disabled="previewLoading || cleanBytes <= 0"
              :title="t('storageCleanup.viewOnly.cleanNowHint')"
              @click="openCleanup"
            >
              <Spinner v-if="previewLoading" size="sm" />
              <Trash2 v-else class="h-3.5 w-3.5" />
              {{ t('storageCleanup.cleanNow') }} · {{ fmtBytes(cleanBytes) }}
            </Button>
          </template>
          <Button variant="ghost" size="sm" :disabled="storageLoading" @click="loadAll">
            <Spinner v-if="storageLoading" size="sm" />
            <RefreshCw v-else class="h-3.5 w-3.5" />
            {{ t('stats.storage.rescan') }}
          </Button>
        </div>
      </div>

      <div v-if="!storage && storageLoading" class="text-xs text-muted-foreground py-4">
        {{ t('stats.storage.scanning') }}
      </div>

      <table v-else-if="storage" class="w-full text-xs">
        <thead>
          <tr class="text-muted-foreground/70 text-left">
            <th class="font-normal pb-2">{{ t('stats.storage.category') }}</th>
            <th class="font-normal pb-2 text-right">{{ t('stats.storage.files') }}</th>
            <th class="font-normal pb-2 text-right">{{ t('stats.storage.size') }}</th>
            <th class="font-normal pb-2 text-right">{{ t('storageCleanup.viewOnly.freed') }}</th>
            <th class="font-normal pb-2 text-right">{{ t('storageCleanup.viewOnly.modified') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="c in viewRows" :key="c.id" class="border-t border-border/40">
            <td class="py-2">
              <div class="flex items-center gap-1.5">
                <span>{{ rowText(c, 'label') }}</span>
                <InfoTip v-if="rowText(c, 'description')" :text="rowText(c, 'description')" />
              </div>
              <p class="font-mono text-2xs text-muted-foreground/60 mt-0.5">{{ paths[c.id] ?? c.path }}</p>
            </td>
            <td class="py-2 text-right tabular-nums text-muted-foreground align-top">{{ fmtNum(c.file_count) }}</td>
            <td class="py-2 text-right tabular-nums align-top">{{ fmtBytes(c.size_bytes) }}</td>
            <td class="py-2 text-right tabular-nums text-muted-foreground align-top">{{ fmtFreed(c) }}</td>
            <td class="py-2 text-right tabular-nums text-muted-foreground align-top">{{ formatModified(c.modified_at) }}</td>
          </tr>
        </tbody>
      </table>
      <p v-if="storage && outsideBytes > 0" class="mt-2 text-2xs text-muted-foreground">
        {{ t('storageCleanup.viewOnly.outside', { size: fmtBytes(outsideBytes) }) }}
      </p>
    </Card>
    <StorageCleanupDialog
      :open="cleanupOpen"
      :preview="preview"
      :loading="previewLoading"
      @close="cleanupOpen = false"
      @cleaned="onCleaned"
    />
  </div>
</template>
