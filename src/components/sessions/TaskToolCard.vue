<script setup lang="ts">
// One line in the run log for a call of Claude Code's task tools, not the call's
// raw JSON: `TaskCreate` / `TaskUpdate` (UX-101) say the change and the task's
// subject; `TaskList` / `TaskGet` (UX-108) say what was read and open to its
// result. A call names its task by id only, so the subject comes from the calls
// before it in the log.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CheckCircle2, ChevronRight, Circle, CircleDot, Eye, ListChecks, ListPlus, ListTodo, Trash2 } from 'lucide-vue-next'
import { taskSubjects, taskUpdateView, type TaskEntry } from '@/lib/taskChecklist'
import { parseTaskList } from '@/lib/taskToolCard'
import { toolStyle } from '@/lib/toolStyle'

const props = defineProps<{
  entry: { name: string; input: unknown; result?: { content: string; is_error: boolean } }
  entries: readonly TaskEntry[]
}>()
const { t } = useI18n()

const name = computed(() => props.entry.name.toLowerCase())
const taskId = computed(() => String((props.entry.input as { taskId?: unknown } | null)?.taskId ?? ''))
const view = computed(() => {
  if (name.value === 'taskcreate') {
    const subject = (props.entry.input as { subject?: unknown } | null)?.subject
    return { action: 'created' as const, subject: typeof subject === 'string' ? subject.replace(/\s+/g, ' ').trim() : '' }
  }
  if (name.value === 'tasklist') return { action: 'list' as const, subject: '' }
  if (name.value === 'taskget') {
    return { action: 'get' as const, subject: taskSubjects(props.entries).get(taskId.value) || `#${taskId.value}` }
  }
  return taskUpdateView(props.entry.input, taskSubjects(props.entries))
})
const icon = computed(() => ({
  created: ListPlus, completed: CheckCircle2, started: CircleDot, deleted: Trash2, updated: ListTodo, list: ListChecks, get: Eye,
})[view.value.action])
const failed = computed(() => props.entry.result?.is_error === true)

const rows = computed(() => (view.value.action === 'list' && props.entry.result && !failed.value ? parseTaskList(props.entry.result.content) : []))
const done = computed(() => rows.value.filter((r) => r.status === 'completed').length)
// What opens on a click: the listed tasks, or the text TaskGet / an odd TaskList returned.
const body = computed(() => {
  const content = props.entry.result?.content ?? ''
  if (rows.value.length) return 'rows'
  return (view.value.action === 'list' || view.value.action === 'get') && content.trim() && !failed.value ? 'text' : null
})
const open = ref(false)
</script>

<template>
  <div
    class="rounded-lg border border-l-[3px] bg-card/80 shadow-sm shadow-black/20 overflow-hidden min-w-0"
    :class="failed ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
    :title="failed ? entry.result?.content : undefined"
  >
    <component
      :is="body ? 'button' : 'div'"
      class="w-full px-3 py-1.5 flex items-center gap-2 min-w-0 text-left"
      :class="body ? 'hover:bg-foreground/[0.07] transition-colors cursor-pointer' : ''"
      :aria-expanded="body ? open : undefined"
      @click="body && (open = !open)"
    >
      <ChevronRight v-if="body" class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" aria-hidden="true" />
      <component
        :is="icon"
        class="h-3.5 w-3.5 shrink-0"
        :class="view.action === 'completed' ? 'text-success' : view.action === 'started' ? 'text-warning' : 'text-muted-foreground'"
        aria-hidden="true"
      />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t(`streamLog.taskTool.${view.action}`) }}</span>
      <span v-if="view.action === 'list' && rows.length" class="text-2xs text-foreground/50 tabular-nums shrink-0">{{ done }}/{{ rows.length }}</span>
      <span
        v-else
        class="text-xs min-w-0 truncate"
        :class="view.action === 'completed' || view.action === 'deleted' ? 'line-through text-foreground/45' : 'text-foreground/75'"
      >{{ view.subject }}</span>
      <span v-if="failed" class="text-2xs text-destructive shrink-0">{{ t('streamLog.taskTool.failed') }}</span>
    </component>
    <div v-if="open && body === 'rows'" class="border-t border-border px-3 py-2 space-y-1">
      <div v-for="row in rows" :key="row.id" class="flex items-start gap-2 text-xs">
        <CheckCircle2 v-if="row.status === 'completed'" class="h-3.5 w-3.5 mt-0.5 shrink-0 text-success" aria-hidden="true" />
        <CircleDot v-else-if="row.status === 'in_progress'" class="h-3.5 w-3.5 mt-0.5 shrink-0 text-warning" aria-hidden="true" />
        <Circle v-else class="h-3.5 w-3.5 mt-0.5 shrink-0 text-foreground/30" aria-hidden="true" />
        <span class="min-w-0 [overflow-wrap:anywhere]" :class="{
          'line-through text-foreground/40': row.status === 'completed',
          'text-foreground/85 font-medium': row.status === 'in_progress',
          'text-foreground/70': row.status === 'pending',
        }">{{ row.subject }}</span>
      </div>
    </div>
    <pre
      v-else-if="open && body === 'text'"
      class="border-t border-border px-3 py-2 text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words"
    >{{ entry.result?.content }}</pre>
  </div>
</template>
