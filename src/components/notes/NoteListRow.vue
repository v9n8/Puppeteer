<script setup lang="ts">
// One row of the Notes list (NoteListPanel), for a regular or a secret note:
//
//   ● Title                               🔒 🔗2
//     [In progress]  ⚠ Today 17:00  [Project]
//     preview of the body (regular notes only)
//
// The dot is the priority (1 red, 2 orange, 3 gray, none: empty). The deadline reads
// red with ⚠ when overdue and orange when due today; a done note is dimmed and struck
// through, its deadline never tinted. The status chip is left out when the list is
// grouped by status, the project chip when grouped by project.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Link2, Lock, TriangleAlert } from 'lucide-vue-next'
import { Badge } from '@/components/ui'
import { noteRowSubClass, noteRowTitleClass, rowClass } from '@/components/listDetail/rowStyles'
import { deadlineLabel, deadlineState } from '@/lib/noteWork'
import type { ListRow } from '@/lib/noteListView'

const props = defineProps<{
  row: ListRow
  selected: boolean
  showStatus: boolean
  showProject: boolean
  /** project id → name. */
  projectNames: Record<string, string>
  now: Date
  /** Inside a group header: indented under it. */
  indented: boolean
}>()

const emit = defineEmits<{ select: [] }>()

const { t } = useI18n()

const PRIORITY_DOT: Record<number, string> = {
  1: 'bg-destructive',
  2: 'bg-warning',
  3: 'bg-muted-foreground/60',
}

const done = computed(() => props.row.status === 'done')

const deadline = computed(() => {
  const r = props.row
  const label = deadlineLabel(r.due_date, r.due_time, props.now, {
    today: t('common.date.today'),
    tomorrow: t('calendar.view.tomorrow'),
  })
  // A done note's deadline is history: never tinted (deadlineState never says overdue for it).
  const state = done.value ? 'upcoming' : deadlineState(r, props.now)
  return { label, state }
})

const deadlineClass = computed(() => {
  switch (deadline.value.state) {
    case 'overdue': return 'text-destructive'
    case 'today': return 'text-warning'
    default: return 'text-muted-foreground'
  }
})

const untitled = computed(() => t(props.row.kind === 'secret' ? 'secretNotes.untitled' : 'item.untitled'))
const projectName = computed(() => {
  const id = props.row.projectId
  return id ? props.projectNames[id] ?? id : ''
})
const hasMeta = computed(
  () => (props.showStatus && !!props.row.status) || !!deadline.value.label || (props.showProject && !!projectName.value),
)
</script>

<template>
  <div :class="[rowClass(selected, true), indented && 'pl-6', done && 'opacity-60']">
    <button
      type="button"
      class="flex min-w-0 flex-1 cursor-pointer flex-col text-left"
      :title="row.title || untitled"
      @click="emit('select')"
    >
      <span class="flex w-full min-w-0 items-center gap-1.5">
        <span
          class="h-2 w-2 shrink-0 rounded-full"
          :class="row.priority ? PRIORITY_DOT[row.priority] : ''"
          :title="row.priority ? t(`noteFields.priorities.p${row.priority}`) : undefined"
        />
        <span class="min-w-0 flex-1 truncate" :class="[noteRowTitleClass, done && 'line-through']">
          {{ row.title || untitled }}
        </span>
        <span v-if="row.kind === 'secret'" class="flex shrink-0 text-muted-foreground" :title="t('noteList.secretRow')">
          <Lock class="h-3 w-3" />
          <span class="sr-only">{{ t('noteList.secretRow') }}</span>
        </span>
        <span
          v-if="row.linkedRunCount > 0"
          class="flex shrink-0 items-center gap-0.5 text-2xs tabular-nums text-muted-foreground"
          :title="t('sessionLink.linkedCount', row.linkedRunCount)"
        >
          <Link2 class="h-3 w-3" />
          <template v-if="row.linkedRunCount > 1">{{ row.linkedRunCount }}</template>
        </span>
      </span>
      <span v-if="hasMeta" class="mt-1 flex w-full min-w-0 flex-wrap items-center gap-1.5 pl-3.5">
        <Badge v-if="showStatus && row.status" size="xs">{{ t(`noteFields.statuses.${row.status}`) }}</Badge>
        <span
          v-if="deadline.label"
          class="flex shrink-0 items-center gap-0.5 text-2xs tabular-nums"
          :class="deadlineClass"
        >
          <TriangleAlert v-if="deadline.state === 'overdue'" class="h-3 w-3" />
          {{ deadline.label }}
        </span>
        <Badge v-if="showProject && projectName" size="xs" class="min-w-0 max-w-full">
          <span class="truncate">{{ projectName }}</span>
        </Badge>
      </span>
      <span v-if="row.preview" class="block w-full pl-3.5" :class="noteRowSubClass">
        {{ row.preview }}
      </span>
    </button>
  </div>
</template>
