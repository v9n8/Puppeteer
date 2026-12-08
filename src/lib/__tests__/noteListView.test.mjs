// Unit tests for lib/noteListView.ts (the Notes list: rows, filters, sorts, groups,
// drag order, remembered view state) and the deadline half of lib/noteWork.ts.
// Run: node --test src/lib/__tests__/noteListView.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { deadlineLabel, deadlinePassedAt, deadlineState } from '../noteWork.ts'
import {
  DEFAULT_STATUS_ORDER,
  DEFAULT_VIEW_STATE,
  EMPTY_FILTERS,
  NO_PROJECT,
  VIEW_STATE_KEY,
  activeFilterCount,
  canDragReorder,
  deadlineBucket,
  filterRows,
  filtersHiding,
  groupRows,
  mergeManualOrder,
  moveStatus,
  normalizeStatusOrder,
  noteListRow,
  readViewState,
  secretListRow,
  sortRows,
  writeViewState,
} from '../noteListView.ts'

// Fixed "now": Tuesday 2026-12-08 10:00 local time.
const NOW = new Date(2026, 11, 8, 10, 0)
const WORDS = { today: 'Today', tomorrow: 'Tomorrow' }
const work = (due_date = null, due_time = null, priority = null, status = null) => ({ due_date, due_time, priority, status })

const note = (id, fields = {}, extra = {}) =>
  noteListRow({
    id,
    title: id,
    content: '',
    project_id: null,
    position: 0,
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    linked_run_count: 0,
    ...fields,
    ...extra,
  })
const secret = (id, fields = {}, extra = {}) =>
  secretListRow({
    id,
    title: id,
    project_id: null,
    position: 0,
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    ...fields,
    ...extra,
  })
const ids = (rows) => rows.map((r) => r.id)
const filters = (over) => ({ ...EMPTY_FILTERS, ...over })

// ── noteWork: deadline ──────────────────────────────────────────────────

test('deadlinePassedAt: timed at its minute, date-only at the next midnight', () => {
  assert.equal(deadlinePassedAt('2026-12-08', '17:00').getTime(), new Date(2026, 11, 8, 17, 0).getTime())
  assert.equal(deadlinePassedAt('2026-12-08', null).getTime(), new Date(2026, 11, 9, 0, 0).getTime())
  assert.equal(deadlinePassedAt('2026-12-31', null).getTime(), new Date(2027, 0, 1).getTime())
  assert.ok(Number.isNaN(deadlinePassedAt('2026-02-30', null).getTime()))
  assert.ok(Number.isNaN(deadlinePassedAt('2026-12-08', '24:00').getTime()))
})

test('deadlineState classifies against a fixed now (AC-070)', () => {
  assert.equal(deadlineState(work('2026-12-08', '09:00', null, 'todo'), NOW), 'overdue')
  assert.equal(deadlineState(work('2026-12-08', '09:00'), NOW), 'overdue')
  assert.equal(deadlineState(work('2026-12-08'), NOW), 'today')
  assert.equal(deadlineState(work('2026-12-08', '17:00'), NOW), 'today')
  assert.equal(deadlineState(work('2026-12-08', '10:00'), NOW), 'overdue') // passes at its minute
  assert.equal(deadlineState(work('2026-12-07'), NOW), 'overdue')
  assert.equal(deadlineState(work('2026-12-09', '08:00'), NOW), 'upcoming')
  assert.equal(deadlineState(work(), NOW), 'none')
  assert.equal(deadlineState(work('garbage'), NOW), 'none')
})

test('deadlineState: a done note is never overdue', () => {
  assert.equal(deadlineState(work('2026-12-08', '09:00', 1, 'done'), NOW), 'today')
  assert.equal(deadlineState(work('2026-12-01', null, 1, 'done'), NOW), 'upcoming')
  assert.equal(deadlineState(work('2026-12-20', null, 1, 'done'), NOW), 'upcoming')
})

