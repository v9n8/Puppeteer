<script setup lang="ts">
// TR-07: suggests `/compact` once a large Claude session's prompt cache has
// expired. Only a suggestion: `/compact` is sent on a click, through the same
// path as a typed slash command, never by itself. Rules and the dismissal
// memory: lib/cacheExpiry.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { TimerOff, X } from 'lucide-vue-next'
import { Button, InfoTip } from '@/components/ui'
import { formatTokensShort } from '@/lib/contextLimits'
import {
  cacheAnchorAt, cacheChipDismissedAt, cacheState, dismissCacheChip, shouldShowCacheChip,
} from '@/lib/cacheExpiry'
import { visibleInterval } from '@/lib/visibleInterval'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const {
  currentRunId, currentRun, currentStatus, contextTokens, contextStale, cacheTtlMs, sendSlashCommand,
  sendingFollowUp, session,
} = useRunSession()

// The turn's end, else the last activity: marks the turn a dismissal belongs to.
const turnEndAt = computed(() => currentRun.value?.finished_at ?? currentRun.value?.last_activity_at ?? null)
// The cache runs from the last main-thread request the live session saw, else
// from the turn's end (no per-message time is stored in the log).
const lastRequestAt = computed(() => cacheAnchorAt(session.value?.lastRequestAt, turnEndAt.value))

const now = ref(Date.now())
let stopTick: (() => void) | null = null
onMounted(() => { stopTick = visibleInterval(() => { now.value = Date.now() }, 30_000) })
onBeforeUnmount(() => stopTick?.())

const dismissedTurn = ref<string | null>(null)
watch(currentRunId, (id) => { dismissedTurn.value = id ? cacheChipDismissedAt(id) : null }, { immediate: true })

const visible = computed(() => shouldShowCacheChip({
  engine: currentRun.value?.engine,
  running: currentStatus.value === 'running' || sendingFollowUp.value,
  contextTokens: contextTokens.value,
  contextStale: contextStale.value,
  state: cacheState(cacheTtlMs.value, lastRequestAt.value, now.value),
  dismissedTurn: dismissedTurn.value,
  turnMarker: turnEndAt.value,
}))
const tokens = computed(() => formatTokensShort(contextTokens.value))

function compact() {
  sendSlashCommand('/compact')
}

function dismiss() {
  const id = currentRunId.value
  const marker = turnEndAt.value
  if (!id || !marker) return
  dismissCacheChip(id, marker)
  dismissedTurn.value = marker
}
</script>

<template>
  <span
    v-if="visible"
    class="inline-flex h-7 min-w-0 items-center gap-1 rounded-sm border border-input bg-card pl-2 pr-0.5 text-2xs text-foreground"
    :title="t('cacheExpiry.body', { tokens })"
  >
    <TimerOff class="h-3 w-3 shrink-0 text-muted-foreground" />
    <span class="truncate">{{ t('cacheExpiry.title', { tokens }) }}</span>
    <!-- The whole honest text, reachable by tap and keyboard too, not only on hover. -->
    <InfoTip :text="t('cacheExpiry.body', { tokens })" />
    <Button
      variant="ghost"
      size="xs"
      class="h-6 px-1.5 font-normal"
      :title="t('cacheExpiry.body', { tokens })"
      @click="compact"
    >
      {{ t('cacheExpiry.compact') }}
    </Button>
    <Button
      variant="ghost"
      size="xs"
      class="h-6 w-6 p-0 text-muted-foreground"
      :aria-label="t('cacheExpiry.dismiss')"
      :title="t('cacheExpiry.dismiss')"
      @click="dismiss"
    >
      <X class="h-3 w-3" />
    </Button>
  </span>
</template>
