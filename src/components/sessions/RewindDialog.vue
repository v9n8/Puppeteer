<script setup lang="ts">
// Confirm "Rewind to here" (backend: runs::rewind). Nothing happens until the
// user has seen what the files and the conversation go back to, and every file
// the restore overwrites or deletes — those edited after the session stopped
// first and flagged, since their edits are lost. The rewind is refused if the
// files change after this list was made. An edited message's Send (UX-30)
// confirms here too, before the edit goes out. While another session runs in
// the same folder the rewind is refused: the dialog names it from the start.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit as emitEvent } from '@tauri-apps/api/event'
import { AlertTriangle } from 'lucide-vue-next'
import { Banner, Button, Modal } from '@/components/ui'
import { useRunsStore, type RewindOutcome, type RewindPreview } from '@/stores/runs'
import { busyRunLabel, busyRunsOfError, busyRunsShown, rewindErrorMessage, type BusyRun } from '@/lib/rewindBusy'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'
import { focusSessionWindow } from '@/lib/sessionWindow'
import { IS_SESSION_WINDOW } from '@/lib/windowMode'

const props = defineProps<{
  runId: string | null
  /** The snapshot turn to go back to; null = closed. */
  turn: number | null
  /** The rewind of an edited message's Send: the edit is sent once it is done. */
  editResend?: boolean
}>()
const emit = defineEmits<{ close: []; done: [outcome: RewindOutcome] }>()

const { t } = useI18n()
const runs = useRunsStore()

const preview = ref<RewindPreview | null>(null)
const error = ref<string | null>(null)
const busy = ref(false)
/** Sessions running in the same folder: null = none; [] = some, names unknown. */
const blockers = ref<BusyRun[] | null>(null)
const shownBlockers = computed(() => busyRunsShown(blockers.value ?? []))

function errorText(e: unknown): string {
  return rewindErrorMessage(e, t)
}

async function load() {
  const { runId, turn } = props
  preview.value = null
  blockers.value = null
  if (!runId || turn === null) return
  try {
    const p = await runs.previewRewind(runId, turn)
    if (props.runId === runId && props.turn === turn) {
      preview.value = p
      blockers.value = p.busy_runs.length ? p.busy_runs : null
    }
  } catch (e) {
    if (props.runId === runId && props.turn === turn) error.value = errorText(e)
  }
}

/** "Check again", once the other session was stopped. */
async function recheck() {
  error.value = null
  await load()
}

async function openBlocker(r: BusyRun) {
  if (!r.project_id || busy.value) return
  if (await focusSessionWindow(r.id)) return
  // The main window would show it in this very view, under this dialog.
  if (!IS_SESSION_WINDOW) emit('close')
  await emitEvent(WINDOW_OPEN_RUN, { projectId: r.project_id, runId: r.id } satisfies WindowOpenRun).catch((e) =>
    console.error('[RewindDialog] cannot open the session', r.id, e),
  )
}

watch(
  () => [props.runId, props.turn] as const,
  () => {
    error.value = null
    void load()
  },
  { immediate: true },
)

const changes = computed(() =>
  [...(preview.value?.files.changes ?? [])].sort((a, b) => Number(b.outside) - Number(a.outside)),
)
const outsideCount = computed(() => changes.value.filter((c) => c.outside).length)
const when = computed(() => {
  const at = preview.value?.created_at
  return at ? formatDateTime(at) : ''
})