test('deadlineLabel reads Today / Tomorrow / the app date (AC-069)', () => {
  assert.equal(deadlineLabel('2026-12-08', '17:00', NOW, WORDS), 'Today 17:00')
  assert.equal(deadlineLabel('2026-12-09', '09:00', NOW, WORDS), 'Tomorrow 09:00')
  assert.equal(deadlineLabel('2026-12-20', '08:30', NOW, WORDS), '20/12/2026 08:30')
  assert.equal(deadlineLabel('2026-12-20', null, NOW, WORDS), '20/12/2026')
  assert.equal(deadlineLabel('2026-12-08', null, NOW, WORDS), 'Today')
  assert.equal(deadlineLabel('2026-12-07', '09:00', NOW, WORDS), '07/12/2026 09:00')
  assert.equal(deadlineLabel(null, null, NOW, WORDS), '')
  assert.equal(deadlineLabel('nope', '09:00', NOW, WORDS), '')
  assert.equal(deadlineLabel('2026-12-09', null, NOW, { today: 'Hôm nay', tomorrow: 'Ngày mai' }), 'Ngày mai')
  // Tomorrow across a month / year end.
  assert.equal(deadlineLabel('2027-01-01', '08:00', new Date(2026, 11, 31, 23, 0), WORDS), 'Tomorrow 08:00')
})

// ── Rows ────────────────────────────────────────────────────────────────

test('noteListRow: own title, preview from the body, search over title + content', () => {
  const r = noteListRow({
    id: 'a', title: '  Report ', content: '# Heading\n\n- [ ] item one\n> quote', project_id: 'p1', position: 3,
    created_at: 'c', updated_at: 'u', linked_run_count: 2, due_date: '2026-12-10', priority: 1,
  })
  assert.equal(r.kind, 'note')
  assert.equal(r.key, 'note:a')
  assert.equal(r.title, 'Report')
  assert.equal(r.preview, 'Heading item one quote')
  assert.equal(r.projectId, 'p1')
  assert.equal(r.linkedRunCount, 2)
  assert.equal(r.position, 3)
  assert.equal(r.createdAt, 'c')
  assert.equal(r.updatedAt, 'u')
  assert.equal(r.hay, '  report \n# heading\n\n- [ ] item one\n> quote')
  assert.deepEqual([r.due_date, r.due_time, r.priority, r.status], ['2026-12-10', null, 1, null])
})

test('noteListRow: without a title the first body line is the title, not repeated', () => {
  const r = note('b', { title: '', content: 'First line\nSecond line' })
  assert.equal(r.title, 'First line')
  assert.equal(r.preview, 'Second line')
  assert.equal(note('c', { title: '', content: '' }).title, '')
})

test('secretListRow: no preview, no linked runs, search over the title only', () => {
  const r = secretListRow({
    id: 's', title: ' Bank PIN ', project_id: null, position: 1, created_at: 'c', updated_at: 'u', status: 'todo',
  })
  assert.equal(r.kind, 'secret')
  assert.equal(r.key, 'secret:s')
  assert.equal(r.title, 'Bank PIN')
  assert.equal(r.preview, '')
  assert.equal(r.linkedRunCount, 0)
  assert.equal(r.hay, ' bank pin ')
  assert.deepEqual([r.due_date, r.due_time, r.priority, r.status], [null, null, null, 'todo'])
  assert.ok(!('content' in r))
})

// ── Filters ─────────────────────────────────────────────────────────────

test('no filter and no search keep every row', () => {
  const rows = [note('a'), secret('b')]
  assert.deepEqual(ids(filterRows(rows, EMPTY_FILTERS, '', NOW)), ['a', 'b'])
  assert.deepEqual(ids(filterRows(rows, EMPTY_FILTERS, '   ', NOW)), ['a', 'b'])
})

test('status filter {To do, Note} keeps todo and NULL-status rows (AC-072)', () => {
  const rows = [note('t', { status: 'todo' }), note('i', { status: 'in_progress' }), note('d', { status: 'done' }), note('n')]
  assert.deepEqual(ids(filterRows(rows, filters({ statuses: ['todo', 'none'] }), '', NOW)), ['t', 'n'])
  assert.deepEqual(ids(filterRows(rows, filters({ statuses: ['done'] }), '', NOW)), ['d'])
})

test('priority filter {1, None} keeps priority 1 and NULL-priority rows (AC-073)', () => {
  const rows = [note('p1', { priority: 1 }), note('p2', { priority: 2 }), note('p3', { priority: 3 }), note('none')]
  assert.deepEqual(ids(filterRows(rows, filters({ priorities: [1, 'none'] }), '', NOW)), ['p1', 'none'])
})

