<script setup lang="ts">
// The frame of the Notes screen, the same for every scope (Regular: items/ItemListPane;
// Secret and All: secretNotes/SecretNotesPane): the rail of filters and sort on the
// left (NotesRail), the toolbar and the list in the middle, the host's detail on the
// right (slot `panel`). It owns the list's view (composables/useNoteListView,
// remembered in localStorage) and the user's own default for the rail (lib/noteRail);
// the host owns the rows, the selection and every write.
//
//   ┌ rail 240px ──┬ search · project · reload · toolbar-extra ─┬ panel 400px ┐
//   │ Filters      │ view · chips · shown/total · [Columns]      │ (slot)      │
//   │ Sort & group │ List / Table / Kanban, or the `gate`        │             │
//   │ Reset · Set  │                                             │             │
//   └──────────────┴─────────────────────────────────────────────┴─────────────┘
//
// The view (List, Table or Kanban) and the Table's columns are remembered in localStorage,
// one value for every scope (lib/noteViews). A Kanban card dropped on another column calls
// the host's `changeStatus` (composables/useNoteStatusChange), which saves and toasts.
//
// The panel shows only while `panelOpen` (a note selected, or a form open). Esc closes
// it — `closePanel`, the host asks about unsaved text — unless a field, a menu, a
// dialog or IME has the key (lib/notesPanel). In a window narrower than 1100px the
// rail moves into a drawer behind "Filters" and the panel lies over the list.
//
// Slots: `gate` (in the list's place while `locked`; the panel hides), `panel`,
// `toolbar-extra`, and the list's `before`, `empty`, `group-actions` ({ group, label }).
import { computed, ref, toRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useEventListener, useMediaQuery } from '@vueuse/core'
import { Folder, Kanban, List, ListFilter, RefreshCw, Search, Table2, X } from 'lucide-vue-next'
import { AppSelect, Button, CountPill, Drawer, InfoTip, Input, SegmentedControl, Skeleton } from '@/components/ui'
import NoteColumnsPopover from '@/components/notes/NoteColumnsPopover.vue'
import NoteFilterChips from '@/components/notes/NoteFilterChips.vue'
import NoteKanban from '@/components/notes/NoteKanban.vue'
import NoteListPanel from '@/components/notes/NoteListPanel.vue'
import NoteTable from '@/components/notes/NoteTable.vue'
import NotesRail from '@/components/notes/NotesRail.vue'
import { useNoteListView, viewStorage } from '@/composables/useNoteListView'
import { useDebouncedSearch } from '@/composables/useDebouncedSearch'
import { useSavedDefault } from '@/composables/useSavedDefault'
import { useToast } from '@/composables/useToast'
import { enterUnlessIme, isImeKey } from '@/lib/imeKey'
import { hasOpenModal } from '@/lib/modalStack'
import { escClosesPanel, isTypingTarget } from '@/lib/notesPanel'
import {
  FACTORY_RAIL,
  NOTES_NARROW_QUERY,
  optionCounts,
  railFilterGroupCount,
  railOf,
  readRailDefault,
  sameRail,
  writeRailDefault,
  type RailValues,
} from '@/lib/noteRail'
import { filterRows, sortRows, type ListRow, type RowGroup, type StatusKey } from '@/lib/noteListView'
import {
  COLUMNS_KEY,
  FACTORY_COLUMNS,
  readColumns,
  readViewMode,
  writeColumns,
  writeViewMode,
  type ViewMode,
} from '@/lib/noteViews'
import type { NoteKind, NotesScope } from '@/lib/noteWork'

const props = defineProps<{
  /** Every row of the scope, unfiltered (regular and secret already merged in All). */
  rows: ListRow[]
  scope: NotesScope
  selectedKey: string | null
  /** project id → name, for the project chips and groups. */
  projectNames: Record<string, string>
  projectOptions: { value: string; label: string }[]
  /** First load not finished: placeholders instead of the list. */
  loading?: boolean
  /** No note at all (vs. none matching the filters). */
  emptyStore: boolean
  reloading?: boolean
  /** The vault is locked: the `gate` slot takes the list's place and the panel hides. */
  locked?: boolean
  /** The panel shows a note or a form; closed, the list takes its room. */
  panelOpen: boolean
  /** Save a note's new status (a Kanban drop); resolves false when it was not saved. */
  changeStatus: (row: ListRow, status: StatusKey) => Promise<boolean>
}>()

const search = defineModel<string>('search', { required: true })
/** '' = all projects, NO_PROJECT = none, else a project id. */
const project = defineModel<string>('project', { required: true })

const emit = defineEmits<{
  select: [row: ListRow]
  /** The full new order of that kind's notes. */
  reorder: [kind: NoteKind, ids: string[]]
  reload: []
  /** Esc with the panel open. */
  closePanel: []
}>()

const { t } = useI18n()
const { toast } = useToast()

