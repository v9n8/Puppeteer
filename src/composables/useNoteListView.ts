// The Notes list's view: filters, sort, groups, status order and collapsed groups,
// remembered in localStorage (lib/noteListView). The scope and the project filter are
// never stored: they come from the host. Rows go filterRows → sortRows → groupRows.
import { computed, reactive, watch, type Ref } from 'vue'
import { useMinuteClock } from '@/composables/useMinuteClock'
import {
  activeFilterCount,
  canDragReorder,
  deadlineBucket,
  DEFAULT_STATUS_ORDER,
  DEFAULT_VIEW_STATE,
  filterRows,
  filtersHiding,
  groupRows,
  moveStatus,
  readViewState,
  sortRows,
  writeViewState,
  type GroupKey,
  type ListFilters,
  type ListRow,
  type ListViewState,
  type StatusKey,
} from '@/lib/noteListView'
import type { NotesScope } from '@/lib/noteWork'

/** `window.localStorage` itself throws when storage is blocked. */
function viewStorage(): Storage | null {
  try {
    return window.localStorage
  } catch {
    return null
  }
}

type StoredFilters = ListViewState['filters']

const copyFilters = (f: StoredFilters): StoredFilters =>
  ({ ...f, statuses: [...f.statuses], priorities: [...f.priorities], range: f.range && { ...f.range } })

function sameFilters(a: StoredFilters, b: StoredFilters): boolean {
  const asText = (f: StoredFilters) =>
    JSON.stringify([f.statuses, f.priorities, f.deadline, f.range?.from, f.range?.to, f.linked])
  return asText(a) === asText(b)
}

/** The key of the group `row` falls in under `group` (same keys as groupRows). */
function groupKeyOf(row: ListRow, group: GroupKey, now: Date): string {
  switch (group) {
    case 'status': return `status:${row.status ?? 'none'}`
    case 'project': return `project:${row.projectId ?? 'none'}`
    case 'deadline': return `deadline:${deadlineBucket(row, now)}`
    default: return 'all'
  }
}

export function useNoteListView(
  rows: Ref<ListRow[]>,
  scope: Ref<NotesScope>,
  project: Ref<string>,
  search: Ref<string>,
) {
  const view = reactive(readViewState(viewStorage()))
  /**
   * Filters reveal() loosened to show one row: `shown` is what it set, `saved` the user's
   * own set, which stays the stored one until the user changes the filters themselves.
   */
  let revealed: { saved: StoredFilters; shown: StoredFilters } | null = null
  watch(view, (s) => {
    if (revealed && sameFilters(s.filters, revealed.shown)) {
      writeViewState(viewStorage(), { ...s, filters: revealed.saved })
      return
    }
    revealed = null
    writeViewState(viewStorage(), s)
  }, { deep: true })

  const now = useMinuteClock()

  /**
   * The filters in force. The stored state is shared by every scope, so a Linked filter
   * set in Regular does not empty the Secret list, where it cannot be seen or cleared.
   */
  const filters = computed<ListFilters>(() => ({
    ...view.filters,
    linked: scope.value !== 'secret' && view.filters.linked,
    project: project.value,
  }))

  const filterCount = computed(() => activeFilterCount(filters.value))

  /** Filtered, sorted, grouped; project groups in first-seen order (the caller sorts them by name). */
  const groups = computed(() =>
    groupRows(
      sortRows(filterRows(rows.value, filters.value, search.value, now.value), view.sort, view.statusOrder),
      view.group,
      view.statusOrder,
      now.value,
    ),
  )

  const canDrag = computed(() => canDragReorder(view.sort, scope.value, view.group))

  const isCollapsed = (key: string) => view.collapsed.includes(key)

  function toggleCollapsed(key: string) {
    view.collapsed = isCollapsed(key) ? view.collapsed.filter((k) => k !== key) : [...view.collapsed, key]
  }

  /** "Clear filters": every filter off, the project back to All projects. */
  function clearFilters() {
    revealed = null
    view.filters = { ...DEFAULT_VIEW_STATE.filters, statuses: [], priorities: [] }
    project.value = ''
  }

  function moveStatusKey(key: StatusKey, delta: -1 | 1) {
    view.statusOrder = moveStatus(view.statusOrder, key, delta)
  }

  function resetStatusOrder() {
    view.statusOrder = [...DEFAULT_STATUS_ORDER]
  }

  /**
   * Show a row opened from elsewhere: only the search and the filter groups that hide it
   * are cleared, and the stored filters stay the user's own; its group is expanded.
   */
  function reveal(key: string) {
    const row = rows.value.find((r) => r.key === key)
    if (!row) return
    const hiding = filtersHiding(row, filters.value, search.value, now.value)
    if (hiding.some((g) => g !== 'project' && g !== 'search')) {
      const saved = revealed?.saved ?? copyFilters(view.filters)
      const next = copyFilters(view.filters)
      if (hiding.includes('statuses')) next.statuses = []
      if (hiding.includes('priorities')) next.priorities = []
      if (hiding.includes('deadline')) {
        next.deadline = 'all'
        next.range = null
      }
      if (hiding.includes('linked')) next.linked = false
      view.filters = next
      revealed = { saved, shown: copyFilters(next) }
    }
    if (hiding.includes('project')) project.value = ''
    if (hiding.includes('search')) search.value = ''
    const group = groupKeyOf(row, view.group, now.value)
    if (isCollapsed(group)) toggleCollapsed(group)
  }

  return {
    view,
    now,
    filterCount,
    groups,
    canDrag,
    isCollapsed,
    toggleCollapsed,
    clearFilters,
    moveStatusKey,
    resetStatusOrder,
    reveal,
  }
}