test('deadline filters (AC-074, DEC-14)', () => {
  const rows = [
    note('pastTimed', { due_date: '2026-12-08', due_time: '09:00' }),
    note('pastDone', { due_date: '2026-12-07', status: 'done' }),
    note('yesterday', { due_date: '2026-12-07' }),
    note('todayLater', { due_date: '2026-12-08', due_time: '17:00' }),
    note('todayDate', { due_date: '2026-12-08' }),
    note('todayDone', { due_date: '2026-12-08', due_time: '18:00', status: 'done' }),
    note('in7', { due_date: '2026-12-15', due_time: '23:59' }),
    note('in8', { due_date: '2026-12-16' }),
    note('noDate'),
  ]
  const run = (deadline, range = null) => ids(filterRows(rows, filters({ deadline, range }), '', NOW))
  assert.deepEqual(run('overdue'), ['pastTimed', 'yesterday'])
  assert.deepEqual(run('today'), ['todayLater', 'todayDate', 'todayDone'])
  assert.deepEqual(run('next7'), ['todayLater', 'todayDate', 'todayDone', 'in7'])
  assert.deepEqual(run('none'), ['noDate'])
  assert.deepEqual(run('range', { from: '2026-12-08', to: '2026-12-15' }), [
    'pastTimed', 'todayLater', 'todayDate', 'todayDone', 'in7',
  ])
  assert.deepEqual(run('range', { from: '2026-12-16', to: '' }), ['in8'])
  assert.deepEqual(run('range', { from: '', to: '2026-12-07' }), ['pastDone', 'yesterday'])
  // A range with no end set does not filter.
  assert.equal(run('range', null).length, rows.length)
  assert.equal(run('range', { from: '', to: '' }).length, rows.length)
  assert.equal(run('all').length, rows.length)
})

test('Overdue + Priority 1 keeps only not-done, overdue, priority-1 rows (AC-075)', () => {
  const rows = [
    note('hit', { due_date: '2026-12-01', priority: 1 }),
    note('done', { due_date: '2026-12-01', priority: 1, status: 'done' }),
    note('p2', { due_date: '2026-12-01', priority: 2 }),
    note('future', { due_date: '2026-12-20', priority: 1 }),
  ]
  assert.deepEqual(ids(filterRows(rows, filters({ deadline: 'overdue', priorities: [1] }), '', NOW)), ['hit'])
})

test('Linked keeps only regular notes with a session, never a secret one (AC-076)', () => {
  const rows = [note('linked', {}, { linked_run_count: 1 }), note('free'), secret('s')]
  assert.deepEqual(ids(filterRows(rows, filters({ linked: true }), '', NOW)), ['linked'])
})

test('project filter: all, none, one project', () => {
  const rows = [note('a', { project_id: 'p1' }), note('b', { project_id: 'p2' }), secret('c'), note('d')]
  assert.deepEqual(ids(filterRows(rows, filters({ project: '' }), '', NOW)), ['a', 'b', 'c', 'd'])
  assert.deepEqual(ids(filterRows(rows, filters({ project: NO_PROJECT }), '', NOW)), ['c', 'd'])
  assert.deepEqual(ids(filterRows(rows, filters({ project: 'p2' }), '', NOW)), ['b'])
})

test('search: regular by title + content, secret by title only (AC-056)', () => {
  const rows = [
    note('r', { title: 'Groceries', content: 'buy MILK' }),
    secret('s', { title: 'Bank' }),
  ]
  // A word only in a secret note's content can't match: the row never holds the content.
  assert.deepEqual(ids(filterRows(rows, EMPTY_FILTERS, 'milk', NOW)), ['r'])
  assert.deepEqual(ids(filterRows(rows, EMPTY_FILTERS, 'pin', NOW)), [])
  assert.deepEqual(ids(filterRows(rows, EMPTY_FILTERS, '  BANK ', NOW)), ['s'])
})

test('filters combine with AND', () => {
  const rows = [
    note('a', { status: 'todo', priority: 1, project_id: 'p1', title: 'alpha' }),
    note('b', { status: 'todo', priority: 1, project_id: 'p2', title: 'alpha' }),
    note('c', { status: 'todo', priority: 2, project_id: 'p1', title: 'alpha' }),
    note('d', { status: 'todo', priority: 1, project_id: 'p1', title: 'beta' }),
  ]
  const f = filters({ statuses: ['todo'], priorities: [1], project: 'p1' })
  assert.deepEqual(ids(filterRows(rows, f, 'alpha', NOW)), ['a'])
})

