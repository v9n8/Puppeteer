<script setup lang="ts">
// One background task in the turn status bar's list (BG-03, CA-28): its kind
// and description, how long it has run (from when the app first saw it, so a
// reload keeps the count), what it is doing now when the engine reports it
// (`task_progress`: last tool, tool count), and a Stop. The Stop itself is the
// bar's (`stopTask`): this only asks for it.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Hourglass, Loader2, Square } from 'lucide-vue-next'
import { elapsedLabel, taskLabel, type BgTask } from '@/lib/backgroundTasks'
import type { TaskProgress } from '@/lib/streamEvents'

const props = defineProps<{
  task: BgTask
  /** The latest progress of the call that started it (lib/bgTaskProgress), if any. */
  progress?: TaskProgress
  /** Epoch ms of the bar's 1 s clock. */
  now: number
  stopping: boolean
}>()
defineEmits<{ stop: [] }>()
const { t } = useI18n()

const elapsed = computed(() =>
  props.task.startedAt !== undefined ? t('run.turnStatus.bgElapsed', { time: elapsedLabel(props.task.startedAt, props.now) }) : '',
)
const step = computed(() => {
  const p = props.progress
  if (!p || p.done) return ''
  const parts: string[] = []
  if (p.lastTool) parts.push(p.lastTool)
  if (p.toolUses) parts.push(t('streamLog.taskTools', p.toolUses))
  return parts.join(' · ')
})
</script>

<template>
  <li class="flex min-h-7 min-w-0 items-center gap-2 text-2xs">
    <Hourglass class="h-3.5 w-3.5 shrink-0 text-primary" :stroke-width="2" />
    <span class="w-20 shrink-0 truncate text-foreground/70">{{ task.subagentType || task.taskType }}</span>
    <code class="min-w-0 flex-1 truncate font-mono text-foreground/60" :title="task.description">{{ taskLabel(task) }}</code>
    <span v-if="elapsed" class="shrink-0 font-mono tabular-nums text-foreground/50" :title="t('run.turnStatus.bgElapsedTitle')">{{ elapsed }}</span>
    <span v-if="step" class="max-w-[40%] shrink-0 truncate font-mono text-foreground/50" :title="t('run.turnStatus.bgStepTitle')">· {{ step }}</span>
    <button
      type="button"
      class="inline-flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded border border-border px-2 text-foreground/80 hover:bg-muted disabled:cursor-default disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :disabled="stopping"
      :title="t('run.turnStatus.stopTaskTitle')"
      @click="$emit('stop')"
    >
      <Loader2 v-if="stopping" class="h-3 w-3 animate-spin" :stroke-width="2" />
      <Square v-else class="h-3 w-3" :stroke-width="2" fill="currentColor" />
      {{ t('run.turnStatus.stopTask') }}
    </button>
  </li>
</template>
