<script setup lang="ts">
// The Notes list below a host's search / project / "+ New" (ItemSidebar,
// SecretNotesSidebar): the filter bar and the view menu, then the notes in
// collapsible groups (or one flat list). It gets every row of its scope and does the
// filtering, sorting and grouping itself (composables/useNoteListView, remembered in
// localStorage). Rows are dragged to reorder only with Manual sort, one kind and no
// groups; `reorder` carries that kind's full new order, hidden notes kept in place.
//
// Slots: `before` (top of the scrolling list: banners), `empty` (no note at all),
// `group-actions` ({ group, label }: buttons on a group header).
import { computed, ref, toRef } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronRight } from 'lucide-vue-next'
import { Skeleton } from '@/components/ui'
import NoteFilterBar from '@/components/notes/NoteFilterBar.vue'
import NoteViewMenu from '@/components/notes/NoteViewMenu.vue'
import NoteListRow from '@/components/notes/NoteListRow.vue'
import { groupClass, groupHeaderClass, rowListClass } from '@/components/listDetail/rowStyles'
import { useDragSort } from '@/composables/useDragSort'
import { useNoteListView } from '@/composables/useNoteListView'
import { moveId } from '@/lib/flagEditor'
import { mergeManualOrder, type ListRow, type RowGroup } from '@/lib/noteListView'
import type { NoteKind, NotesScope } from '@/lib/noteWork'

const props = defineProps<{
  /** Every row of the scope, unfiltered (regular and secret already merged in All). */
  rows: ListRow[]
  scope: NotesScope
  selectedKey: string | null
  /** project id → name, for the project chips and groups. */
  projectNames: Record<string, string>
  /** First load not finished: placeholders instead of the list. */
  loading?: boolean
  /** No note at all (vs. none matching the filters). */
  emptyStore: boolean
}>()

const search = defineModel<string>('search', { required: true })
/** '' = all projects, NO_PROJECT = none, else a project id. */
const project = defineModel<string>('project', { required: true })

const emit = defineEmits<{
  select: [row: ListRow]
  /** The full new order of that kind's notes (`mergeManualOrder`). */
  reorder: [kind: NoteKind, ids: string[]]
}>()

const { t } = useI18n()

const {
  view,
  now,
  filterCount,
  groups,
  canDrag,
  isCollapsed,
  toggleCollapsed,
  clearFilters,
  reveal,
} = useNoteListView(toRef(props, 'rows'), toRef(props, 'scope'), project, search)

function groupLabel(key: string): string {
  const at = key.indexOf(':')
  const type = key.slice(0, at)
  const value = key.slice(at + 1)
  if (type === 'status') return t(`noteFields.statuses.${value}`)
  if (type === 'deadline') return t(`noteList.deadline.${value}`)
  if (type === 'project') return value === 'none' ? t('item.noProject') : props.projectNames[value] ?? value
  return ''
}

/** Groups as shown: labelled, project groups by name with "No project" last. */
const shownGroups = computed<(RowGroup & { label: string })[]>(() => {
  const list = groups.value.map((g) => ({ ...g, label: groupLabel(g.key) }))
  if (view.group !== 'project') return list
  return list.sort((a, b) =>
    a.key === 'project:none' ? 1 : b.key === 'project:none' ? -1 : a.label.localeCompare(b.label),
  )
})

/** The rows the list holds, in its order (collapsed groups included). */
const visibleRows = computed(() => shownGroups.value.flatMap((g) => g.rows))

const flat = computed(() => view.group === 'none')

// ── Drag to reorder (Manual, one kind, flat list) ──────────────────────────

const dragList = ref<HTMLElement | null>(null)

function onDrop(from: number, to: number) {
  const shown = shownGroups.value[0]?.rows ?? []
  const moved = shown[from]
  if (!canDrag.value || !moved) return
  const kind = moved.kind
  const allIds = props.rows
    .filter((r) => r.kind === kind)
    .sort((a, b) => a.position - b.position)
    .map((r) => r.id)
  emit('reorder', kind, mergeManualOrder(allIds, moveId(shown.map((r) => r.id), from, to)))
}

const drag = useDragSort({ container: dragList, onDrop })

function startDrag(index: number, e: PointerEvent) {
  if (canDrag.value) drag.start(index, e)
}

function onSelect(row: ListRow) {
  // The click that ends a drag is not a pick.
  if (drag.clickWasDrag()) return
  emit('select', row)
}

defineExpose({ visibleRows, reveal })
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div class="flex shrink-0 items-center gap-1.5 border-b border-border px-3 py-2">
      <NoteFilterBar
        v-model:filters="view.filters"
        class="min-w-0 flex-1"
        :show-linked="scope !== 'secret'"
        :count="filterCount"
        @clear="clearFilters"
      />
      <NoteViewMenu
        v-model:sort="view.sort"
        v-model:group="view.group"
        v-model:status-order="view.statusOrder"
        :can-drag="canDrag"
      />
    </div>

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
            :show-status="true"
            :show-project="true"
            :project-names="projectNames"
            :now="now"
            :indented="false"
            @select="onSelect(row)"
          />
        </li>
      </ul>

      <div v-for="g in shownGroups" v-else :key="g.key" :class="groupClass">
        <div :class="groupHeaderClass">
          <button
            type="button"
            class="flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left text-xs font-semibold text-foreground"
            :aria-expanded="!isCollapsed(g.key)"
            @click="toggleCollapsed(g.key)"
          >
            <component
              :is="isCollapsed(g.key) ? ChevronRight : ChevronDown"
              class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
            />
            <span class="min-w-0 flex-1 truncate">{{ g.label }}</span>
            <span class="shrink-0 text-2xs font-normal tabular-nums text-muted-foreground/80">
              {{ g.rows.length }}
            </span>
          </button>
          <slot name="group-actions" :group="g" :label="g.label" />
        </div>

        <ul v-if="!isCollapsed(g.key)" :class="rowListClass">
          <li v-for="row in g.rows" :key="row.key">
            <NoteListRow
              :row="row"
              :selected="row.key === selectedKey"
              :show-status="view.group !== 'status'"
              :show-project="view.group !== 'project'"
              :project-names="projectNames"
              :now="now"
              :indented="true"
              @select="onSelect(row)"
            />
          </li>
        </ul>
      </div>
    </div>
  </div>
</template>