test('filtersHiding names only the groups that hide the row', () => {
  const row = note('a', { status: 'todo', priority: 2, project_id: 'p1', title: 'alpha', due_date: '2026-12-20' })
  assert.deepEqual(filtersHiding(row, EMPTY_FILTERS, '', NOW), [])
  // Set filters that all match the row hide nothing.
  const matching = filters({ statuses: ['todo'], priorities: [2, 'none'], deadline: 'range', range: { from: '2026-12-15', to: '' }, project: 'p1' })
  assert.deepEqual(filtersHiding(row, matching, 'alp', NOW), [])
  // Status and search hide it; priority, deadline and project do not.
  const some = filters({ statuses: ['done'], priorities: [2], deadline: 'next7', project: 'p1' })
  assert.deepEqual(filtersHiding(row, some, 'beta', NOW), ['statuses', 'deadline', 'search'])
  assert.deepEqual(
    filtersHiding(row, filters({ statuses: ['done'], priorities: [1], deadline: 'overdue', linked: true, project: 'p2' }), 'x', NOW),
    ['statuses', 'priorities', 'deadline', 'linked', 'project', 'search'],
  )
  // Clearing exactly those groups shows the row.
  const cleared = { ...some, statuses: [], deadline: 'all', range: null }
  assert.deepEqual(ids(filterRows([row], cleared, '', NOW)), ['a'])
})

test('filtersHiding: Linked hides a secret note, never matters for a linked regular one', () => {
  assert.deepEqual(filtersHiding(secret('s'), filters({ linked: true }), '', NOW), ['linked'])
  assert.deepEqual(filtersHiding(note('n', {}, { linked_run_count: 2 }), filters({ linked: true }), '', NOW), [])
})

test('activeFilterCount counts one per active group, project included (AC-077)', () => {
  assert.equal(activeFilterCount(EMPTY_FILTERS), 0)
  assert.equal(activeFilterCount(filters({ statuses: ['todo', 'done'], priorities: [1] })), 2)
  assert.equal(activeFilterCount(filters({ deadline: 'overdue' })), 1)
  assert.equal(activeFilterCount(filters({ deadline: 'range', range: null })), 0)
  assert.equal(activeFilterCount(filters({ deadline: 'range', range: { from: '2026-12-01', to: '' } })), 1)
  assert.equal(activeFilterCount(filters({ linked: true, project: NO_PROJECT })), 2)
  assert.equal(
    activeFilterCount({
      statuses: ['todo'], priorities: ['none'], deadline: 'today', range: null, linked: true, project: 'p1',
    }),
    5,
  )
})

// ── Sort ────────────────────────────────────────────────────────────────

test('sort Deadline: earliest first, date-only after the timed ones of its day, none last (AC-078)', () => {
  const rows = [
    note('none'),
    note('d9', { due_date: '2026-12-09' }),
    note('d8only', { due_date: '2026-12-08' }),
    note('d8late', { due_date: '2026-12-08', due_time: '23:59' }),
    note('d8early', { due_date: '2026-12-08', due_time: '08:00' }),
    note('d1', { due_date: '2026-12-01', due_time: '12:00' }),
  ]
  assert.deepEqual(ids(sortRows(rows, 'deadline', DEFAULT_STATUS_ORDER)), ['d1', 'd8early', 'd8late', 'd8only', 'd9', 'none'])
})

test('sortRows returns a copy and leaves the input order alone', () => {
  const rows = [note('b', { priority: 2 }), note('a', { priority: 1 })]
  const sorted = sortRows(rows, 'priority', DEFAULT_STATUS_ORDER)
  assert.deepEqual(ids(sorted), ['a', 'b'])
  assert.deepEqual(ids(rows), ['b', 'a'])
})

test('sort Priority: 1, 2, 3, then none (AC-079)', () => {
  const rows = [note('none'), note('p3', { priority: 3 }), note('p1', { priority: 1 }), note('p2', { priority: 2 })]
  assert.deepEqual(ids(sortRows(rows, 'priority', DEFAULT_STATUS_ORDER)), ['p1', 'p2', 'p3', 'none'])
})

test('sort Status follows the given status order (AC-080)', () => {
  const rows = [note('n'), note('d', { status: 'done' }), note('i', { status: 'in_progress' }), note('t', { status: 'todo' })]
  assert.deepEqual(ids(sortRows(rows, 'status', DEFAULT_STATUS_ORDER)), ['t', 'i', 'd', 'n'])
  assert.deepEqual(ids(sortRows(rows, 'status', ['done', 'todo', 'in_progress', 'none'])), ['d', 't', 'i', 'n'])
  assert.deepEqual(ids(sortRows(rows, 'status', ['none', 'done', 'in_progress', 'todo'])), ['n', 'd', 'i', 't'])
  // A broken order falls back to the default.
  assert.deepEqual(ids(sortRows(rows, 'status', ['done'])), ['t', 'i', 'd', 'n'])
})

