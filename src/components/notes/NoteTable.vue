<script setup lang="ts">
// The Table view of the Notes frame (components/notes/NotesBrowser): one row per note in
// the list's sort, no groups; the columns the user picked (lib/noteViews, NoteColumnsPopover),
// in their order. A header is dragged by the pointer (useDragSort — the webview swallows
// HTML5 drag) to move its column; the header row sticks to the top of the frame's scroll
// box. A row click opens the note in the panel.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { GripVertical, Link2, Lock } from 'lucide-vue-next'
import { useDragSort } from '@/composables/useDragSort'
import { formatFullDate } from '@/lib/slackThreadUtils'
import { relativeAge } from '@/lib/itemText'
import { deadlineLabel, deadlineState } from '@/lib/noteWork'
import { moveColumn, shownColumns, type ColumnKey, type TableColumns } from '@/lib/noteViews'
import type { ListRow } from '@/lib/noteListView'

const props = defineProps<{
  /** Filtered and sorted. */
  rows: ListRow[]
  columns: TableColumns
  selectedKey: string | null
  /** project id → name. */
  projectNames: Record<string, string>
  now: Date
}>()

const emit = defineEmits<{
  select: [row: ListRow]
  'update:columns': [columns: TableColumns]
}>()

const { t } = useI18n()

const shown = computed(() => shownColumns(props.columns))

const PRIORITY_DOT: Record<number, string> = {
  1: 'bg-destructive',
  2: 'bg-warning',
  3: 'bg-muted-foreground/60',
}

const STATUS_RING: Record<string, string> = {
  todo: 'border-muted-foreground',
  in_progress: 'border-warning bg-[linear-gradient(90deg,hsl(var(--warning))_50%,transparent_50%)]',
  done: 'border-success bg-success',
  none: 'border-dashed border-muted-foreground',
}

const headerRow = ref<HTMLElement | null>(null)
const drag = useDragSort({
  container: headerRow,
  onDrop: (from, to) => {
    const keys = shown.value
    emit('update:columns', moveColumn(props.columns, keys[from], keys[to]))
  },
})

function deadlineOf(r: ListRow) {
  const label = deadlineLabel(r.due_date, r.due_time, props.now, {
    today: t('common.date.today'),
    tomorrow: t('calendar.view.tomorrow'),
  })
  // A done note's deadline is history: never tinted.
  const state = r.status === 'done' ? 'upcoming' : deadlineState(r, props.now)
  const tone = state === 'overdue' ? 'font-medium text-destructive' : state === 'today' ? 'font-medium text-warning' : 'text-muted-foreground'
  return { label, tone }
}

const untitled = (r: ListRow) => t(r.kind === 'secret' ? 'secretNotes.untitled' : 'item.untitled')
const projectName = (r: ListRow) => (r.projectId ? props.projectNames[r.projectId] ?? r.projectId : '')
const label = (key: ColumnKey) => t(`noteList.table.col.${key}`)
</script>

<template>
  <table class="w-full border-collapse text-xs">
    <thead>
      <tr ref="headerRow">
        <th
          v-for="(key, i) in shown"
          :key="key"
          :data-drag-index="i"
          class="group/th sticky -top-2 z-[1] cursor-grab touch-none select-none whitespace-nowrap border-b border-border bg-card px-2 py-1.5 text-left text-2xs font-medium text-muted-foreground hover:bg-background hover:text-foreground"
          :title="t('noteList.table.headerHint')"
          :aria-label="label(key)"
          :style="drag.itemStyle(i)"
          @pointerdown="drag.start(i, $event)"
        >
          <span class="flex items-center gap-0.5">
            <GripVertical class="h-3 w-3 shrink-0 opacity-0 group-hover/th:opacity-70" aria-hidden="true" />
            <template v-if="key !== 'priority'">{{ label(key) }}</template>
          </span>
        </th>
      </tr>
    </thead>
    <tbody>
      <tr
        v-for="row in rows"
        :key="row.key"
        tabindex="0"
        class="cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring"
        :class="[row.key === selectedKey ? 'bg-accent' : 'hover:bg-background', row.status === 'done' && 'opacity-60']"
        :aria-selected="row.key === selectedKey"
        @click="emit('select', row)"
        @keydown.enter="emit('select', row)"
      >
        <td v-for="key in shown" :key="key" class="whitespace-nowrap border-b border-border px-2 py-1.5">
          <span
            v-if="key === 'priority'"
            class="block h-2 w-2 rounded-full"
            :class="row.priority ? PRIORITY_DOT[row.priority] : ''"
            :title="row.priority ? t(`noteFields.priorities.p${row.priority}`) : undefined"
          />
          <span v-else-if="key === 'title'" class="flex max-w-[300px] items-center gap-1.5 font-medium">
            <Lock v-if="row.kind === 'secret'" class="h-3 w-3 shrink-0 text-muted-foreground" :aria-label="t('noteList.secretRow')" />
            <span class="min-w-0 truncate" :class="row.status === 'done' && 'line-through'" :title="row.title || untitled(row)">
              {{ row.title || untitled(row) }}
            </span>
          </span>
          <span v-else-if="key === 'status'" class="flex items-center gap-1.5">
            <i class="h-2 w-2 shrink-0 rounded-full border-[1.5px]" :class="STATUS_RING[row.status ?? 'none']" />
            {{ t(`noteFields.statuses.${row.status ?? 'none'}`) }}
          </span>
          <span v-else-if="key === 'deadline'" class="tabular-nums" :class="deadlineOf(row).tone">
            {{ deadlineOf(row).label }}
          </span>
          <span v-else-if="key === 'project'" :class="!row.projectId && 'text-muted-foreground'">
            {{ projectName(row) || '—' }}
          </span>
          <span v-else-if="key === 'updated'" class="tabular-nums text-muted-foreground" :title="formatFullDate(row.updatedAt)">
            {{ relativeAge(row.updatedAt) }}
          </span>
          <span v-else-if="key === 'created'" class="tabular-nums text-muted-foreground" :title="formatFullDate(row.createdAt)">
            {{ relativeAge(row.createdAt) }}
          </span>
          <span v-else-if="row.linkedRunCount > 0" class="flex items-center gap-0.5 tabular-nums" :title="t('sessionLink.linkedCount', row.linkedRunCount)">
            <Link2 class="h-3 w-3" />{{ row.linkedRunCount }}
          </span>
          <span v-else class="text-muted-foreground">—</span>
        </td>
      </tr>
    </tbody>
  </table>
</template>
