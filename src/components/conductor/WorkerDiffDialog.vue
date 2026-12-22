<script setup lang="ts">
// What a worker's branch would bring into the project (CA-47): its branch and
// base, the changed files with +/−, and the patch tinted by line. The patch is
// plain text on purpose (no side-by-side view); a cut patch says so. "Merge" in
// the footer asks first, then merges into the project's current branch. The
// Compare screen reuses it with its own merge command and label ("Pick this one").
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Button, Modal, Spinner } from '@/components/ui'
import { errorText } from '@/lib/featureGate'
import { shortWorkerId } from '@/lib/workerResults'
import { diffFileStat, diffWarning, patchChunks, type PatchLineKind, type WorkerDiff } from '@/lib/workerMerge'
import { useWorkerMerge, type MergeCommand, type MergeConfirmText } from './useWorkerMerge'

const props = defineProps<{
  open: boolean
  workerId: string
  /** Why "Merge" is off (worker running, in the Trash…); undefined when it is on. */
  mergeOffReason?: string
  /** The merge command; the worker merge when unset. */
  mergeCommand?: MergeCommand
  /** The merge button's label; "Merge" when unset. */
  mergeLabel?: string
  /** The dialog title; "Changes of worker …" when unset. */
  title?: string
  /** The merge confirm's wording for this diff; the worker merge's when unset. */
  mergeConfirm?: (diff: WorkerDiff) => MergeConfirmText
}>()
const emit = defineEmits<{ close: []; merged: [] }>()

const { t } = useI18n()
const { busyId, loadDiff, confirmAndMerge } = useWorkerMerge()

const diff = ref<WorkerDiff | null>(null)
const error = ref('')
const loading = ref(false)
// Drops an answer that comes back after the dialog moved on to another worker.
let seq = 0

async function load() {
  const mine = ++seq
  loading.value = true
  error.value = ''
  try {
    const d = await loadDiff(props.workerId)
    if (mine === seq) diff.value = d
  } catch (e) {
    if (mine === seq) error.value = errorText(e, t)
  } finally {
    if (mine === seq) loading.value = false
  }
}

watch(() => [props.open, props.workerId] as const, ([open]) => {
  diff.value = null
  error.value = ''
  if (open) void load()
}, { immediate: true })

const chunks = computed(() => patchChunks(diff.value?.patch ?? ''))
const warning = computed(() => (diff.value ? diffWarning(diff.value, t) : ''))
const merging = computed(() => busyId.value === props.workerId)

const CHUNK_CLASS: Record<PatchLineKind, string> = {
  meta: 'text-foreground/55 font-semibold',
  hunk: 'text-sky-600 dark:text-sky-400',
  add: 'bg-emerald-500/10 text-emerald-700 dark:bg-emerald-500/5 dark:text-emerald-200/90',
  del: 'bg-red-500/10 text-red-700 dark:bg-red-500/5 dark:text-red-200/90',
  ctx: 'text-foreground/80',
}

async function merge() {
  if (!diff.value) return
  // Merged: the branch now brings nothing, which the reloaded diff shows.
  if (await confirmAndMerge(props.workerId, diff.value, props.mergeCommand, props.mergeConfirm?.(diff.value))) {
    emit('merged')
    await load()
  }
}
</script>

<template>
  <Modal
    :open="open"
    size="2xl"
    scroll-body
    :title="title ?? t('conductor.merge.dialogTitle', { id: shortWorkerId(workerId) })"
    @close="emit('close')"
  >
    <div class="flex flex-col gap-3 px-4 py-3 text-[13px]">
      <div v-if="loading" class="flex items-center gap-2 text-muted-foreground">
        <Spinner />
        <span>{{ t('conductor.merge.loading') }}</span>
      </div>
      <Banner v-else-if="error" tone="destructive">{{ error }}</Banner>
      <template v-else-if="diff">
        <div class="min-w-0 text-foreground/70 [overflow-wrap:anywhere]">
          {{ t('conductor.merge.branchLine', { branch: diff.branch, base: diff.base.slice(0, 7) }) }}
        </div>
        <p v-if="diff.files.length === 0" class="text-muted-foreground">{{ t('conductor.merge.noChanges') }}</p>
        <template v-else>
          <Banner v-if="warning">{{ warning }}</Banner>
          <ul class="flex flex-col rounded-lg border border-border">
            <li
              v-for="f in diff.files"
              :key="f.path"
              class="flex items-center gap-3 border-b border-border px-3 py-1 last:border-b-0"
            >
              <span class="min-w-0 flex-1 font-mono text-xs [overflow-wrap:anywhere]">{{ f.path }}</span>
              <span
                class="shrink-0 font-mono text-xs text-foreground/60"
                :title="f.added === null ? t('conductor.merge.binary') : undefined"
              >{{ diffFileStat(f) }}</span>
            </li>
          </ul>
          <pre
            class="overflow-x-auto rounded-lg border border-border bg-muted/30 py-2 font-mono text-xs leading-relaxed"
          ><span v-for="(c, i) in chunks" :key="i" class="block px-3" :class="CHUNK_CLASS[c.kind]">{{ c.text }}</span></pre>
        </template>
      </template>
    </div>
    <template #footer>
      <Button variant="outline" @click="emit('close')">{{ t('common.close') }}</Button>
      <!-- A disabled Button takes no hover, so the wrapper carries the reason. -->
      <span v-if="diff && diff.files.length > 0" class="inline-flex" :title="mergeOffReason">
        <Button :disabled="!!mergeOffReason || merging" @click="merge">
          <Spinner v-if="merging" />
          {{ mergeLabel ?? t('conductor.merge.merge') }}
        </Button>
      </span>
    </template>
  </Modal>
</template>