test('sort Last edited / Newest: descending, across timestamp formats (AC-081)', () => {
  const rows = [
    note('old', {}, { updated_at: '2026-12-01T00:00:00Z', created_at: '2026-12-05T00:00:00Z' }),
    secret('mid', {}, { updated_at: '2026-12-03T00:00:00+00:00', created_at: '2026-11-01T00:00:00+00:00' }),
    note('new', {}, { updated_at: '2026-12-07T09:00:00.123Z', created_at: '2026-12-02T00:00:00Z' }),
  ]
  assert.deepEqual(ids(sortRows(rows, 'updated', DEFAULT_STATUS_ORDER)), ['new', 'mid', 'old'])
  assert.deepEqual(ids(sortRows(rows, 'created', DEFAULT_STATUS_ORDER)), ['old', 'new', 'mid'])
})

test('ties break by deadline, then priority (none last), then last edited (AC-082)', () => {
  const rows = [
    note('noDeadline', { status: 'todo', priority: 1 }),
    note('lateP1', { status: 'todo', due_date: '2026-12-20', priority: 1 }),
    note('earlyNone', { status: 'todo', due_date: '2026-12-10' }),
    note('earlyP2old', { status: 'todo', due_date: '2026-12-10', priority: 2 }, { updated_at: '2026-12-01T00:00:00Z' }),
    note('earlyP2new', { status: 'todo', due_date: '2026-12-10', priority: 2 }, { updated_at: '2026-12-05T00:00:00Z' }),
    note('earlyP1', { status: 'todo', due_date: '2026-12-10', priority: 1 }),
  ]
  assert.deepEqual(ids(sortRows(rows, 'status', DEFAULT_STATUS_ORDER)), [
    'earlyP1', 'earlyP2new', 'earlyP2old', 'earlyNone', 'lateP1', 'noDeadline',
  ])
  // Same priority → deadline first, then last edited.
  const p = [
    note('x', { priority: 1 }, { updated_at: '2026-12-09T00:00:00Z' }),
    note('y', { priority: 1, due_date: '2026-12-31' }),
    note('z', { priority: 1 }, { updated_at: '2026-12-10T00:00:00Z' }),
  ]
  assert.deepEqual(ids(sortRows(p, 'priority', DEFAULT_STATUS_ORDER)), ['y', 'z', 'x'])
  // Same deadline → priority, then last edited.
  const d = [
    note('a', { due_date: '2026-12-10' }, { updated_at: '2026-12-09T00:00:00Z' }),
    note('b', { due_date: '2026-12-10', priority: 3 }),
    note('c', { due_date: '2026-12-10' }, { updated_at: '2026-12-10T00:00:00Z' }),
  ]
  assert.deepEqual(ids(sortRows(d, 'deadline', DEFAULT_STATUS_ORDER)), ['b', 'c', 'a'])
})

test('sort Manual: by position, regular notes before secret ones in All (AC-083)', () => {
  const rows = [
    secret('s1', {}, { position: 0 }),
    note('n2', {}, { position: 2 }),
    secret('s0', {}, { position: -1 }),
    note('n1', {}, { position: 1 }),
  ]
  assert.deepEqual(ids(sortRows(rows, 'manual', DEFAULT_STATUS_ORDER)), ['n1', 'n2', 's0', 's1'])
})

// ── Status order ────────────────────────────────────────────────────────

test('status order: default, normalise, move, reset (AC-090)', () => {
  assert.deepEqual(DEFAULT_STATUS_ORDER, ['todo', 'in_progress', 'done', 'none'])
  assert.deepEqual(normalizeStatusOrder(['done', 'todo', 'in_progress', 'none']), ['done', 'todo', 'in_progress', 'none'])
  for (const bad of [null, undefined, 'todo', {}, [], ['todo'], ['todo', 'todo', 'done', 'none'],
    ['todo', 'in_progress', 'done', 'blocked'], ['todo', 'in_progress', 'done', 'none', 'extra']]) {
    assert.deepEqual(normalizeStatusOrder(bad), DEFAULT_STATUS_ORDER, JSON.stringify(bad))
  }
  // The result is a copy: changing it never touches the default.
  const order = normalizeStatusOrder(null)
  order.reverse()
  assert.deepEqual(DEFAULT_STATUS_ORDER, ['todo', 'in_progress', 'done', 'none'])

  let o = [...DEFAULT_STATUS_ORDER]
  o = moveStatus(o, 'done', -1)
  assert.deepEqual(o, ['todo', 'done', 'in_progress', 'none'])
  o = moveStatus(o, 'done', -1)
  assert.deepEqual(o, ['done', 'todo', 'in_progress', 'none'])
  assert.deepEqual(moveStatus(o, 'done', -1), o) // already first
  assert.deepEqual(moveStatus(o, 'none', 1), o) // already last
  assert.deepEqual(moveStatus(o, 'todo', 1), ['done', 'in_progress', 'todo', 'none'])
  assert.deepEqual(moveStatus(o, 'blocked', 1), o) // unknown key
  assert.notEqual(moveStatus(o, 'none', 1), o) // always a copy
  // "Reset to default" is the default order again.
  assert.deepEqual(normalizeStatusOrder(DEFAULT_STATUS_ORDER), ['todo', 'in_progress', 'done', 'none'])
})

