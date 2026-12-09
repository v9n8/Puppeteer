// The Notes rail's pure logic (components/notes/NotesRail, NotesBrowser): the rail's
// values and the user's own default for them, the count next to every option, the
// chips of the filters in force and the rail's collapsed sections. Kept free of Vue /
// Tauri / `@/` imports so `node --test` can load it.
import {
  activeFilterCount,
  DEFAULT_VIEW_STATE,
  filterRows,
  readViewState,
  type DeadlineFilter,
  type GroupKey,
  type ListFilters,
  type ListRow,
  type ListViewState,
  type PriorityKey,
  type SortKey,
  type StatusKey,
} from './noteListView.ts'

/** The window is narrower than this: the rail moves into a drawer, the panel lies over the list. */
export const NOTES_NARROW_QUERY = '(max-width: 1099px)'

export type RailFilters = ListViewState['filters']

/** What the rail sets and "Set as default" keeps: never the search, the project or the view. */
export interface RailValues {
  filters: RailFilters
  sort: SortKey
  group: GroupKey
  statusOrder: StatusKey[]
}

export const RAIL_DEFAULT_KEY = 'puppeteer.notesListDefault'
export const RAIL_COLLAPSED_KEY = 'puppeteer.notesRailCollapsed'

/** A copy of the rail's part of a view state. */
export function railOf(view: RailValues): RailValues {
  const f = view.filters
  return {
    filters: {
      statuses: [...f.statuses],
      priorities: [...f.priorities],
      deadline: f.deadline,
      range: f.range && { ...f.range },
      linked: f.linked,
    },
    sort: view.sort,
    group: view.group,
    statusOrder: [...view.statusOrder],
  }
}

export const FACTORY_RAIL: RailValues = railOf(DEFAULT_VIEW_STATE)

/** Picks compare as sets; a date range only counts while the Date range filter is on. */
export function sameRail(a: RailValues, b: RailValues): boolean {
  const key = (v: RailValues) => {
    const f = v.filters
    const range = f.deadline === 'range' ? [f.range?.from ?? '', f.range?.to ?? ''] : null
    return JSON.stringify([
      f.statuses.map(String).sort(),
      f.priorities.map(String).sort(),
      f.deadline,
      range,
      f.linked,
      v.sort,
      v.group,
      v.statusOrder,
    ])
  }
  return key(a) === key(b)
}

/** The stored default; null when none is set or it is unreadable. */
export function readRailDefault(storage: Pick<Storage, 'getItem'> | null): RailValues | null {
  let text = ''
  try {
    text = storage?.getItem(RAIL_DEFAULT_KEY) ?? ''
    const parsed: unknown = text ? JSON.parse(text) : null
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return null
  } catch {
    return null // storage unavailable or not JSON: no default of the user's own
  }
  // readViewState reads one key only: handing it this value checks every field the same way.
  return railOf(readViewState({ getItem: () => text }))
}

/** Store the default; null removes it. */
export function writeRailDefault(storage: Pick<Storage, 'setItem' | 'removeItem'> | null, v: RailValues | null): void {
  try {
    if (v) storage?.setItem(RAIL_DEFAULT_KEY, JSON.stringify(railOf(v)))
    else storage?.removeItem(RAIL_DEFAULT_KEY)
  } catch {
    /* storage unavailable or full: the default lives for this window only */
  }
}

/**
 * The rail's foot: Reset and Set as default are off while the values equal the default
 * in force (the user's own, else the original); "Clear my default" shows only for a
 * default of the user's own that differs from the original.
 */
export function defaultButtons<T>(
  current: T,
  mine: T | null,
  factory: T,
  same: (a: T, b: T) => boolean,
): { canReset: boolean; canSave: boolean; canForget: boolean } {
  const atDefault = same(current, mine ?? factory)
  return { canReset: !atDefault, canSave: !atDefault, canForget: mine !== null && !same(mine, factory) }
}

export interface OptionCounts {
  statuses: Record<StatusKey, number>
  priorities: Record<string, number>
  deadline: Record<DeadlineFilter, number>
  linked: number
}

const STATUSES: StatusKey[] = ['none', 'todo', 'in_progress', 'done']
const PRIORITIES: PriorityKey[] = [1, 2, 3, 'none']
const DEADLINES: DeadlineFilter[] = ['all', 'overdue', 'today', 'next7', 'none', 'range']

/**
 * How many notes each option would show: every other filter, the project and the search
 * as set, the option's own group replaced by that option alone.
 */
export function optionCounts(rows: ListRow[], f: ListFilters, search: string, now: Date): OptionCounts {
  const count = (part: Partial<ListFilters>) => filterRows(rows, { ...f, ...part }, search, now).length
  return {
    statuses: Object.fromEntries(STATUSES.map((s) => [s, count({ statuses: [s] })])) as Record<StatusKey, number>,
    priorities: Object.fromEntries(PRIORITIES.map((p) => [String(p), count({ priorities: [p] })])),
    deadline: Object.fromEntries(DEADLINES.map((d) => [d, count({ deadline: d })])) as Record<DeadlineFilter, number>,
    linked: count({ linked: true }),
  }
}

/** One removable chip per filter in force; `value` is the option (priorities as text). */
export type FilterChip = { group: 'statuses' | 'priorities' | 'deadline' | 'linked'; value: string }

/** The chips of the filters in force; `linkedOn` = the Linked filter applies in this scope. */
export function activeChips(f: RailFilters, linkedOn: boolean): FilterChip[] {
  const chips: FilterChip[] = [
    ...f.statuses.map((s): FilterChip => ({ group: 'statuses', value: s })),
    ...f.priorities.map((p): FilterChip => ({ group: 'priorities', value: String(p) })),
  ]
  // A Date range with neither end set does not filter, so it has no chip.
  const rangeSet = !!f.range && (!!f.range.from || !!f.range.to)
  if (f.deadline !== 'all' && (f.deadline !== 'range' || rangeSet)) chips.push({ group: 'deadline', value: f.deadline })
  if (linkedOn && f.linked) chips.push({ group: 'linked', value: 'linked' })
  return chips
}

/** `f` without the one filter `chip` stands for. */
export function dropChip(f: RailFilters, chip: FilterChip): RailFilters {
  switch (chip.group) {
    case 'statuses': return { ...f, statuses: f.statuses.filter((s) => s !== chip.value) }
    case 'priorities': return { ...f, priorities: f.priorities.filter((p) => String(p) !== chip.value) }
    case 'deadline': return { ...f, deadline: 'all', range: null }
    case 'linked': return { ...f, linked: false }
  }
}

/** The rail's "Filters" badge: one per filter group in force; the project is the toolbar's. */
export function railFilterGroupCount(f: ListFilters): number {
  return activeFilterCount({ ...f, project: '' })
}

/** The rail's collapsed sections; anything unreadable → none. */
export function readRailCollapsed(storage: Pick<Storage, 'getItem'> | null): string[] {
  try {
    const raw: unknown = JSON.parse(storage?.getItem(RAIL_COLLAPSED_KEY) ?? '[]')
    return Array.isArray(raw) ? [...new Set(raw.filter((k): k is string => typeof k === 'string'))] : []
  } catch {
    return []
  }
}

export function writeRailCollapsed(storage: Pick<Storage, 'setItem'> | null, ids: string[]): void {
  try {
    storage?.setItem(RAIL_COLLAPSED_KEY, JSON.stringify(ids))
  } catch {
    /* storage unavailable or full: the sections open again next time */
  }
}
