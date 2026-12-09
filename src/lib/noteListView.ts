// The Notes list's pure logic: one row shape for regular and secret notes, then
// filter → sort → group, the drag-order merge and the remembered view state. The UI
// (useNoteListView, NoteListPanel) only wires these together. Kept free of Vue /
// Tauri / `@/` imports so `node --test` can load it.
import { localYmd } from './dateFormat.ts'
import {
  deadlinePassedAt,
  isValidYmd,
  NOTE_PRIORITIES,
  workFields,
  type NoteKind,
  type NotePriority,
  type NotesScope,
  type NoteStatus,
  type NoteWorkFields,
} from './noteWork.ts'

/** Project filter value for notes without a project (same as ItemListPane.vue). */
export const NO_PROJECT = '__none__'

export interface ListRow extends NoteWorkFields {
  kind: NoteKind
  id: string
  /** `${kind}:${id}`: ids of the two kinds never collide in one list. */
  key: string
  /** '' falls back to "Untitled" when rendered. */
  title: string
  /** The body's first prose lines after the title; '' for a secret note. */
  preview: string
  projectId: string | null
  /** 0 for a secret note. */
  linkedRunCount: number
  position: number
  createdAt: string
  updatedAt: string
  /** Lower-cased text the search matches: regular = title + content, secret = title only. */
  hay: string
}

export interface NoteRowInput extends Partial<NoteWorkFields> {
  id: string
  title: string
  content: string
  project_id: string | null
  position: number
  created_at: string
  updated_at: string
  linked_run_count: number
}

export interface SecretRowInput extends Partial<NoteWorkFields> {
  id: string
  title: string
  project_id: string | null
  position: number
  created_at: string
  updated_at: string
}

/** Inline markdown markers out of one line (as lib/remoteNotes `notePreview`): links keep their text. */
function plainInline(line: string): string {
  return line
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1') // [text](url), ![alt](src)
    .replace(/[*`~]+/g, '') // bold / italic, code, strike
    .replace(/(^|\W)_+(?=\S)/g, '$1') // _italic_ / __bold__, not snake_case
    .replace(/(\S)_+(?=\W|$)/g, '$1')
    .trim()
}

// Same as `firstLine` in lib/itemText.ts (plus the inline markers), which imports i18n
// and so cannot load under node.
function firstLine(text: string): string {
  const line = text.split('\n').find((l) => l.trim()) ?? ''
  // A code fence line is markup only.
  if (/^\s*(```|~~~)/.test(line)) return ''
  return plainInline(line
    .replace(/^\s*[-*+]\s+\[[ xX]\]\s*/, '') // checklist marker
    .replace(/^\s*[-*+]\s+/, '') // bullet
    .replace(/^\s*\d+[.)]\s+/, '') // numbered
    .replace(/^\s*#{1,6}\s+/, '') // heading
    .replace(/^\s*>\s?/, '')) // quote
}

/** A regular note's row; title / preview as the old sidebar row (items/itemRow.ts). */
export function noteListRow(n: NoteRowInput): ListRow {
  const ownTitle = n.title.trim()
  const lines = n.content.split('\n').map(firstLine).filter(Boolean)
  return {
    ...workFields(n),
    kind: 'note',
    id: n.id,
    key: `note:${n.id}`,
    title: ownTitle || lines[0] || '',
    // With the title taken from the body, its first line is not repeated.
    preview: (ownTitle ? lines : lines.slice(1)).join(' '),
    projectId: n.project_id,
    linkedRunCount: n.linked_run_count,
    position: n.position,
    createdAt: n.created_at,
    updatedAt: n.updated_at,
    hay: `${n.title}\n${n.content}`.toLowerCase(),
  }
}

/** A secret note's row: its content is never listed, so neither preview nor search see it. */
export function secretListRow(m: SecretRowInput): ListRow {
  return {
    ...workFields(m),
    kind: 'secret',
    id: m.id,
    key: `secret:${m.id}`,
    title: m.title.trim(),
    preview: '',
    projectId: m.project_id,
    linkedRunCount: 0,
    position: m.position,
    createdAt: m.created_at,
    updatedAt: m.updated_at,
    hay: m.title.toLowerCase(),
  }
}

// ── Filters ──────────────────────────────────────────────────────────────