// ── Groups ──────────────────────────────────────────────────────────────

test('deadlineBucket: overdue, today, next 7 (tomorrow … +7), later, none (AC-087)', () => {
  assert.equal(deadlineBucket(work('2026-12-08', '09:00'), NOW), 'overdue')
  assert.equal(deadlineBucket(work('2026-12-07'), NOW), 'overdue')
  assert.equal(deadlineBucket(work('2026-12-01', null, null, 'done'), NOW), 'overdue') // done stays in Overdue
  assert.equal(deadlineBucket(work('2026-12-08'), NOW), 'today')
  assert.equal(deadlineBucket(work('2026-12-08', '17:00'), NOW), 'today')
  assert.equal(deadlineBucket(work('2026-12-09', '00:00'), NOW), 'next7')
  assert.equal(deadlineBucket(work('2026-12-15'), NOW), 'next7')
  assert.equal(deadlineBucket(work('2026-12-16'), NOW), 'later')
  assert.equal(deadlineBucket(work(), NOW), 'none')
  assert.equal(deadlineBucket(work('bad'), NOW), 'none')
})

test('group Status: fixed order To do, In progress, Done, Note; empty groups dropped (AC-086)', () => {
  const rows = [note('n'), note('d', { status: 'done' }), note('t1', { status: 'todo' }), note('t2', { status: 'todo' })]
  const groups = groupRows(rows, 'status', DEFAULT_STATUS_ORDER, NOW)
  assert.deepEqual(groups.map((g) => g.key), ['status:todo', 'status:done', 'status:none'])
  assert.deepEqual(ids(groups[0].rows), ['t1', 't2']) // keeps the sorted order inside a group
  const custom = groupRows(rows, 'status', ['none', 'done', 'in_progress', 'todo'], NOW)
  assert.deepEqual(custom.map((g) => g.key), ['status:none', 'status:done', 'status:todo'])
})

test('group Deadline: bucket order, empty buckets dropped (AC-087)', () => {
  const rows = [
    note('none'),
    note('later', { due_date: '2027-01-10' }),
    note('today', { due_date: '2026-12-08' }),
    note('over', { due_date: '2026-12-01', status: 'done' }),
  ]
  const groups = groupRows(rows, 'deadline', DEFAULT_STATUS_ORDER, NOW)
  assert.deepEqual(groups.map((g) => g.key), ['deadline:overdue', 'deadline:today', 'deadline:later', 'deadline:none'])
  assert.deepEqual(groups.map((g) => ids(g.rows)), [['over'], ['today'], ['later'], ['none']])
})

test('group Project: one per project, "No project" last; None: one flat list (AC-088)', () => {
  const rows = [note('a'), note('b', { project_id: 'p2' }), secret('c', { project_id: 'p1' }), note('d', { project_id: 'p2' })]
  const groups = groupRows(rows, 'project', DEFAULT_STATUS_ORDER, NOW)
  assert.deepEqual(groups.map((g) => g.key), ['project:p2', 'project:p1', 'project:none'])
  assert.deepEqual(groups.map((g) => ids(g.rows)), [['b', 'd'], ['c'], ['a']])
  assert.deepEqual(groupRows(rows, 'none', DEFAULT_STATUS_ORDER, NOW).map((g) => [g.key, ids(g.rows)]), [
    ['all', ['a', 'b', 'c', 'd']],
  ])
  for (const g of ['status', 'project', 'deadline', 'none']) {
    assert.deepEqual(groupRows([], g, DEFAULT_STATUS_ORDER, NOW), [], g)
  }
})

// ── Drag order ──────────────────────────────────────────────────────────

test('canDragReorder: only Manual, Regular or Secret, no grouping (AC-084)', () => {
  assert.equal(canDragReorder('manual', 'regular', 'none'), true)
  assert.equal(canDragReorder('manual', 'secret', 'none'), true)
  assert.equal(canDragReorder('manual', 'all', 'none'), false)
  for (const g of ['status', 'project', 'deadline']) assert.equal(canDragReorder('manual', 'regular', g), false)
  for (const s of ['deadline', 'priority', 'status', 'updated', 'created']) {
    assert.equal(canDragReorder(s, 'regular', 'none'), false)
  }
})