const { applied: appliedSearch, flush: applySearch } = useDebouncedSearch(search)
// The list filters on the applied text; reveal() clears the box through the setter.
const listSearch = computed({
  get: () => appliedSearch.value,
  set: (text: string) => {
    search.value = text
  },
})
const { view, now, filters, groups, canDrag, toggleCollapsed, reveal } = useNoteListView(
  toRef(props, 'rows'),
  toRef(props, 'scope'),
  project,
  listSearch,
)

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

// ── View: List / Table / Kanban ──────────────────────────────────────────────

const viewMode = ref<ViewMode>(readViewMode(viewStorage()))
watch(viewMode, (v) => writeViewMode(viewStorage(), v))

const viewOptions = computed(() => [
  { value: 'list' as const, label: t('noteList.views.list'), icon: List },
  { value: 'table' as const, label: t('noteList.views.table'), icon: Table2 },
  { value: 'kanban' as const, label: t('noteList.views.kanban'), icon: Kanban },
])

const columns = ref(readColumns(viewStorage(), COLUMNS_KEY) ?? FACTORY_COLUMNS)
watch(columns, (c) => writeColumns(viewStorage(), COLUMNS_KEY, c))

/** Filtered and sorted, no groups: the Table's rows and the Kanban's cards. */
const sortedRows = computed(() =>
  sortRows(filterRows(props.rows, filters.value, appliedSearch.value, now.value), view.sort, view.statusOrder),
)

/** The rows the view holds, in its order (the List's collapsed groups included). */
const visibleRows = computed(() =>
  viewMode.value === 'list' ? shownGroups.value.flatMap((g) => g.rows) : sortedRows.value,
)

/** The Table / Kanban scroll box (the Kanban scrolls it sideways while a card is dragged). */
const viewScroll = ref<HTMLElement | null>(null)

const counts = computed(() => optionCounts(props.rows, filters.value, appliedSearch.value, now.value))
const filterGroups = computed(() => railFilterGroupCount(filters.value))

// ── The user's own default for the rail ──────────────────────────────────────

const rail = useSavedDefault<RailValues>({
  factory: FACTORY_RAIL,
  current: computed(() => railOf(view)),
  read: () => readRailDefault(viewStorage()),
  write: (v) => writeRailDefault(viewStorage(), v),
  same: sameRail,
  apply: (v) => {
    const next = railOf(v)
    view.filters = next.filters
    view.sort = next.sort
    view.group = next.group
    view.statusOrder = next.statusOrder
  },
})

function resetRail() {
  rail.reset()
  toast.success(t('noteList.rail.restored'))
}

function saveRail() {
  rail.save()
  toast.success(t('noteList.rail.saved'))
}

function forgetRail() {
  rail.forget()
  toast.success(t('noteList.rail.forgotten'))
}

// ── Narrow window ────────────────────────────────────────────────────────────

const narrow = useMediaQuery(NOTES_NARROW_QUERY)
const drawerOpen = ref(false)
watch(narrow, (on) => {
  if (!on) drawerOpen.value = false
})

useEventListener(window, 'keydown', (e: KeyboardEvent) => {
  const close = escClosesPanel({
    key: e.key,
    ime: isImeKey(e),
    defaultPrevented: e.defaultPrevented,
    modalOpen: hasOpenModal() || drawerOpen.value,
    typing: isTypingTarget(e.target as HTMLElement | null),
    panelOpen: props.panelOpen && !props.locked,
  })
  if (!close) return
  e.preventDefault()
  emit('closePanel')
})

defineExpose({
  /** The rows the list holds, in its order. */
  visibleRows,
  /** Show a note opened from elsewhere (clears what hides it, expands its group). */
  reveal: (key: string) => {
    // A search still waiting for its pause would hide the note once it applies.
    applySearch()
    reveal(key)
  },
})
</script>

