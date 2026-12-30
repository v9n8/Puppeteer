<script lang="ts">
import { cardSaveQueue } from '@/lib/noteViews'
import type { NoteStatus } from '@/lib/noteWork'

/** Status saves per card, module-wide so a board re-mounted (view switched away and
 * back) still waits for a save the old one started. Drained cards leave the queue. */
const enqueueSave = cardSaveQueue<NoteStatus | null>()
</script>

<script setup lang="ts">
// The Kanban view of the Notes frame (components/notes/NotesBrowser): one column per
// status, always four, in the rail's status order (one source: dragging a column header
// edits that order, the rail follows), cards in the list's sort, groups ignored
// (lib/noteViews `kanbanColumns`). A card dropped on another column changes the note's
// status through `changeStatus` (the host saves it, composables/useNoteStatusChange); the
// card shows in its new column while that runs and goes back when it fails. Columns keep
// 220px and the board scrolls sideways when the panel leaves less room; a card's chips and
// deadline wrap instead of being cut. All drags are pointer-based (the webview swallows
// HTML5 drag): columns via useDragSort, cards via useNoteCardDrag.
import { computed, nextTick, onBeforeUnmount, ref, toRef } from 'vue'
import { useI18n } from 'vue-i18n'
import { Folder, GripVertical, Lock, TriangleAlert } from 'lucide-vue-next'
import { Badge, CountPill } from '@/components/ui'
import { useDragSort } from '@/composables/useDragSort'
import { useNoteCardDrag } from '@/composables/useNoteCardDrag'
import { deadlineLabel, deadlineState } from '@/lib/noteWork'
import { kanbanColumns, queuedSaveFrom, settleMove } from '@/lib/noteViews'
import { moveStatus, normalizeStatusOrder, type ListRow, type StatusKey } from '@/lib/noteListView'
import { announce, clearAnnouncement } from '@/lib/liveAnnounce'

const props = defineProps<{
  /** Filtered and sorted. */
  rows: ListRow[]
  statusOrder: StatusKey[]
  selectedKey: string | null
  /** project id → name. */
  projectNames: Record<string, string>
  now: Date
  /** Saves a status; resolves false when it was not saved. */
  changeStatus: (row: ListRow, status: StatusKey) => Promise<boolean>
  /** The frame's scroll box: scrolled sideways while a card is dragged near its edges. */
  scroller: HTMLElement | null
}>()

const emit = defineEmits<{
  select: [row: ListRow]
  'update:statusOrder': [order: StatusKey[]]
}>()

const { t } = useI18n()

/** Cards whose move is being saved: row key → new status. */
const moved = ref<Record<string, StatusKey>>({})
const columns = computed(() => kanbanColumns(props.rows, props.statusOrder, moved.value))

const statusOf = (row: ListRow): StatusKey => moved.value[row.key] ?? row.status ?? 'none'

function move(row: ListRow, status: StatusKey) {
  moved.value = { ...moved.value, [row.key]: status }
  const to = status === 'none' ? null : status
  // Saves of one card run in drop order; each starts from the status the previous one left,
  // since `row.status` can still be the one from before a queued save, unless the board's
  // live row (another window may have moved the note meanwhile) says it still needs saving.
  enqueueSave(
    row.key,
    row.status,
    async (threaded) => {
      const from = queuedSaveFrom(threaded, props.rows.find((r) => r.key === row.key)?.status, to)
      return (await props.changeStatus({ ...row, status: from }, status)) ? to : from
    },
    (last) => {
      if (last) moved.value = settleMove(moved.value, row.key, status)
    },
  ).catch((e) => console.warn('[note-kanban] saving the status failed', e))
}

const cards = useNoteCardDrag({ board: toRef(props, 'scroller'), onDrop: move, statusOf })
const dragging = cards.drag

const board = ref<HTMLElement | null>(null)
const columnDrag = useDragSort({
  container: board,
  onDrop: (from, to) => {
    const order = columns.value.map((c) => c.status)
    const [key] = order.splice(from, 1)
    order.splice(to, 0, key)
    emit('update:statusOrder', normalizeStatusOrder(order))
  },
})

// The keyboard path of the column drag: ← / → on a focused header moves the column one slot.
const moveNotice = ref('')
onBeforeUnmount(() => clearAnnouncement(moveNotice))

function onColumnKey(e: KeyboardEvent, status: StatusKey) {
  const dir = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : null
  if (dir === null || columnDrag.isDragging.value) return
  e.preventDefault()
  const order = columns.value.map((c) => c.status)
  const next = moveStatus(order, status, dir)
  if (next.join() === order.join()) return
  emit('update:statusOrder', normalizeStatusOrder(next))
  const label = t(`noteFields.statuses.${status}`)
  announce(moveNotice, t('noteList.kanban.columnMoved', { status: label, pos: next.indexOf(status) + 1, total: next.length }))
  // Vue moves the keyed columns, which can drop focus: put it back on the moved header.
  void nextTick(() => board.value?.querySelector<HTMLElement>(`[data-kanban-status="${status}"] > h4`)?.focus())
}

function onCardClick(row: ListRow) {
  if (cards.consumeClick()) return
  emit('select', row)
}

const PRIORITY_DOT: Record<number, string> = {
  1: 'bg-destructive',
  2: 'bg-warning',
  3: 'bg-muted-foreground/60',
}

