<script setup lang="ts">
// The one-line pointer left where a background subagent's latest late work
// arrives (lib/subagentGroups `lateAt`, one per card): the work itself shows in
// the Agent card, which sits in an earlier turn that is likely folded, so
// without this line nothing here would tell that the agent is still busy. It
// says what the agent is doing (lib/taskActivity) or how it ended. A click
// opens the agent in the agents panel when the view has one (`canOpen`), else
// jumps to the card; the arrow always jumps. In RunView it follows the agents
// panel's row (useRunSubagents): one quiet for a while stops pulsing and says
// how long (lib/subagentQuiet), as the row does — read from the session, not a
// StreamLog prop, so the log needs no change (UX-114).
// Not part of the ⌘F text (`search-skip`): the card holds the real steps.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Bot, CornerLeftUp } from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import { latestSubagentTool, subagentStepCount } from '@/lib/subagentGroups'
import { taskDoing } from '@/lib/taskActivity'
import { formatRunningDuration } from '@/lib/runningDuration'
import { useRunSessionOptional } from './runSessionContext'

const props = defineProps<{
  entries: readonly StreamEntry[]
  /** Index of the Agent card the late work belongs to. */
  card: number
  /** Indices of every entry its subagent wrote, ascending. */
  children: readonly number[]
  /** The view has an agents panel: a click opens the agent there. */
  canOpen?: boolean
}>()
const emit = defineEmits<{ jump: []; open: [key: string] }>()
const { t } = useI18n()
const session = useRunSessionOptional()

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
const quietMs = computed(() => {
  const id = agent.value?.id
  return running.value && id ? session?.subagents.value.find((row) => row.key === id)?.quietMs : undefined
})
const label = computed(() => {
  const task = agent.value?.task
  const vars = { name: name.value, steps: t('streamLog.activity.steps', subagentStepCount(props.entries, props.children)) }
  if (running.value) {
    const doing = taskDoing(task)?.text || latestSubagentTool(props.entries, props.children)
    const line = doing ? t('streamLog.subagent.lateDoing', { ...vars, doing }) : t('streamLog.subagent.lateRunning', vars)
    return quietMs.value ? `${t('agents.quietFor', { time: formatRunningDuration(quietMs.value) })} · ${line}` : line
  }
  if (task?.status === 'failed') return t('streamLog.subagent.lateFailed', vars)
  if (task?.status === 'stopped') return t('streamLog.subagent.lateStopped', vars)
  return t('streamLog.subagent.lateDone', vars)
})
function onClick() {
  if (props.canOpen && agent.value) emit('open', agent.value.id)
  else emit('jump')
}
</script>

<template>
  <div class="search-skip my-1 flex w-fit max-w-full min-w-0 items-center gap-1.5 text-2xs text-muted-foreground">
    <button
      type="button"
      class="flex min-w-0 items-center gap-1.5 hover:text-foreground transition-colors cursor-pointer"
      :title="canOpen ? t('streamLog.subagent.open') : t('streamLog.subagent.jump')"
      @click="onClick"
    >
      <Bot class="h-3 w-3 shrink-0 text-tag-violet" aria-hidden="true" />
      <span class="min-w-0 truncate" :class="quietMs ? 'text-warning' : { 'animate-pulse': running }">{{ label }}</span>
    </button>
    <button
      type="button"
      class="shrink-0 hover:text-foreground transition-colors cursor-pointer"
      :title="t('streamLog.subagent.jump')"
      :aria-label="t('streamLog.subagent.jump')"
      @click="$emit('jump')"
    >
      <CornerLeftUp class="h-3 w-3" aria-hidden="true" />
    </button>
  </div>
</template>
