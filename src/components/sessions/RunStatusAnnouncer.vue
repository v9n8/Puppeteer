<script setup lang="ts">
// A visually hidden live region telling screen readers how the run on screen
// changes: started, waiting for approval or an answer, finished, failed,
// stopped, message queued (lib/runAnnounce). Never streamed text.
//
// Only the focused, visible window speaks, so the main window and a pop-out on
// the same run do not read every line twice.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { announceFor, createAnnounceGate, runPhase, type AnnounceSnapshot } from '@/lib/runAnnounce'
import { announce, clearAnnouncement } from '@/lib/liveAnnounce'
import { useMessageQueueStore } from '@/stores/messageQueue'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { currentRunId, currentStatus, session } = useRunSession()
const queue = useMessageQueueStore()

const snapshot = computed<AnnounceSnapshot>(() => {
  const runId = currentRunId.value
  return {
    runId,
    phase: runPhase({ runStatus: currentStatus.value, pendingTool: session.value?.permissionQueue[0]?.tool_name ?? null }),
    queued: runId ? queue.get(runId).items.length : 0,
  }
})

const message = ref('')
const pass = createAnnounceGate()

watch(snapshot, (next, prev) => {
  const kind = announceFor(prev ?? null, next)
  if (!kind || document.visibilityState !== 'visible' || !document.hasFocus()) return
  if (!pass(kind, Date.now())) return
  // A new line is set at once; the same line again is emptied and set after a
  // short pause (lib/liveAnnounce), so it is re-read.
  announce(message, t(`streamLog.announce.${kind}`))
})
onBeforeUnmount(() => clearAnnouncement(message))
</script>

<template>
  <div class="sr-only" role="status" aria-live="polite" aria-atomic="true">{{ message }}</div>
</template>
