<script setup lang="ts">
// "Hooks off" chip of the session info bar: the Claude sidecar turns the user's
// own hooks off (they could call an MCP tool past the guard) and logs a notice
// at each CLI start. The log shows that notice once; this chip keeps saying it,
// for the viewed session once its log showed the notice (lib/hooksOffNotice).
// With the user's command hooks on, the partial notice gives its own label.
// A Codex session never logs it, so never shows the chip.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { WebhookOff } from 'lucide-vue-next'
import { hooksOffKind, hooksOffSeenRun, type HooksNoticeKind } from '@/lib/hooksOffNotice'
import { INFO_CHIP } from './infoBarStyle'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { currentRunId, historyEntries, liveEntries, isViewingHistory } = useRunSession()

const paneEntries = () => (isViewingHistory.value ? historyEntries.value : liveEntries.value)
// The scan reruns as entries stream in; the watch below fires only when the run
// changes or the notice comes or goes.
const paneKind = computed(() => hooksOffKind(paneEntries()))
const seenRun = ref<string | null>(null)
// Kept like `seenRun` while the notice is paged out.
const seenKind = ref<HooksNoticeKind>('full')
watch(
  [currentRunId, paneKind],
  ([id, kind]) => {
    seenRun.value = hooksOffSeenRun(seenRun.value, id, paneEntries())
    if (kind) seenKind.value = kind
  },
  { immediate: true },
)
const shown = computed(() => !!seenRun.value && seenRun.value === currentRunId.value)
const partial = computed(() => seenKind.value === 'partial')
const tip = computed(() => t(partial.value ? 'run.infoBar.hooksOff.partialTitle' : 'run.infoBar.hooksOff.title'))
</script>

<template>
  <span
    v-if="shown"
    role="note"
    tabindex="0"
    :class="INFO_CHIP"
    class="cursor-default"
    :title="tip"
    :aria-label="tip"
  >
    <WebhookOff class="h-3.5 w-3.5 shrink-0" />
    {{ t(partial ? 'run.infoBar.hooksOff.partialLabel' : 'run.infoBar.hooksOff.label') }}
  </span>
</template>
