<script setup lang="ts">
// One line in the run log for a `TaskCreate` / `TaskUpdate` call (UX-101): the
// change and the task's subject, not the call's raw JSON. A `TaskUpdate` names
// its task by id only, so the subject comes from the calls before it in the log.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CheckCircle2, CircleDot, ListPlus, ListTodo, Trash2 } from 'lucide-vue-next'
import { taskSubjects, taskUpdateView, type TaskEntry } from '@/lib/taskChecklist'
import { toolStyle } from '@/lib/toolStyle'

const props = defineProps<{
  entry: { name: string; input: unknown; result?: { content: string; is_error: boolean } }
  entries: readonly TaskEntry[]
}>()
const { t } = useI18n()

const isCreate = computed(() => props.entry.name.toLowerCase() === 'taskcreate')
const view = computed(() => {
  if (isCreate.value) {
    const subject = (props.entry.input as { subject?: unknown } | null)?.subject
    return { action: 'created' as const, subject: typeof subject === 'string' ? subject.replace(/\s+/g, ' ').trim() : '' }
  }
  return taskUpdateView(props.entry.input, taskSubjects(props.entries))
})
const icon = computed(() => ({ created: ListPlus, completed: CheckCircle2, started: CircleDot, deleted: Trash2, updated: ListTodo })[view.value.action])
const failed = computed(() => props.entry.result?.is_error === true)
</script>

<template>
  <div
    class="rounded-lg border border-l-[3px] bg-card/80 shadow-sm shadow-black/20 px-3 py-1.5 flex items-center gap-2 min-w-0"
    :class="failed ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
    :title="failed ? entry.result?.content : undefined"
  >
    <component
      :is="icon"
      class="h-3.5 w-3.5 shrink-0"
      :class="view.action === 'completed' ? 'text-success' : view.action === 'started' ? 'text-warning' : 'text-muted-foreground'"
      aria-hidden="true"
    />
    <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t(`streamLog.taskTool.${view.action}`) }}</span>
    <span
      class="text-xs min-w-0 truncate"
      :class="view.action === 'completed' || view.action === 'deleted' ? 'line-through text-foreground/45' : 'text-foreground/75'"
    >{{ view.subject }}</span>
    <span v-if="failed" class="text-2xs text-destructive shrink-0">{{ t('streamLog.taskTool.failed') }}</span>
  </div>
</template>