export type StatusKey = NoteStatus | 'none'
export type PriorityKey = NotePriority | 'none'
export type DeadlineFilter = 'all' | 'overdue' | 'today' | 'next7' | 'none' | 'range'

export interface ListFilters {
  /** Empty = any status; 'none' = not a task. */
  statuses: StatusKey[]
  /** Empty = any priority; 'none' = no priority. */
  priorities: PriorityKey[]
  deadline: DeadlineFilter
  /** Inclusive `YYYY-MM-DD` bounds of `deadline: 'range'`; '' = open end. */
  range: { from: string; to: string } | null
  /** Only regular notes linked to a session. */
  linked: boolean
  /** '' = all projects, NO_PROJECT = none, else a project id. Never stored. */
  project: string
}

export const EMPTY_FILTERS: ListFilters = {
  statuses: [],
  priorities: [],
  deadline: 'all',
  range: null,
  linked: false,
  project: '',
}

const STATUS_KEYS: readonly StatusKey[] = ['todo', 'in_progress', 'done', 'none']
const PRIORITY_KEYS: readonly PriorityKey[] = [...NOTE_PRIORITIES, 'none']
const DEADLINE_FILTERS: readonly DeadlineFilter[] = ['all', 'overdue', 'today', 'next7', 'none', 'range']

const statusKey = (r: NoteWorkFields): StatusKey => r.status ?? 'none'
const priorityKey = (r: NoteWorkFields): PriorityKey => r.priority ?? 'none'

/** `YYYY-MM-DD` of `now`'s day plus `days`. */
const dayOffset = (now: Date, days: number) =>
  localYmd(new Date(now.getFullYear(), now.getMonth(), now.getDate() + days))

function isPassed(r: NoteWorkFields, now: Date): boolean {
  return !!r.due_date && now.getTime() >= deadlinePassedAt(r.due_date, r.due_time).getTime()
}

/** A range filter with neither end set does not filter. */
const rangeIsSet = (f: ListFilters) => !!f.range && (!!f.range.from || !!f.range.to)

function matchesDeadline(r: ListRow, f: ListFilters, now: Date): boolean {
  const date = r.due_date && isValidYmd(r.due_date) ? r.due_date : null
  switch (f.deadline) {
    case 'overdue':
      return !!date && r.status !== 'done' && isPassed(r, now)
    case 'today':
      return date === localYmd(now) && !isPassed(r, now)
    case 'next7':
      return !!date && !isPassed(r, now) && date <= dayOffset(now, 7)
    case 'none':
      return !date
    case 'range': {
      if (!f.range || !rangeIsSet(f)) return true
      const { from, to } = f.range
      return !!date && (!from || date >= from) && (!to || date <= to)
    }
    default:
      return true
  }
}

function matchesProject(r: ListRow, project: string): boolean {
  if (!project) return true
  if (project === NO_PROJECT) return !r.projectId
  return r.projectId === project
}

/** Every active filter must match (AND); search matches `hay` (secret: title only). */
export function filterRows(rows: ListRow[], f: ListFilters, search: string, now: Date): ListRow[] {
  const q = search.trim().toLowerCase()
  return rows.filter((r) =>
    (!f.statuses.length || f.statuses.includes(statusKey(r)))
    && (!f.priorities.length || f.priorities.includes(priorityKey(r)))
    && matchesDeadline(r, f, now)
    && (!f.linked || (r.kind === 'note' && r.linkedRunCount > 0))
    && matchesProject(r, f.project)
    && (!q || r.hay.includes(q)),
  )
}

/** A filter group of ListFilters, or the search box. */
export type FilterGroup = 'statuses' | 'priorities' | 'deadline' | 'linked' | 'project' | 'search'

/**
 * The filter groups (and the search) that keep `row` out of filterRows. Groups combine
 * with AND, so clearing exactly these shows the row and leaves every other filter as set.
 */
