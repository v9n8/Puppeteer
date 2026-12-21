<script setup lang="ts">
// The time on the row under a chat turn (MsgActions): when the question was
// sent, or how long the answer took. The label is the value alone, like the
// step durations; the hover names it, with the full date and time (lib/turnTimes).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import type { TurnFooter, TurnSide } from '@/lib/turnActions'
import { answerTime, promptTime } from '@/lib/turnTimes'

const props = defineProps<{
  side: TurnSide
  times: Pick<TurnFooter, 'sentAt' | 'durationMs' | 'endedAt'>
}>()

const { t } = useI18n()

// "Today" is judged when the row is drawn: the label does not tick.
const label = computed(() =>
  props.side === 'question' ? promptTime(props.times.sentAt) : answerTime(props.times.durationMs, props.times.endedAt),
)
const hover = computed(() => {
  const full = label.value?.full
  if (!full) return undefined
  return t(props.side === 'question' ? 'streamLog.turn.sentAt' : 'streamLog.turn.finishedAt', { time: full })
})
</script>

<template>
  <span
    v-if="label"
    class="px-1 text-xs text-muted-foreground tabular-nums whitespace-nowrap"
    :title="hover"
    :aria-label="hover"
  >{{ label.text }}</span>
</template>