<template>
  <div class="relative flex h-full min-h-0 w-full overflow-hidden bg-background text-foreground">
    <aside v-if="!narrow" class="flex w-[240px] shrink-0 flex-col border-r border-border bg-background" :aria-label="t('noteList.rail.label')">
      <NotesRail
        v-model:filters="view.filters"
        v-model:sort="view.sort"
        v-model:group="view.group"
        v-model:status-order="view.statusOrder"
        :counts="counts"
        :scope="scope"
        :can-drag="canDrag"
        :buttons="rail.buttons.value"
        @reset="resetRail"
        @save-default="saveRail"
        @forget-default="forgetRail"
      />
    </aside>

    <section class="flex min-w-0 flex-1 flex-col bg-card">
      <div class="flex shrink-0 items-center gap-2 border-b border-border px-3 py-2.5">
        <Button v-if="narrow" variant="outline" size="sm" class="shrink-0" @click="drawerOpen = true">
          <ListFilter class="h-3.5 w-3.5" />
          {{ t('noteList.filters') }}
          <CountPill v-if="filterGroups" size="sm" tone="primary" class="tabular-nums">
            {{ filterGroups }}
          </CountPill>
        </Button>
        <div class="relative min-w-0 flex-1">
          <Search
            class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <Input
            v-model="search"
            leading-icon
            trailing-action
            :placeholder="scope === 'secret' ? t('secretNotes.search') : t('item.searchPlaceholder')"
            :aria-label="t('common.search')"
            @keydown.enter="enterUnlessIme($event, applySearch)"
          />
          <button
            v-if="search"
            type="button"
            class="absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
            :title="t('item.clearSearch')"
            :aria-label="t('item.clearSearch')"
            @click="search = ''"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </div>
        <!-- A secret note is found by its title only (its content is never listed). -->
        <InfoTip v-if="scope !== 'regular'" :text="t('notesScope.searchHint')" />
        <div class="w-48 min-w-0 shrink">
          <AppSelect v-model="project" :options="projectOptions" size="sm" :aria-label="t('item.fieldProject')">
            <template #leading>
              <Folder class="h-3.5 w-3.5 text-muted-foreground" />
            </template>
          </AppSelect>
        </div>
        <!-- Reload from the DB (the MCP sidecar writes without events). -->
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :disabled="reloading"
          :title="t('item.reload')"
          :aria-label="t('item.reload')"
          @click="emit('reload')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': reloading }" />
        </Button>
        <slot name="toolbar-extra" />
      </div>

      <div class="flex min-h-9 shrink-0 items-center gap-2 border-b border-border px-3 py-1.5">
        <SegmentedControl
          v-model="viewMode"
          :options="viewOptions"
          :stretch="false"
          radio
          :aria-label="t('noteList.views.label')"
        />
        <NoteFilterChips v-model:filters="view.filters" :linked-on="scope !== 'secret'" class="min-w-0 flex-1" />
        <span
          class="ml-auto shrink-0 text-2xs tabular-nums text-muted-foreground"
          :title="t('noteList.shownOfTotal', { shown: visibleRows.length, total: rows.length }, rows.length)"
        >
          {{ visibleRows.length }}/{{ rows.length }}
        </span>
        <NoteColumnsPopover v-if="viewMode === 'table'" v-model="columns" />
      </div>

      <div class="relative flex min-h-0 flex-1 flex-col">
        <div v-if="locked" class="flex min-h-0 flex-1 overflow-y-auto">
          <slot name="gate" />
        </div>
        <NoteListPanel
          v-else-if="viewMode === 'list'"
          :rows="rows"
          :groups="shownGroups"
          :group-by="view.group"
          :collapsed="view.collapsed"
          :can-drag="canDrag"
          :selected-key="selectedKey"
          :project-names="projectNames"
          :now="now"
          :loading="loading"
          :empty-store="emptyStore"
          @select="emit('select', $event)"
          @reorder="(kind, ids) => emit('reorder', kind, ids)"
          @toggle-group="toggleCollapsed"
        >
          <template #before><slot name="before" /></template>
          <template #empty><slot name="empty" /></template>
          <template #group-actions="{ group, label }">
            <slot name="group-actions" :group="group" :label="label" />
          </template>
        </NoteListPanel>
        <div v-else ref="viewScroll" class="min-h-0 flex-1 overflow-auto px-2 py-2">
          <slot name="before" />
          <div v-if="loading" class="space-y-2 px-1 py-2">
            <Skeleton v-for="i in 6" :key="i" class="h-8 w-full rounded" />
          </div>
          <slot v-else-if="emptyStore" name="empty" />
          <NoteKanban
            v-else-if="viewMode === 'kanban'"
            v-model:status-order="view.statusOrder"
            :rows="sortedRows"
            :selected-key="selectedKey"
            :project-names="projectNames"
            :now="now"
            :change-status="changeStatus"
            :scroller="viewScroll"
            @select="emit('select', $event)"
          />
          <p v-else-if="sortedRows.length === 0" class="px-3 py-8 text-center text-2xs text-muted-foreground">
            {{ t('item.noResults') }}
          </p>
          <NoteTable
            v-else
            v-model:columns="columns"
            :rows="sortedRows"
            :selected-key="selectedKey"
            :project-names="projectNames"
            :now="now"
            @select="emit('select', $event)"
          />
        </div>
        <!-- Narrow overlay covers the list only, so the toolbar and chips stay reachable. -->
        <div
          v-if="!locked && narrow && panelOpen"
          class="absolute inset-y-0 right-0 z-20 flex w-[400px] min-w-0 max-w-full border-l border-popover-border bg-card shadow-xl shadow-black/30"
        >
          <slot name="panel" />
        </div>
      </div>
    </section>

    <div v-if="!locked && !narrow && panelOpen" class="flex min-h-0 w-[400px] min-w-0 shrink-0 border-l border-border bg-card">
      <slot name="panel" />
    </div>

    <Drawer v-if="narrow" v-model:open="drawerOpen" side="left" size="sm" :title="t('noteList.filters')">
      <NotesRail
        v-model:filters="view.filters"
        v-model:sort="view.sort"
        v-model:group="view.group"
        v-model:status-order="view.statusOrder"
        :counts="counts"
        :scope="scope"
        :can-drag="canDrag"
        :buttons="rail.buttons.value"
        @reset="resetRail"
        @save-default="saveRail"
        @forget-default="forgetRail"
      />
    </Drawer>
  </div>
</template>
