<script setup lang="ts">
// The workers that just finished a turn, as one result card each, in the
// conductor's conversation (V3-30). The nudge the conductor got is one click
// away. This part only displays, so the phone controller (no Tauri, no stores)
// renders it as is; the desktop wraps it (WorkerResultCardsDesktop.vue) to add
// the numbers of edited files and the buttons through the `actions` slot.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronRight, Network } from 'lucide-vue-next'
import { runStatusColorClass } from '@/lib/runDisplay'
import { cardStatus, shortWorkerId, workerResultLine, workerRetriedLine, type WorkerEdits, type WorkerResult } from '@/lib/workerResults'

const props = defineProps<{
  workers: WorkerResult[]
  /** The message the conductor received after these cards. */
  nudge?: string
  /** Edited files per worker id; without them the line leaves out "Edited N files". */
  edits?: Record<string, WorkerEdits>
}>()
defineSlots<{
  /** Under one card: its buttons. */
  actions?: (props: { worker: WorkerResult; index: number }) => unknown
  /** After the cards: a dialog the buttons open. */
  default?: () => unknown
}>()

const { t } = useI18n()
const showNudge = ref(false)

const cards = computed(() => props.workers.map((w) => ({
  w,
  line: workerResultLine(w, props.edits?.[w.id] ?? null, t),
  retried: workerRetriedLine(w, t),
  status: cardStatus(w.status),
})))
</script>

<template>
  <div class="my-1.5 flex flex-col gap-2">
    <div
      v-for="(c, i) in cards"
      :key="c.w.id"
      class="rounded-[10px] border border-border bg-background px-3 py-2.5 text-xs"
    >
      <div class="flex flex-wrap items-center gap-x-2 gap-y-1">
        <Network class="h-4 w-4 shrink-0 text-foreground/60" />
        <span class="font-medium text-foreground">{{ t('conductor.result.title') }}</span>
        <span class="min-w-0 break-words text-foreground/70">
          <span class="font-mono">{{ shortWorkerId(c.w.id) }}</span><template v-if="c.w.title"> · {{ c.w.title }}</template>
        </span>
        <span class="ml-auto shrink-0 font-medium" :class="runStatusColorClass(c.status.color)">
          {{ t(`conductor.result.status.${c.status.label}`) }}
        </span>
      </div>
      <div v-if="c.line" class="mt-1 min-w-0 text-muted-foreground [overflow-wrap:anywhere]">{{ c.line }}</div>
      <div v-if="c.retried" class="mt-1 min-w-0 text-muted-foreground [overflow-wrap:anywhere]">{{ c.retried }}</div>
      <slot name="actions" :worker="c.w" :index="i" />
    </div>
    <div v-if="nudge" class="text-xs text-muted-foreground">
      <button
        class="inline-flex min-h-7 items-center gap-1 hover:text-foreground focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring"
        @click="showNudge = !showNudge"
      >
        <ChevronRight class="h-3 w-3 transition-transform" :class="{ 'rotate-90': showNudge }" />
        {{ t('conductor.result.nudge') }}
      </button>
      <!-- The nudge carries the workers' reports (up to ~8,000 chars), so it scrolls in place. -->
      <div v-if="showNudge" class="mt-1 min-w-0 [overflow-wrap:anywhere] whitespace-pre-wrap max-h-[28rem] overflow-y-auto rounded-lg border border-border bg-muted/40 px-3 py-2.5 leading-relaxed">{{ nudge }}</div>
    </div>
    <slot />
  </div>
</template>
