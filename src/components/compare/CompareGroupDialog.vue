<script setup lang="ts">
// The Compare screen: one column per member of a compare group (engine, model,
// status, time, cost / tokens, files changed), with its diff, its session in a
// pop-out, and "Pick this one", which merges that member's worktree into the
// project and archives the others. Not a live stream grid: each member's own
// session window shows its output.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { AlertCircle } from 'lucide-vue-next'
import { Banner, Button, Modal, Spinner } from '@/components/ui'
import WorkerDiffDialog from '@/components/conductor/WorkerDiffDialog.vue'
import WorkerSetupBadge from '@/components/conductor/WorkerSetupBadge.vue'
import { useWorkerMerge, type MergeConfirmText } from '@/components/conductor/useWorkerMerge'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { openSessionWindow } from '@/lib/sessionWindow'
import { diffTotals, type WorkerDiff } from '@/lib/workerMerge'
import {
  CMD_GET_COMPARE, CMD_PICK_COMPARE, COMPARE_CHANGED_EVENT, compareRows, formatCost, formatCount, formatDuration,
  pickConfirmText,
  type CompareMember, type CompareRow,
} from '@/lib/compareGroup'
import { useRunsStore } from '@/stores/runs'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useCompareDialog } from './useCompareDialog'

const { t } = useI18n()
const runsStore = useRunsStore()
const { toastError } = useFeatureErrorToast()
const { openGroupId, closeCompare } = useCompareDialog()
const { busyId, loadDiff, confirmAndMerge } = useWorkerMerge()

const members = ref<CompareMember[]>([])
const diffs = ref<Record<string, number | null>>({})
const error = ref('')
const loading = ref(false)
const now = ref(Date.now())
const diffOpenFor = ref<string | null>(null)
// Drops an answer that comes back after the screen moved to another group.
let seq = 0

async function load() {
  const groupId = openGroupId.value
  if (!groupId) return
  const mine = ++seq
  loading.value = members.value.length === 0
  try {
    const list = await invoke<CompareMember[]>(CMD_GET_COMPARE, { groupId })
    if (mine !== seq) return
    members.value = list
    error.value = ''
    void loadDiffCounts(list)
  } catch (e) {
    if (mine === seq) error.value = errorText(e, t)
  } finally {
    if (mine === seq) loading.value = false
  }
}

// Files changed = the worker diff's file list, read for members not mid-turn.
async function loadDiffCounts(list: CompareMember[]) {
  for (const m of list) {
    if (!m.worktree_path || m.status === 'running') continue
    try {
      const d = await loadDiff(m.id)
      diffs.value = { ...diffs.value, [m.id]: d.files.length }
    } catch {
      // No branch to compare (removed by hand, project moved): the dash says it.
      diffs.value = { ...diffs.value, [m.id]: null }
    }
  }
}

watch(openGroupId, (id) => {
  members.value = []
  diffs.value = {}
  error.value = ''
  if (id) void load()
}, { immediate: true })

// A member's status changed in the run list (a turn ended, a stop): read again.
const memberStatuses = computed(() => {
  const ids = new Set(members.value.map((m) => m.id))
  return runsStore.runs.filter((r) => ids.has(r.id)).map((r) => `${r.id}:${r.status}`).join(',')
})
watch(memberStatuses, () => void load())

let unlisten: UnlistenFn | null = null
let unmounted = false
onMounted(async () => {
  const off = await listen<{ group_id: string }>(COMPARE_CHANGED_EVENT, (ev) => {
    if (ev.payload.group_id === openGroupId.value) void load()
  })
  if (unmounted) off()
  else unlisten = off
})

// The clock only ticks while a member runs.
let tick: ReturnType<typeof setInterval> | null = null
const anyRunning = computed(() => members.value.some((m) => m.status === 'running'))
watch(anyRunning, (running) => {
  if (tick) clearInterval(tick)
  tick = running ? setInterval(() => { now.value = Date.now() }, 1000) : null
}, { immediate: true })

onBeforeUnmount(() => {
  unmounted = true
  unlisten?.()
  if (tick) clearInterval(tick)
})

const rows = computed<CompareRow[]>(() => compareRows(members.value, diffs.value, now.value, t))

const STATUS_KEYS = ['starting', 'not_started', 'failed', 'running', 'done', 'error', 'cancelled'] as const
function statusLabel(status: string): string {
  return (STATUS_KEYS as readonly string[]).includes(status) ? t(`compare.status.${status}`) : status
}

function pickOffReason(row: CompareRow): string | undefined {
  if (row.canPick) return undefined
  if (row.archived) return t('compare.screen.archived')
  if (!row.canDiff) return t('compare.screen.noWorktree')
  return t('compare.screen.stillRunning')
}