test('mergeManualOrder without hidden notes is the new visible order', () => {
  assert.deepEqual(mergeManualOrder(['a', 'b', 'c'], ['c', 'a', 'b']), ['c', 'a', 'b'])
  assert.deepEqual(mergeManualOrder(['a', 'b', 'c'], ['b', 'c', 'a']), ['b', 'c', 'a'])
  assert.deepEqual(mergeManualOrder(['a', 'b', 'c'], ['a', 'b', 'c']), ['a', 'b', 'c'])
  assert.deepEqual(mergeManualOrder([], []), [])
})

test('mergeManualOrder: the moved note lands next to its visible neighbour, hidden ones keep order (AC-085)', () => {
  const all = ['a', 'H1', 'b', 'H2', 'c']
  // c dragged to the top of the visible list [a, b, c] → just before a.
  assert.deepEqual(mergeManualOrder(all, ['c', 'a', 'b']), ['c', 'a', 'H1', 'b', 'H2'])
  // a dragged to the end → just after c.
  assert.deepEqual(mergeManualOrder(all, ['b', 'c', 'a']), ['H1', 'b', 'H2', 'c', 'a'])
  // c dragged between a and b → just before b.
  assert.deepEqual(mergeManualOrder(all, ['a', 'c', 'b']), ['a', 'H1', 'c', 'b', 'H2'])
  // a dragged between c and d → just after c.
  assert.deepEqual(
    mergeManualOrder(['a', 'H1', 'b', 'H2', 'c', 'H3', 'd'], ['b', 'c', 'a', 'd']),
    ['H1', 'b', 'H2', 'c', 'a', 'H3', 'd'],
  )
  // Two neighbours swapped reads as the lower one moved up: b lands just before a.
  assert.deepEqual(mergeManualOrder(all, ['b', 'a', 'c']), ['b', 'a', 'H1', 'H2', 'c'])
  // Nothing moved.
  assert.deepEqual(mergeManualOrder(all, ['a', 'b', 'c']), all)
})

test('mergeManualOrder: several moves at once fill the visible slots', () => {
  assert.deepEqual(mergeManualOrder(['a', 'H', 'b', 'c', 'd'], ['d', 'c', 'b', 'a']), ['d', 'H', 'c', 'b', 'a'])
})

test('mergeManualOrder ignores visible ids it does not know', () => {
  assert.deepEqual(mergeManualOrder(['a', 'b'], ['x', 'b', 'a']), ['b', 'a'])
})

// ── View state ──────────────────────────────────────────────────────────

const memoryStorage = (initial = {}) => {
  const data = { ...initial }
  return {
    data,
    getItem: (k) => (k in data ? data[k] : null),
    setItem: (k, v) => { data[k] = String(v) },
  }
}

test('the default view state: sort Deadline, group Status, Done collapsed', () => {
  assert.equal(VIEW_STATE_KEY, 'puppeteer.notesListView')
  assert.deepEqual(DEFAULT_VIEW_STATE, {
    filters: { statuses: [], priorities: [], deadline: 'all', range: null, linked: false },
    sort: 'deadline',
    group: 'status',
    statusOrder: ['todo', 'in_progress', 'done', 'none'],
    collapsed: ['status:done'],
  })
  assert.deepEqual(readViewState(null), DEFAULT_VIEW_STATE)
  assert.deepEqual(readViewState(memoryStorage()), DEFAULT_VIEW_STATE)
})

test('readViewState returns a fresh copy each time', () => {
  const a = readViewState(null)
  a.collapsed.push('status:todo')
  a.statusOrder.reverse()
  a.filters.statuses.push('todo')
  assert.deepEqual(readViewState(null), DEFAULT_VIEW_STATE)
})

test('write then read restores filters, sort, group, status order and collapsed groups (AC-091)', () => {
  const storage = memoryStorage()
  const state = {
    filters: {
      statuses: ['todo', 'none'], priorities: [1, 'none'], deadline: 'range',
      range: { from: '2026-12-01', to: '2026-12-31' }, linked: true,
    },
    sort: 'manual',
    group: 'none',
    statusOrder: ['done', 'todo', 'in_progress', 'none'],
    collapsed: ['status:todo', 'deadline:later'],
  }
  writeViewState(storage, state)
  assert.deepEqual(readViewState(storage), state)
})

