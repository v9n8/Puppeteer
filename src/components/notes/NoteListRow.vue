<script setup lang="ts">
// One row of the Notes list (NoteListPanel), for a regular or a secret note:
//
//   ●  Title 🔒 🔗2                          [In progress]   Today 17:00
//      preview of the body, markers stripped
//
// The dot is the priority (1 red, 2 orange, 3 gray, none: empty). The chip is the
// project when the list is grouped by status, else the status (none: no chip). The
// deadline sits in a fixed column on the right: red with ⚠ when overdue, orange when due
// today; a done note is dimmed and struck through, its deadline never tinted.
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
  /** Which chip the row shows. */
  chip: 'status' | 'project'
  /** project id → name. */
  projectNames: Record<string, string>
  now: Date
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
    case 'overdue': return 'font-medium text-destructive'
    case 'today': return 'font-medium text-warning'
    default: return 'text-muted-foreground'
  }
})

const untitled = computed(() => t(props.row.kind === 'secret' ? 'secretNotes.untitled' : 'item.untitled'))
const chipText = computed(() => {
  const r = props.row
  if (props.chip === 'project') return r.projectId ? props.projectNames[r.projectId] ?? r.projectId : ''
  return r.status ? t(`noteFields.statuses.${r.status}`) : ''
})
</script>

<template>
  <div :class="[rowClass(selected, true), done && 'opacity-60']">
    <button
      type="button"
      class="grid min-w-0 flex-1 cursor-pointer grid-cols-[10px_minmax(0,1fr)_auto_96px] items-center gap-2.5 text-left"
      :title="row.title || untitled"
      @click="emit('select')"
    >
      <span
        class="h-2 w-2 rounded-full"
        :class="row.priority ? PRIORITY_DOT[row.priority] : ''"
        :title="row.priority ? t(`noteFields.priorities.p${row.priority}`) : undefined"
      />
      <span class="flex min-w-0 flex-col">
        <span class="flex min-w-0 items-center gap-1.5">
          <span class="min-w-0 truncate" :class="[noteRowTitleClass, done && 'line-through']">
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
        <span v-if="row.preview" :class="noteRowSubClass">{{ row.preview }}</span>
      </span>
      <span class="flex min-w-0 max-w-40 justify-end">
        <Badge v-if="chipText" size="xs" class="min-w-0 max-w-full">
          <span class="truncate">{{ chipText }}</span>
        </Badge>
      </span>
      <span class="flex items-center justify-end gap-0.5 whitespace-nowrap text-2xs tabular-nums" :class="deadlineClass">
        <TriangleAlert v-if="deadline.label && deadline.state === 'overdue'" class="h-3 w-3 shrink-0" />
        {{ deadline.label }}
      </span>
    </button>
  </div>
</template>