export function filtersHiding(row: ListRow, f: ListFilters, search: string, now: Date): FilterGroup[] {
  const hides = (part: Partial<ListFilters>, q = '') => !filterRows([row], { ...EMPTY_FILTERS, ...part }, q, now).length
  const parts: [FilterGroup, Partial<ListFilters>][] = [
    ['statuses', { statuses: f.statuses }],
    ['priorities', { priorities: f.priorities }],
    ['deadline', { deadline: f.deadline, range: f.range }],
    ['linked', { linked: f.linked }],
    ['project', { project: f.project }],
  ]
  const groups = parts.filter(([, part]) => hides(part)).map(([group]) => group)
  if (hides({}, search)) groups.push('search')
  return groups
}

/** One per active group (status, priority, deadline, linked, project): the "Clear filters (n)" count. */
export function activeFilterCount(f: ListFilters): number {
  const deadlineOn = f.deadline !== 'all' && (f.deadline !== 'range' || rangeIsSet(f))
  return [f.statuses.length > 0, f.priorities.length > 0, deadlineOn, f.linked, !!f.project].filter(Boolean).length
}

// ── Sort ─────────────────────────────────────────────────────────────────

export type SortKey = 'deadline' | 'priority' | 'status' | 'updated' | 'created' | 'manual'

export const DEFAULT_STATUS_ORDER: StatusKey[] = ['todo', 'in_progress', 'done', 'none']

/** A stored status order: exactly the four keys once each, else the default. */
export function normalizeStatusOrder(raw: unknown): StatusKey[] {
  if (
    Array.isArray(raw)
    && raw.length === STATUS_KEYS.length
    && STATUS_KEYS.every((k) => raw.includes(k))
  ) {
    return [...(raw as StatusKey[])]
  }
  return [...DEFAULT_STATUS_ORDER]
}

/** `key` one step up (-1) or down (+1); unchanged at either end. */
export function moveStatus(order: StatusKey[], key: StatusKey, delta: -1 | 1): StatusKey[] {
  const next = [...order]
  const from = next.indexOf(key)
  const to = from + delta
  if (from < 0 || to < 0 || to >= next.length) return next
  next[from] = next[to]
  next[to] = key
  return next
}

/** Sort key of a deadline: a date-only one sorts after the timed ones of its day. */
const deadlineKey = (r: NoteWorkFields) => (r.due_date ? `${r.due_date} ${r.due_time ?? '24:00'}` : null)

/** Timestamps of both kinds may differ in format, so compare them as times. */
const timeOf = (iso: string) => {
  const ms = Date.parse(iso)
  return Number.isNaN(ms) ? 0 : ms
}

interface SortItem {
  row: ListRow
  deadline: string | null
  updated: number
  created: number
  status: number
}

/** null / missing always last. */
function nullsLast<T extends string | number>(a: T | null, b: T | null): number {
  if (a === b) return 0
  if (a === null) return 1
  if (b === null) return -1
  return a < b ? -1 : 1
}

function byTies(a: SortItem, b: SortItem): number {
  return nullsLast(a.deadline, b.deadline)
    || nullsLast(a.row.priority, b.row.priority)
    || b.updated - a.updated
}

function byKey(sort: SortKey, a: SortItem, b: SortItem): number {
  switch (sort) {
    case 'deadline': return nullsLast(a.deadline, b.deadline)
    case 'priority': return nullsLast(a.row.priority, b.row.priority)
    case 'status': return a.status - b.status
    case 'updated': return b.updated - a.updated
    case 'created': return b.created - a.created
    // Manual in All: regular notes first, each kind by its own position.
    case 'manual':
      return (a.row.kind === b.row.kind ? 0 : a.row.kind === 'note' ? -1 : 1) || a.row.position - b.row.position
  }
}

/** A sorted copy; ties break by deadline → priority → last edited (newest first). */
export function sortRows(rows: ListRow[], sort: SortKey, statusOrder: StatusKey[]): ListRow[] {
  const order = normalizeStatusOrder(statusOrder)
  const items: SortItem[] = rows.map((row) => ({
    row,
    deadline: deadlineKey(row),
    updated: timeOf(row.updatedAt),
    created: timeOf(row.createdAt),
    status: order.indexOf(statusKey(row)),
  }))
  items.sort((a, b) => byKey(sort, a, b) || byTies(a, b))
  return items.map((i) => i.row)
}

// ── Groups ───────────────────────────────────────────────────────────────

export type GroupKey = 'status' | 'project' | 'deadline' | 'none'
export type DeadlineBucket = 'overdue' | 'today' | 'next7' | 'later' | 'none'

