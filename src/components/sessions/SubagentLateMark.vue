<script setup lang="ts">
// The one-line pointer left where a background subagent's late work arrives
// (lib/subagentGroups `lateAt`): the work itself shows in the Agent card, which
// sits in an earlier turn that is likely folded, so without this line nothing
// here would tell that the agent is still busy. A click jumps to the card.
// Not part of the ⌘F text (`search-skip`): the card holds the real steps.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Bot, CornerLeftUp } from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import { subagentStepCount } from '@/lib/subagentGroups'

const props = defineProps<{
  entries: readonly StreamEntry[]
  /** Index of the Agent card the late work belongs to. */
  card: number
  /** Indices of every entry its subagent wrote, ascending. */
  children: readonly number[]
}>()
defineEmits<{ jump: [] }>()
const { t } = useI18n()

const agent = computed(() => {
  const e = props.entries[props.card]
  return e?.kind === 'tool' ? e : undefined
})
const name = computed(() => {
  const input = agent.value?.input
  const o = input && typeof input === 'object' ? (input as Record<string, unknown>) : {}
  const pick = (v: unknown) => (typeof v === 'string' ? v.trim() : '')
  return pick(o.description) || pick(o.subagent_type) || t('streamLog.agent')
})
const running = computed(() => !!agent.value?.task && !agent.value.task.done)
const label = computed(() =>
  t(running.value ? 'streamLog.subagent.lateRunning' : 'streamLog.subagent.lateDone', {
    name: name.value,
    steps: t('streamLog.activity.steps', subagentStepCount(props.entries, props.children)),
  }),
)
</script>

<template>
  <button
    type="button"
    class="search-skip my-1 flex w-fit max-w-full min-w-0 items-center gap-1.5 text-2xs text-foreground/50 hover:text-foreground transition-colors cursor-pointer"
    :title="t('streamLog.subagent.jump')"
    @click="$emit('jump')"
  >
    <Bot class="h-3 w-3 shrink-0 text-fuchsia-400" :stroke-width="1.75" aria-hidden="true" />
    <span class="min-w-0 truncate" :class="{ 'animate-pulse': running }">{{ label }}</span>
    <CornerLeftUp class="h-3 w-3 shrink-0" :stroke-width="1.75" aria-hidden="true" />
  </button>
</template>