test('writeViewState never stores the scope or the project filter', () => {
  const storage = memoryStorage()
  const state = {
    ...DEFAULT_VIEW_STATE,
    filters: { ...DEFAULT_VIEW_STATE.filters, project: 'p1' },
    scope: 'secret',
  }
  writeViewState(storage, state)
  const stored = JSON.parse(storage.data[VIEW_STATE_KEY])
  assert.deepEqual(Object.keys(stored).sort(), ['collapsed', 'filters', 'group', 'sort', 'statusOrder'])
  assert.ok(!('project' in stored.filters))
  assert.ok(!storage.data[VIEW_STATE_KEY].includes('secret'))
  assert.ok(!storage.data[VIEW_STATE_KEY].includes('p1'))
})

test('readViewState ignores a stored scope / project', () => {
  const storage = memoryStorage({
    [VIEW_STATE_KEY]: JSON.stringify({ ...DEFAULT_VIEW_STATE, scope: 'all', filters: { project: 'p1' } }),
  })
  const s = readViewState(storage)
  assert.ok(!('scope' in s))
  assert.ok(!('project' in s.filters))
})

test('broken or throwing storage gives the defaults without an error (AC-091)', () => {
  const throwing = { getItem: () => { throw new Error('SecurityError') }, setItem: () => { throw new Error('QuotaExceeded') } }
  assert.deepEqual(readViewState(throwing), DEFAULT_VIEW_STATE)
  assert.doesNotThrow(() => writeViewState(throwing, DEFAULT_VIEW_STATE))
  assert.doesNotThrow(() => writeViewState(null, DEFAULT_VIEW_STATE))
  for (const text of ['{not json', 'null', '42', '"x"', '[]', '[1,2]']) {
    assert.deepEqual(readViewState(memoryStorage({ [VIEW_STATE_KEY]: text })), DEFAULT_VIEW_STATE, text)
  }
})

test('readViewState repairs bad fields one by one', () => {
  const storage = memoryStorage({
    [VIEW_STATE_KEY]: JSON.stringify({
      filters: {
        statuses: ['todo', 'blocked', 'todo'], priorities: [4, 2, '1'], deadline: 'soon',
        range: { from: '2026-02-30', to: '' }, linked: 'yes',
      },
      sort: 'alphabetical',
      group: 'project',
      statusOrder: ['todo'],
      collapsed: ['status:done', 3, 'status:done', null],
    }),
  })
  assert.deepEqual(readViewState(storage), {
    filters: { statuses: ['todo'], priorities: [2], deadline: 'all', range: null, linked: false },
    sort: 'deadline',
    group: 'project',
    statusOrder: ['todo', 'in_progress', 'done', 'none'],
    collapsed: ['status:done'],
  })
  // An empty collapsed list is a real choice (the user opened Done), not broken.
  const open = memoryStorage({ [VIEW_STATE_KEY]: JSON.stringify({ ...DEFAULT_VIEW_STATE, collapsed: [] }) })
  assert.deepEqual(readViewState(open).collapsed, [])
})

// ── Scale (NFR-5: a sanity measure, not asserted) ───────────────────────

test('2,000 mixed rows: filter → sort → group timing', (t) => {
  const rows = []
  const statuses = [null, 'todo', 'in_progress', 'done']
  for (let i = 0; i < 2000; i++) {
    const fields = {
      due_date: i % 5 ? `2026-12-${String((i % 28) + 1).padStart(2, '0')}` : null,
      due_time: i % 3 ? `${String(i % 24).padStart(2, '0')}:30` : null,
      priority: i % 4 ? (i % 3) + 1 : null,
      status: statuses[i % 4],
      project_id: i % 7 ? `p${i % 9}` : null,
      title: `note ${i}`,
    }
    const extra = { position: i, updated_at: new Date(2026, 10, 1 + (i % 30), i % 24).toISOString() }
    rows.push(i % 2 ? note(`n${i}`, { ...fields, content: `body ${i}` }, extra) : secret(`s${i}`, fields, extra))
  }
  const start = performance.now()
  const visible = filterRows(rows, filters({ statuses: ['todo', 'in_progress', 'none'] }), 'note', NOW)
  const sorted = sortRows(visible, 'deadline', DEFAULT_STATUS_ORDER)
  const groups = groupRows(sorted, 'deadline', DEFAULT_STATUS_ORDER, NOW)
  const ms = performance.now() - start
  t.diagnostic(`2,000 rows: ${visible.length} visible, ${groups.length} groups in ${ms.toFixed(1)} ms`)
  assert.equal(groups.reduce((n, g) => n + g.rows.length, 0), visible.length)
})