const BUCKETS: readonly DeadlineBucket[] = ['overdue', 'today', 'next7', 'later', 'none']

/**
 * The deadline group of a note (DEC-14): a passed deadline is 'overdue' even when done
 * (rendered as done), 'next7' is tomorrow … today + 7.
 */
export function deadlineBucket(f: NoteWorkFields, now: Date): DeadlineBucket {
  if (!f.due_date || !isValidYmd(f.due_date)) return 'none'
  if (isPassed(f, now)) return 'overdue'
  if (f.due_date === localYmd(now)) return 'today'
  return f.due_date <= dayOffset(now, 7) ? 'next7' : 'later'
}

export interface RowGroup {
  /** 'status:todo' | 'project:<id>' | 'project:none' | 'deadline:overdue' | 'all'. */
  key: string
  rows: ListRow[]
}

function collect(rows: ListRow[], keyOf: (r: ListRow) => string, order: string[]): RowGroup[] {
  const map = new Map<string, ListRow[]>(order.map((k) => [k, []]))
  for (const r of rows) {
    const key = keyOf(r)
    if (!map.has(key)) map.set(key, [])
    map.get(key)!.push(r)
  }
  return [...map].filter(([, list]) => list.length > 0).map(([key, list]) => ({ key, rows: list }))
}

/**
 * Groups of already sorted rows, in a fixed order, empty groups dropped. Project groups
 * come in order of first appearance with "No project" last; the caller orders them by
 * project name.
 */
export function groupRows(rows: ListRow[], group: GroupKey, statusOrder: StatusKey[], now: Date): RowGroup[] {
  switch (group) {
    case 'status':
      return collect(rows, (r) => `status:${statusKey(r)}`, normalizeStatusOrder(statusOrder).map((k) => `status:${k}`))
    case 'deadline':
      return collect(rows, (r) => `deadline:${deadlineBucket(r, now)}`, BUCKETS.map((b) => `deadline:${b}`))
    case 'project': {
      const groups = collect(rows, (r) => `project:${r.projectId ?? 'none'}`, [])
      return [...groups.filter((g) => g.key !== 'project:none'), ...groups.filter((g) => g.key === 'project:none')]
    }
    default:
      return rows.length ? [{ key: 'all', rows: [...rows] }] : []
  }
}

// ── Manual order ─────────────────────────────────────────────────────────

/** Drag-to-reorder needs one kind in one flat list in its own order (DEC-7). */
export function canDragReorder(sort: SortKey, scope: NotesScope, group: GroupKey): boolean {
  return sort === 'manual' && scope !== 'all' && group === 'none'
}

/** The one id that moved between two orders of the same ids, and the neighbour it moved next to. */
function singleMove(before: string[], after: string[]): { id: string; anchor: string; place: 'before' | 'after' } | null {
  let i = 0
  while (i < before.length && before[i] === after[i]) i++
  let j = before.length - 1
  while (j > i && before[j] === after[j]) j--
  if (i >= j) return null
  // Moved up: the last of the changed span is now first.
  if (after[i] === before[j] && before.slice(i, j).every((id, k) => id === after[i + 1 + k])) {
    return { id: after[i], anchor: after[i + 1], place: 'before' }
  }
  // Moved down: the first of the changed span is now last.
  if (after[j] === before[i] && before.slice(i + 1, j + 1).every((id, k) => id === after[i + k])) {
    return { id: after[j], anchor: after[j - 1], place: 'after' }
  }
  return null
}

/**
 * The full order of one kind after a drag in a filtered list (DEC-7): the moved note lands
 * next to its visible neighbour, every other note (hidden ones included) keeps its order.
 * Two swapped neighbours read as the lower one moved up. Several moves at once fall back to
 * filling the visible notes' slots in their new order.
 */
export function mergeManualOrder(allIds: string[], visibleAfterMove: string[]): string[] {
  const visible = new Set(visibleAfterMove)
  const before = allIds.filter((id) => visible.has(id))
  const after = visibleAfterMove.filter((id) => allIds.includes(id))
  if (before.length !== after.length) return [...allIds]
  const move = singleMove(before, after)
  if (move) {
    const rest = allIds.filter((id) => id !== move.id)
    const at = rest.indexOf(move.anchor) + (move.place === 'after' ? 1 : 0)
    rest.splice(at, 0, move.id)
    return rest
  }
  let next = 0
  return allIds.map((id) => (visible.has(id) ? after[next++] : id))
}

