<script setup lang="ts">
// The List view of the Notes frame (components/notes/NotesBrowser): the notes in
// collapsible groups, or one flat list. The frame filters, sorts, groups and labels them
// (composables/useNoteListView); this only shows them. A group's band (chevron · name ·
// count) sticks to the top while its rows scroll; the rows hang under it on a guide line. Rows are dragged to reorder only
// with Manual sort, one kind and no groups; `reorder` carries that kind's full new order,
// hidden notes kept in place.
//
// Slots: `before` (top of the scrolling list: banners), `empty` (no note at all),
// `group-actions` ({ group, label }: buttons on a group header).
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronRight } from 'lucide-vue-next'
import { Skeleton } from '@/components/ui'
import NoteListRow from '@/components/notes/NoteListRow.vue'
import { rowListClass } from '@/components/listDetail/rowStyles'
import { useDragSort } from '@/composables/useDragSort'
import { moveId } from '@/lib/flagEditor'
import { mergeManualOrder, type GroupKey, type ListRow, type RowGroup } from '@/lib/noteListView'
import type { NoteKind } from '@/lib/noteWork'

const props = defineProps<{
  /** Every row of the scope, unfiltered: a drag keeps the hidden ones in place. */
  rows: ListRow[]
  /** The groups to show, in order, labelled. */
  groups: (RowGroup & { label: string })[]
  /** What the groups are by; 'none' = one flat list. */
  groupBy: GroupKey
  /** Keys of the collapsed groups. */
  collapsed: string[]
  canDrag: boolean
  selectedKey: string | null
  /** project id → name, for the project chips. */
  projectNames: Record<string, string>
  now: Date
  /** First load not finished: placeholders instead of the list. */
  loading?: boolean
  /** No note at all (vs. none matching the filters). */
  emptyStore: boolean
}>()

const emit = defineEmits<{
  select: [row: ListRow]
  /** The full new order of that kind's notes (`mergeManualOrder`). */
  reorder: [kind: NoteKind, ids: string[]]
  toggleGroup: [key: string]
}>()

const { t } = useI18n()

const visibleRows = computed(() => props.groups.flatMap((g) => g.rows))
const flat = computed(() => props.groupBy === 'none')
const isCollapsed = (key: string) => props.collapsed.includes(key)

// ── Drag to reorder (Manual, one kind, flat list) ──────────────────────────

const dragList = ref<HTMLElement | null>(null)

function onDrop(from: number, to: number) {
  const shown = props.groups[0]?.rows ?? []
  const moved = shown[from]
  if (!props.canDrag || !moved) return
  const kind = moved.kind
  const allIds = props.rows
    .filter((r) => r.kind === kind)
    .sort((a, b) => a.position - b.position)
    .map((r) => r.id)
  emit('reorder', kind, mergeManualOrder(allIds, moveId(shown.map((r) => r.id), from, to)))
}

const drag = useDragSort({ container: dragList, onDrop })

function startDrag(index: number, e: PointerEvent) {
  if (props.canDrag) drag.start(index, e)
}

function onSelect(row: ListRow) {
  // The click that ends a drag is not a pick.
  if (drag.clickWasDrag()) return
  emit('select', row)
}
</script>

<template>
  <div class="min-h-0 flex-1 overflow-y-auto px-2 py-2">
    <slot name="before" />
    <div v-if="loading" class="space-y-2 px-1 py-2">
      <Skeleton v-for="i in 6" :key="i" class="h-8 w-full rounded" />
    </div>
    <slot v-else-if="emptyStore" name="empty" />
    <p v-else-if="visibleRows.length === 0" class="px-3 py-8 text-center text-2xs text-muted-foreground">
      {{ t('item.noResults') }}
    </p>

    <ul v-else-if="flat" ref="dragList" :class="rowListClass">
      <li
        v-for="(row, i) in visibleRows"
        :key="row.key"
        :data-drag-index="i"
        :class="canDrag && 'touch-none'"
        :style="drag.itemStyle(i)"
        @pointerdown="startDrag(i, $event)"
      >
        <NoteListRow
          :row="row"
          :selected="row.key === selectedKey"
          chip="status"
          :project-names="projectNames"
          :now="now"
          @select="onSelect(row)"
        />
      </li>
    </ul>

    <div v-for="g in groups" v-else :key="g.key" class="mb-2 last:mb-0">
      <!-- -top-2: flush with the top of the scroll box, past its padding. -->
      <div class="group/folder sticky -top-2 z-[2] flex min-h-7.5 items-center gap-1.5 rounded-md bg-background pl-2 pr-1">
        <button
          type="button"
          class="flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left text-xs font-semibold text-foreground"
          :aria-expanded="!isCollapsed(g.key)"
          @click="emit('toggleGroup', g.key)"
        >
          <component
            :is="isCollapsed(g.key) ? ChevronRight : ChevronDown"
            class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
          />
          <span class="min-w-0 truncate">{{ g.label }}</span>
          <span
            class="shrink-0 rounded-full border border-border bg-card px-1.5 text-2xs font-medium leading-4 tabular-nums text-muted-foreground"
          >
            {{ g.rows.length }}
          </span>
        </button>
        <slot name="group-actions" :group="g" :label="g.label" />
      </div>

      <ul v-if="!isCollapsed(g.key)" class="ml-[15px] mt-1 space-y-px border-l border-border pl-2">
        <li v-for="row in g.rows" :key="row.key">
          <NoteListRow
            :row="row"
            :selected="row.key === selectedKey"
            :chip="groupBy === 'status' ? 'project' : 'status'"
            :project-names="projectNames"
            :now="now"
            @select="onSelect(row)"
          />
        </li>
      </ul>
    </div>
  </div>
</template>
