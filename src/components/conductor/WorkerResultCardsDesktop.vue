<script setup lang="ts">
// The desktop's worker result cards (V3-30): WorkerResultCards plus what needs
// the app's stores and Tauri. The numbers of edited files come from the same
// records and the same `changedFiles` the worker's "Changed files" tab uses,
// read when the card shows. A worker in its own git worktree also gets
// "View diff" and "Merge" (CA-47). Mounted by StreamLog through
// streamLogDesktop.ts, so the phone controller never loads it.
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Spinner } from '@/components/ui'
import { changedFiles } from '@/lib/editStats'
import { parseStreamLogWindow } from '@/lib/streamEvents'
import { workerMergeState } from '@/lib/workerMerge'
import type { WorkerEdits, WorkerResult } from '@/lib/workerResults'
import { useRunsStore } from '@/stores/runs'
import { useSessionTabsStore } from '@/stores/sessionTabs'
import { useRunSessionOptional } from '@/components/sessions/useRunSession'
import RoutingRating from '@/components/sessions/RoutingRating.vue'
import WorkerResultCards from './WorkerResultCards.vue'
import WorkerDiffDialog from './WorkerDiffDialog.vue'
import { useWorkerMerge } from './useWorkerMerge'

const props = defineProps<{
  workers: WorkerResult[]
  /** The message the conductor received after these cards. */
  nudge?: string
}>()

const { t } = useI18n()
const runsStore = useRunsStore()
const tabsStore = useSessionTabsStore()
// Null outside RunView: the cards still show, without buttons.
const session = useRunSessionOptional()

// Per worker and finish time, so scrolling the log does not read the same file twice.
const editsCache = new Map<string, WorkerEdits>()
const edits = ref<Record<string, WorkerEdits>>({})

async function loadEdits(w: WorkerResult) {
  const key = `${w.id}@${w.finished_at}`
  let found = editsCache.get(key)
  if (!found) {
    try {
      const r = await runsStore.getRunEditRecords(w.id)
      const files = changedFiles(parseStreamLogWindow(r.records).entries, new Set(r.truncated))
      found = {
        files: files.length,
        added: files.reduce((n, f) => n + f.added, 0),
        removed: files.reduce((n, f) => n + f.removed, 0),
      }
      editsCache.set(key, found)
    } catch (e) {
      // The card still shows, without the "Edited N files" part.
      console.warn(`worker result card: could not read the edit records of worker ${w.id}`, e)
      return
    }
  }
  edits.value = { ...edits.value, [w.id]: found }
}

onMounted(() => { props.workers.forEach((w) => { void loadEdits(w) }) })

// The conductor's worker list leaves out trashed workers; until it has loaded, nothing is locked.
function inTrash(id: string): boolean {
  const list = session?.conductorWorkers.value ?? []
  return list.length > 0 && !list.some((w) => w.worker_id === id)
}

// The card's own status is the one at the nudge; the worker may be running again
// since. Until the worker list loads, the card's status stands (the backend still
// refuses a merge mid-turn).
function liveStatus(w: WorkerResult): string {
  return session?.conductorWorkers.value.find((x) => x.worker_id === w.id)?.status ?? w.status
}

function mergeState(w: WorkerResult, trashed: boolean) {
  const run = runsStore.runMeta.get(w.id) ?? runsStore.runs.find((r) => r.id === w.id)
  const s = workerMergeState(run, liveStatus(w), trashed)
  return { disabled: s.disabled, reason: s.reasonKey ? t(s.reasonKey) : undefined }
}

// One entry per worker, in the order WorkerResultCards shows them (its slot's `index`).
const cards = computed(() => props.workers.map((w) => {
  const e = edits.value[w.id] ?? null
  const trashed = inTrash(w.id)
  return {
    w,
    canSeeFiles: !!e && e.files > 0,
    trashed,
    merge: mergeState(w, trashed),
  }
}))

function openWorker(id: string) {
  void session?.openSession(id)
}

function openChanged(id: string) {
  tabsStore.openChanged(id)
  void session?.openSession(id)
}

const { busyId, mergeWorker } = useWorkerMerge()
const diffWorkerId = ref<string | null>(null)
const diffMergeOff = computed(() => cards.value.find((c) => c.w.id === diffWorkerId.value)?.merge.reason)
</script>

<template>
  <WorkerResultCards :workers="workers" :nudge="nudge" :edits="edits">
    <template v-if="session" #actions="{ index }">
      <div class="mt-2 flex flex-wrap items-center gap-2">
        <!-- A disabled Button takes no hover, so each wrapper carries the reason. -->
        <span class="inline-flex" :title="cards[index].trashed ? t('conductor.result.inTrash') : undefined">
          <Button
            size="sm"
            variant="outline"
            class="min-h-7"
            :disabled="cards[index].trashed"
            @click="openWorker(cards[index].w.id)"
          >{{ t('conductor.result.openWorker') }} →</Button>
        </span>
        <span class="inline-flex" :title="cards[index].trashed ? t('conductor.result.inTrash') : undefined">
          <Button
            size="sm"
            variant="outline"
            class="min-h-7"
            :disabled="cards[index].trashed || !cards[index].canSeeFiles"
            @click="openChanged(cards[index].w.id)"
          >{{ t('conductor.result.openChanged') }}</Button>
        </span>
        <span class="inline-flex" :title="cards[index].merge.reason">
          <Button
            size="sm"
            variant="outline"
            class="min-h-7"
            :disabled="cards[index].merge.disabled"
            @click="diffWorkerId = cards[index].w.id"
          >{{ t('conductor.merge.viewDiff') }}</Button>
        </span>
        <span class="inline-flex" :title="cards[index].merge.reason">
          <Button
            size="sm"
            variant="outline"
            class="min-h-7"
            :disabled="cards[index].merge.disabled || busyId === cards[index].w.id"
            @click="mergeWorker(cards[index].w.id)"
          >
            <Spinner v-if="busyId === cards[index].w.id" />
            {{ t('conductor.merge.merge') }}
          </Button>
        </span>
        <!-- The worker's row sits under the conductor's run, the one on screen. -->
        <RoutingRating
          v-if="session.currentRunId.value"
          class="ml-auto"
          :run-id="session.currentRunId.value"
          :worker-run-id="cards[index].w.id"
        />
      </div>
    </template>
    <WorkerDiffDialog
      v-if="session"
      :open="!!diffWorkerId"
      :worker-id="diffWorkerId ?? ''"
      :merge-off-reason="diffMergeOff"
      @close="diffWorkerId = null"
    />
  </WorkerResultCards>
</template>