// ── View state (localStorage) ────────────────────────────────────────────

export interface ListViewState {
  filters: Omit<ListFilters, 'project'>
  sort: SortKey
  group: GroupKey
  statusOrder: StatusKey[]
  /** Keys of the collapsed groups (`RowGroup.key`). */
  collapsed: string[]
}

const SORT_KEYS: readonly SortKey[] = ['deadline', 'priority', 'status', 'updated', 'created', 'manual']
const GROUP_KEYS: readonly GroupKey[] = ['status', 'project', 'deadline', 'none']

export const DEFAULT_VIEW_STATE: ListViewState = {
  filters: { statuses: [], priorities: [], deadline: 'all', range: null, linked: false },
  sort: 'deadline',
  group: 'status',
  statusOrder: [...DEFAULT_STATUS_ORDER],
  collapsed: ['status:done'],
}

export const VIEW_STATE_KEY = 'puppeteer.notesListView'

function defaultViewState(): ListViewState {
  const d = DEFAULT_VIEW_STATE
  return {
    filters: { ...d.filters, statuses: [...d.filters.statuses], priorities: [...d.filters.priorities] },
    sort: d.sort,
    group: d.group,
    statusOrder: [...d.statusOrder],
    collapsed: [...d.collapsed],
  }
}

/** The allowed values of `raw` (an array), each once; anything else → []. */
function pickAll<T>(raw: unknown, allowed: readonly T[]): T[] {
  if (!Array.isArray(raw)) return []
  return allowed.filter((v) => raw.includes(v))
}

function pickOne<T>(raw: unknown, allowed: readonly T[], fallback: T): T {
  return allowed.includes(raw as T) ? (raw as T) : fallback
}

function readRange(raw: unknown): { from: string; to: string } | null {
  if (!raw || typeof raw !== 'object') return null
  const { from, to } = raw as Record<string, unknown>
  const ok = (v: unknown): v is string => typeof v === 'string' && (v === '' || isValidYmd(v))
  return ok(from) && ok(to) ? { from, to } : null
}

/** The stored view state; a missing, broken or unreadable value gives the defaults, field by field. */
export function readViewState(storage: Pick<Storage, 'getItem'> | null): ListViewState {
  const fallback = defaultViewState()
  let raw: unknown
  try {
    const text = storage?.getItem(VIEW_STATE_KEY)
    if (!text) return fallback
    raw = JSON.parse(text)
  } catch {
    return fallback // storage unavailable or not JSON: start from the defaults
  }
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return fallback
  const s = raw as Record<string, unknown>
  const f = s.filters && typeof s.filters === 'object' ? (s.filters as Record<string, unknown>) : {}
  return {
    filters: {
      statuses: pickAll(f.statuses, STATUS_KEYS),
      priorities: pickAll(f.priorities, PRIORITY_KEYS),
      deadline: pickOne(f.deadline, DEADLINE_FILTERS, fallback.filters.deadline),
      range: readRange(f.range),
      linked: f.linked === true,
    },
    sort: pickOne(s.sort, SORT_KEYS, fallback.sort),
    group: pickOne(s.group, GROUP_KEYS, fallback.group),
    statusOrder: normalizeStatusOrder(s.statusOrder),
    collapsed: Array.isArray(s.collapsed)
      ? [...new Set(s.collapsed.filter((k): k is string => typeof k === 'string'))]
      : fallback.collapsed,
  }
}

/** Store the view state: only the listed fields, never the scope or the project filter. */
export function writeViewState(storage: Pick<Storage, 'setItem'> | null, s: ListViewState): void {
  const { statuses, priorities, deadline, range, linked } = s.filters
  const stored: ListViewState = {
    filters: { statuses, priorities, deadline, range, linked },
    sort: s.sort,
    group: s.group,
    statusOrder: s.statusOrder,
    collapsed: s.collapsed,
  }
  try {
    storage?.setItem(VIEW_STATE_KEY, JSON.stringify(stored))
  } catch {
    /* storage unavailable or full: the view state lives for this window only */
  }
}