// Says which runs get archived and which running one gets stopped.
function pickConfirmFor(row: CompareRow): (diff: WorkerDiff) => MergeConfirmText {
  return (diff) => {
    const others = rows.value.filter((r) => r.id !== row.id && !r.archived)
    const running = others.filter((r) => r.status === 'running').length
    return pickConfirmText(row.label, diffTotals(diff), { total: others.length, running }, t)
  }
}

async function afterPick(row: CompareRow) {
  await runsStore.fetchRuns(row.projectId)
  await load()
}

async function pick(row: CompareRow) {
  busyId.value = row.id
  let diff: WorkerDiff
  try {
    diff = await loadDiff(row.id)
  } catch (e) {
    toastError(e, { duration: 8000 })
    return
  } finally {
    busyId.value = null
  }
  if (await confirmAndMerge(row.id, diff, CMD_PICK_COMPARE, pickConfirmFor(row)(diff))) await afterPick(row)
}

const diffRow = computed(() => rows.value.find((r) => r.id === diffOpenFor.value) ?? null)

function onDiffMerged() {
  if (diffRow.value) void afterPick(diffRow.value)
}
</script>

<template>
  <Modal :open="!!openGroupId" size="full" scroll-body :title="t('compare.screen.title')" @close="closeCompare">
    <div class="flex flex-col gap-3 px-4 py-3 text-[13px]">
      <div v-if="loading" class="flex items-center gap-2 text-muted-foreground">
        <Spinner />
        <span>{{ t('compare.screen.loading') }}</span>
      </div>
      <Banner v-else-if="error" tone="destructive">{{ error }}</Banner>
      <div v-else class="grid gap-3" :style="{ gridTemplateColumns: `repeat(${Math.max(rows.length, 1)}, minmax(0, 1fr))` }">
        <section
          v-for="row in rows"
          :key="row.id"
          class="flex min-w-0 flex-col gap-2 rounded-lg border border-border p-3"
          :class="row.archived ? 'opacity-60' : ''"
        >
          <h3 class="min-w-0 font-medium [overflow-wrap:anywhere]">{{ row.label }}</h3>
          <dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
            <dt class="text-muted-foreground">{{ t('compare.screen.status') }}</dt>
            <dd class="flex items-center gap-1.5">
              <Spinner v-if="row.status === 'starting' || row.status === 'running'" size="xs" />
              {{ statusLabel(row.status) }}
            </dd>
            <dt class="text-muted-foreground">{{ t('compare.screen.duration') }}</dt>
            <dd>{{ formatDuration(row.durationMs) }}</dd>
            <dt class="text-muted-foreground">{{ t('compare.screen.cost') }}</dt>
            <dd>{{ formatCost(row.costUsd) }}</dd>
            <dt class="text-muted-foreground">{{ t('compare.screen.tokens') }}</dt>
            <dd>{{ formatCount(row.tokens) }}</dd>
            <dt class="text-muted-foreground">{{ t('compare.screen.files') }}</dt>
            <dd>{{ formatCount(row.filesChanged) }}</dd>
          </dl>
          <WorkerSetupBadge :worker-id="row.id" />
          <p v-if="row.error" class="flex items-start gap-1.5 text-xs text-destructive [overflow-wrap:anywhere]">
            <AlertCircle class="mt-0.5 h-3 w-3 shrink-0" />
            <span>{{ row.error }}</span>
          </p>
          <p v-if="row.archived" class="text-xs text-muted-foreground">{{ t('compare.screen.archived') }}</p>
          <div class="mt-auto flex flex-wrap gap-1.5 pt-1">
            <Button variant="outline" size="sm" :disabled="!row.canDiff" @click="diffOpenFor = row.id">
              {{ t('compare.screen.openDiff') }}
            </Button>
            <Button variant="outline" size="sm" @click="openSessionWindow(row.projectId, row.id)">
              {{ t('compare.screen.openSession') }}
            </Button>
            <span class="inline-flex" :title="pickOffReason(row)">
              <Button size="sm" :disabled="!row.canPick || busyId === row.id" @click="pick(row)">
                <Spinner v-if="busyId === row.id" />
                {{ t('compare.screen.pick') }}
              </Button>
            </span>
          </div>
        </section>
      </div>
    </div>
  </Modal>
  <WorkerDiffDialog
    v-if="diffRow"
    :open="!!diffRow"
    :worker-id="diffRow.id"
    :title="t('compare.screen.diffTitle', { label: diffRow.label })"
    :merge-command="CMD_PICK_COMPARE"
    :merge-label="t('compare.screen.pick')"
    :merge-off-reason="pickOffReason(diffRow)"
    :merge-confirm="pickConfirmFor(diffRow)"
    @merged="onDiffMerged"
    @close="diffOpenFor = null"
  />
</template>
