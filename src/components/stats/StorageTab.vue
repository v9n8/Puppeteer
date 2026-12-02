<script setup lang="ts">
// Stats › Storage: disk usage, and the cleanup of what nothing uses any more
// (StatsView's second tab). Self-contained: its own scan, messages and the
// `storage:cleaned` listener, so it never waits for the Usage data or holds it up.
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { RefreshCw, Trash2, Info, HardDrive, Database } from 'lucide-vue-next'
import StorageBreakdown from '@/components/stats/StorageBreakdown.vue'
import StorageCleanupDialog from '@/components/stats/StorageCleanupDialog.vue'
import { Button, Card, InfoTip, Spinner } from '@/components/ui'
import { errorText } from '@/lib/featureGate'
import { isRemoteMode } from '@/lib/ipc/remote'
import { useConfirm } from '@/composables/useConfirm'
import { ESTIMATED, mergeCleanable, type CleanupOutcome, type CleanupPreview } from '@/lib/storageCleanup'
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

const cleanable = computed(() => mergeCleanable(storage.value?.categories.map((c) => c.id) ?? [], preview.value))

/** The i18n label of a row the cleanup added, else the backend's (the original rows). */
function rowText(c: { id: string; label: string; description: string }, part: 'label' | 'description'): string {
  const key = `storageCleanup.category.${c.id}.${part}`
  return te(key) ? t(key) : c[part]
}

// Each kind keeps items for its own reason; a kind with no reason of its own
// gets the plain count.
function keptText(id: string, n: number): string {
  const key = `storageCleanup.keptBy.${id}`
  return te(key) ? t(key, { n }) : t('storageCleanup.kept', { n })
}

function fmtNum(n: number): string {
  return n.toLocaleString('en-US')
}

function pct(part: number, total: number): string {
  if (!total) return '0%'
  return ((part / total) * 100).toFixed(0) + '%'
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
    await Promise.all([
      getStorageStats().then((s) => { storage.value = s }),
      loadPreview(),
    ])
  } catch (e) {
    actionMsg.value = t('stats.action.storageReadFailed', { error: String(e) })
  } finally {
    storageLoading.value = false
  }
}

/** The "Cleanable" column and the dialog; a failure leaves that column empty. */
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

onMounted(async () => {
  await loadStorage()
  // A cleanup (this button or the daily one) changed what is on disk.
  unlistenCleaned = await listen('storage:cleaned', () => { loadStorage().catch(() => {}) })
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
          <HardDrive class="h-3.5 w-3.5" /> {{ t('stats.storage.title') }}
          <span v-if="storage" class="text-muted-foreground/60">
            {{ t('stats.storage.totalSuffix', { bytes: fmtBytes(storage.total_bytes) }) }}
          </span>
          <InfoTip :text="t('stats.storage.note')" />
        </h2>
        <div class="flex items-center gap-1">
          <template v-if="canClean">
            <Button variant="ghost" size="sm" :disabled="compacting" @click="compact">
              <Spinner v-if="compacting" size="sm" />
              <Database v-else class="h-3.5 w-3.5" />
              {{ t('storageCleanup.compact') }}
            </Button>
            <Button variant="outline" size="sm" @click="openCleanup">
              <Trash2 class="h-3.5 w-3.5" />
              {{ t('storageCleanup.cleanNow') }}
            </Button>
          </template>
          <Button variant="ghost" size="sm" :disabled="storageLoading" @click="loadStorage">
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
            <th class="font-normal pb-2 text-right">{{ t('stats.storage.percent') }}</th>
            <th class="font-normal pb-2 text-right" :title="preview ? t('storageCleanup.cleanableHint', { days: preview.effective_days }) : undefined">
              {{ t('storageCleanup.cleanable') }}
            </th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="c in storage.categories" :key="c.id" class="border-t border-border/40">
            <td class="py-2" :class="c.subset && 'pl-4 text-muted-foreground'">
              <div class="flex items-center gap-1.5">
                <span>{{ rowText(c, 'label') }}</span>
                <span :title="rowText(c, 'description')">
                  <Info class="h-3 w-3 text-muted-foreground/50" />
                </span>
              </div>
              <p class="font-mono text-2xs text-muted-foreground/60 mt-0.5">{{ c.path }}</p>
            </td>
            <td class="py-2 text-right tabular-nums text-muted-foreground">{{ fmtNum(c.file_count) }}</td>
            <td class="py-2 text-right tabular-nums">{{ fmtBytes(c.size_bytes) }}</td>
            <td class="py-2 text-right tabular-nums text-muted-foreground">
              {{ c.subset ? '' : pct(c.size_bytes, storage.total_bytes) }}
            </td>
            <td class="py-2 text-right tabular-nums">
              <template v-if="cleanable[c.id]">
                <span :class="!cleanable[c.id]!.bytes && 'text-muted-foreground/60'">
                  {{ ESTIMATED.has(c.id) && cleanable[c.id]!.bytes
                    ? t('storageCleanup.about', { size: fmtBytes(cleanable[c.id]!.bytes) })
                    : fmtBytes(cleanable[c.id]!.bytes) }}
                </span>
                <p v-if="cleanable[c.id]!.keptItems" class="text-2xs text-warning mt-0.5">
                  {{ keptText(c.id, cleanable[c.id]!.keptItems) }}
                </p>
              </template>
              <span v-else class="text-muted-foreground/40">—</span>
            </td>
          </tr>
        </tbody>
      </table>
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