async function confirm() {
  const { runId, turn } = props
  const p = preview.value
  if (!runId || turn === null || !p || busy.value) return
  busy.value = true
  error.value = null
  try {
    emit('done', await runs.rewindRun(runId, turn, p.fingerprint))
  } catch (e) {
    // Another session started in the folder since the list was made.
    const named = busyRunsOfError(e)
    if (named) {
      blockers.value = named
      return
    }
    error.value = errorText(e)
    // The list no longer matches the folder: show the current one.
    if (String(e).startsWith('files_changed')) await load()
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Modal
    :open="!!runId && turn !== null"
    :title="t(editResend ? 'run.editResend.confirmTitle' : 'run.rewind.title')"
    size="md"
    scroll-body
    @close="busy || emit('close')"
  >
    <div class="space-y-3 px-4 py-4 text-sm">
      <p v-if="editResend">{{ t('run.editResend.confirmNote') }}</p>
      <Banner v-if="blockers" tone="warning" live>
        <div class="space-y-1">
          <i18n-t v-if="blockers.length" keypath="run.rewind.errors.folder_busy" tag="p">
            <template #sessions>
              <template v-for="(r, i) in shownBlockers.shown" :key="r.id">
                <template v-if="i > 0">, </template>
                <button
                  v-if="r.project_id"
                  type="button"
                  class="cursor-pointer rounded-sm font-medium underline underline-offset-2 hover:text-primary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  @click="openBlocker(r)"
                >{{ busyRunLabel(r, t) }}</button>
                <span v-else class="font-medium">{{ busyRunLabel(r, t) }}</span>
              </template>
              <template v-if="shownBlockers.more"> {{ t('run.rewind.busyMore', { n: shownBlockers.more }) }}</template>
            </template>
          </i18n-t>
          <p v-else>{{ t('run.rewind.busyUnnamed') }}</p>
          <p class="text-muted-foreground">{{ t('run.rewind.busyWhy') }}</p>
        </div>
        <template #actions>
          <Button size="xs" variant="outline" :disabled="!preview || busy" @click="recheck">{{ t('run.rewind.recheck') }}</Button>
        </template>
      </Banner>
      <p v-if="!preview && !error" class="text-muted-foreground">{{ t('run.rewind.loading') }}</p>
      <template v-if="preview">
        <p>{{ t('run.rewind.filesAt', { when }) }}</p>
        <p :class="preview.conversation ? 'text-muted-foreground' : 'text-warning'">
          {{
            preview.conversation
              ? t('run.rewind.conversation')
              : t('run.rewind.filesOnly', { reason: t(`run.rewind.reason.${preview.conversation_reason ?? 'engine'}`) })
          }}
        </p>
        <template v-if="changes.length">
          <p class="font-medium">{{ t('run.rewind.changes', { n: changes.length }, changes.length) }}</p>
          <p v-if="outsideCount" class="flex items-start gap-1.5 text-destructive">
            <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
            {{ t('run.rewind.outsideNote') }}
          </p>
          <ul class="max-h-64 overflow-auto rounded-md border border-border font-mono text-xs">
            <li v-for="c in changes" :key="c.path" class="flex items-center gap-2 px-2 py-1">
              <span class="w-16 shrink-0 text-muted-foreground">{{ t(`run.rewind.change.${c.change}`) }}</span>
              <span class="min-w-0 truncate" :class="{ 'text-destructive': c.outside }" :title="c.path">{{ c.path }}</span>
              <span v-if="c.outside" class="ml-auto shrink-0 font-sans text-destructive">{{ t('run.rewind.outside') }}</span>
            </li>
          </ul>
        </template>
        <p v-else class="text-muted-foreground">{{ t('run.rewind.noChanges') }}</p>
        <p v-if="preview.files.kept.length" class="text-xs text-muted-foreground">
          {{ t('run.rewind.kept', { files: preview.files.kept.join(', ') }) }}
        </p>
      </template>
      <p v-if="error" class="text-destructive">{{ error }}</p>
    </div>
    <template #footer>
      <Button variant="outline" :disabled="busy" @click="emit('close')">{{ t('common.cancel') }}</Button>
      <Button variant="destructive" :disabled="!preview || busy || !!blockers" @click="confirm">{{ t(editResend ? 'run.editResend.confirm' : 'run.rewind.confirm') }}</Button>
    </template>
  </Modal>
</template>