const STATUS_RING: Record<StatusKey, string> = {
  todo: 'border-muted-foreground',
  in_progress: 'border-warning bg-[linear-gradient(90deg,hsl(var(--warning))_50%,transparent_50%)]',
  done: 'border-success bg-success',
  none: 'border-dashed border-muted-foreground',
}

function deadlineOf(r: ListRow) {
  const label = deadlineLabel(r.due_date, r.due_time, props.now, {
    today: t('common.date.today'),
    tomorrow: t('calendar.view.tomorrow'),
  })
  // A done note's deadline is history: never tinted.
  const state = r.status === 'done' ? 'upcoming' : deadlineState(r, props.now)
  const tone = state === 'overdue' ? 'font-medium text-destructive' : state === 'today' ? 'font-medium text-warning' : 'text-muted-foreground'
  return { label, tone, overdue: state === 'overdue' }
}

const untitled = (r: ListRow) => t(r.kind === 'secret' ? 'secretNotes.untitled' : 'item.untitled')
const projectName = (r: ListRow) => (r.projectId ? props.projectNames[r.projectId] ?? r.projectId : '')
</script>

<template>
  <div>
    <p class="mx-0.5 mb-2 text-2xs text-muted-foreground">{{ t('noteList.kanban.hint') }}</p>
    <div ref="board" class="grid auto-cols-[minmax(220px,1fr)] grid-flow-col items-start gap-2 pb-1.5">
      <section
        v-for="(col, i) in columns"
        :key="col.status"
        :data-drag-index="i"
        :data-kanban-status="col.status"
        class="flex min-h-[120px] flex-col gap-1.5 rounded-lg border-2 bg-background p-1.5"
        :class="dragging?.over === col.status && statusOf(dragging.row) !== col.status ? 'border-dashed border-primary' : 'border-transparent'"
        :style="columnDrag.itemStyle(i)"
        :aria-label="t(`noteFields.statuses.${col.status}`)"
      >
        <h4
          class="flex cursor-grab touch-none select-none items-center gap-1.5 rounded-sm p-1 text-2xs font-semibold hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
          tabindex="0"
          :title="t('noteList.kanban.columnHint')"
          @pointerdown="columnDrag.start(i, $event)"
          @keydown="onColumnKey($event, col.status)"
        >
          <GripVertical class="h-3 w-3 shrink-0 text-muted-foreground" aria-hidden="true" />
          <i class="h-2 w-2 shrink-0 rounded-full border-[1.5px]" :class="STATUS_RING[col.status]" />
          <span class="min-w-0 truncate">{{ t(`noteFields.statuses.${col.status}`) }}</span>
          <CountPill class="tabular-nums">{{ col.rows.length }}</CountPill>
        </h4>
        <button
          v-for="row in col.rows"
          :key="row.key"
          type="button"
          class="flex min-w-0 cursor-grab touch-none flex-col gap-1.5 rounded-md border bg-card p-2 text-left text-xs"
          :class="[
            row.key === selectedKey ? 'border-primary ring-1 ring-primary' : 'border-border hover:border-muted-foreground/50',
            dragging?.row.key === row.key && 'opacity-40',
            row.status === 'done' && 'text-muted-foreground',
          ]"
          :data-card-key="row.key"
          @pointerdown="cards.onCardPointerDown($event, row)"
          @click="onCardClick(row)"
        >
          <span class="flex min-w-0 items-start gap-1.5 font-medium">
            <Lock v-if="row.kind === 'secret'" class="mt-0.5 h-3 w-3 shrink-0 text-muted-foreground" :aria-label="t('noteList.secretRow')" />
            <span class="min-w-0 break-words">{{ row.title || untitled(row) }}</span>
          </span>
          <span
            v-if="row.priority || row.projectId || row.due_date"
            class="flex min-w-0 flex-wrap items-center gap-1.5"
          >
            <span
              v-if="row.priority"
              class="h-2 w-2 shrink-0 rounded-full"
              :class="PRIORITY_DOT[row.priority]"
              :title="t(`noteFields.priorities.p${row.priority}`)"
            />
            <Badge v-if="row.projectId" size="xs" class="min-w-0 max-w-full">
              <Folder class="h-3 w-3 shrink-0" />
              <span class="truncate">{{ projectName(row) }}</span>
            </Badge>
            <span
              v-if="deadlineOf(row).label"
              class="ml-auto flex items-center gap-0.5 whitespace-nowrap text-2xs tabular-nums"
              :class="deadlineOf(row).tone"
            >
              <TriangleAlert v-if="deadlineOf(row).overdue" class="h-3 w-3" />
              {{ deadlineOf(row).label }}
            </span>
          </span>
        </button>
      </section>
    </div>
    <p class="sr-only" role="status" aria-live="polite" aria-atomic="true">{{ moveNotice }}</p>

    <!-- The dragged card, following the pointer (the card itself stays, faded). -->
    <Teleport to="body">
      <div
        v-if="dragging"
        class="pointer-events-none fixed z-[200] rounded-md border border-primary bg-card p-2 text-xs font-medium shadow-xl shadow-black/30"
        :style="{
          left: `${dragging.x - dragging.grabX}px`,
          top: `${dragging.y - dragging.grabY}px`,
          width: `${dragging.width}px`,
        }"
      >
        {{ dragging.row.title || untitled(dragging.row) }}
      </div>
    </Teleport>
  </div>
</template>
