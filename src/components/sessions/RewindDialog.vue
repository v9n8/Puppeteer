<script setup lang="ts">
// Confirm "Rewind to here" (backend: runs::rewind). Nothing changes until the
// user confirms; then only the conversation goes back, files are never touched.
// When the conversation cannot go back the dialog says why and cannot confirm.
// The rewind is refused if the log changed since this preview.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Button, Modal } from '@/components/ui'
import { useRunsStore, type RewindOutcome, type RewindPreview } from '@/stores/runs'
import { rewindErrorMessage } from '@/lib/editResend'

const props = defineProps<{
  runId: string | null
  /** The turn to go back to; null = closed. */
  turn: number | null
}>()
const emit = defineEmits<{ close: []; done: [outcome: RewindOutcome] }>()

const { t } = useI18n()
const runs = useRunsStore()

const preview = ref<RewindPreview | null>(null)
const error = ref<string | null>(null)
const busy = ref(false)

async function load() {
  const { runId, turn } = props
  preview.value = null
  if (!runId || turn === null) return
  try {
    const p = await runs.previewRewind(runId, turn)
    if (props.runId === runId && props.turn === turn) preview.value = p
  } catch (e) {
    if (props.runId === runId && props.turn === turn) error.value = rewindErrorMessage(e, t)
  }
}

watch(
  () => [props.runId, props.turn] as const,
  () => {
    error.value = null
    void load()
  },
  { immediate: true },
)

async function confirm() {
  const { runId, turn } = props
  const p = preview.value
  if (!runId || turn === null || !p || !p.conversation || busy.value) return
  busy.value = true
  error.value = null
  try {
    emit('done', await runs.rewindRun(runId, turn, p.fingerprint))
  } catch (e) {
    error.value = rewindErrorMessage(e, t)
    // The log changed since the preview: show what a rewind would do now.
    if (String(e).startsWith('log_changed')) await load()
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Modal :open="!!runId && turn !== null" :title="t('run.rewind.title')" size="md" scroll-body @close="busy || emit('close')">
    <div class="space-y-3 px-4 py-4 text-sm">
      <p v-if="!preview && !error" class="text-muted-foreground">{{ t('run.rewind.loading') }}</p>
      <template v-if="preview">
        <p v-if="preview.conversation">{{ t('run.rewind.conversation') }}</p>
        <p v-else class="text-warning">
          {{ t('run.rewind.cannot', { reason: t(`run.rewind.reason.${preview.conversation_reason ?? 'not_in_log'}`) }) }}
        </p>
        <p v-if="preview.conversation && preview.fresh" class="text-warning">{{ t('run.rewind.fresh') }}</p>
        <p class="text-muted-foreground">{{ t('run.rewind.filesKept') }}</p>
      </template>
      <Banner v-if="error" tone="destructive" live>{{ error }}</Banner>
    </div>
    <template #footer>
      <Button variant="ghost" :disabled="busy" @click="emit('close')">{{ t('common.cancel') }}</Button>
      <Button variant="destructive" :disabled="!preview || !preview.conversation || busy" @click="confirm">{{ t('run.rewind.confirm') }}</Button>
    </template>
  </Modal>
</template>
