// Unit tests for lib/noteRail.ts (the Notes rail: the user's own default, the option
// counts, the filter chips, the collapsed sections).
// Run: node --test src/lib/__tests__/noteRail.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { EMPTY_FILTERS, noteListRow, secretListRow, VIEW_STATE_KEY } from '../noteListView.ts'
import {
  FACTORY_RAIL,
  RAIL_COLLAPSED_KEY,
  RAIL_DEFAULT_KEY,
  activeChips,
  defaultButtons,
  dropChip,
  optionCounts,
  railFilterGroupCount,
  railOf,
  readRailCollapsed,
  readRailDefault,
  sameRail,
  writeRailCollapsed,
  writeRailDefault,
} from '../noteRail.ts'

// Fixed "now": Tuesday 2026-12-08 10:00 local time.
const NOW = new Date(2026, 11, 8, 10, 0)

const row = (id, fields = {}, linked = 0) =>
  noteListRow({
    id,
    title: id,
    content: '',
    project_id: null,
    position: 0,
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    linked_run_count: linked,
    ...fields,
  })
const secret = (id, fields = {}) =>
  secretListRow({
    id,
    title: id,
    project_id: null,
    position: 0,
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    ...fields,
  })

const rail = (over = {}, filters = {}) => {
  const base = railOf(FACTORY_RAIL)
  return { ...base, ...over, filters: { ...base.filters, ...filters } }
}

/** An in-memory Storage. */
function memory(init = {}) {
  const map = new Map(Object.entries(init))
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
    map,
  }
}

test('the original default is the list view default without the collapsed groups', () => {
  assert.deepEqual(FACTORY_RAIL, {
    filters: { statuses: [], priorities: [], deadline: 'all', range: null, linked: false },
    sort: 'deadline',
    group: 'status',
    statusOrder: ['todo', 'in_progress', 'done', 'none'],
  })
  assert.equal('collapsed' in railOf({ ...FACTORY_RAIL, collapsed: ['x'] }), false)
})

test('railOf copies, so editing the copy leaves the source alone', () => {
  const a = rail({}, { statuses: ['todo'] })
  const b = railOf(a)
  b.filters.statuses.push('done')
  b.statusOrder.reverse()
  assert.deepEqual(a.filters.statuses, ['todo'])
  assert.deepEqual(a.statusOrder, FACTORY_RAIL.statusOrder)
})

test('sameRail compares picks as sets and the range only under Date range', () => {
  assert.equal(sameRail(rail({}, { statuses: ['todo', 'done'] }), rail({}, { statuses: ['done', 'todo'] })), true)
  assert.equal(sameRail(rail({}, { priorities: [1, 'none'] }), rail({}, { priorities: ['none', 1] })), true)
  assert.equal(sameRail(rail({}, { statuses: ['todo'] }), rail()), false)
  // A range left from earlier does nothing while another deadline filter is on.
  assert.equal(sameRail(rail({}, { range: { from: '2026-12-01', to: '' } }), rail()), true)
  assert.equal(
    sameRail(rail({}, { deadline: 'range', range: { from: '2026-12-01', to: '' } }), rail({}, { deadline: 'range' })),
    false,
  )
  // The status order is an order, not a set.
  assert.equal(sameRail(rail({ statusOrder: ['none', 'todo', 'in_progress', 'done'] }), rail()), false)
  assert.equal(sameRail(rail({ sort: 'manual' }), rail()), false)
  assert.equal(sameRail(rail({ group: 'none' }), rail()), false)
  assert.equal(sameRail(rail({}, { linked: true }), rail()), false)
})

test('the default round-trips through storage and is removed with null', () => {
  const s = memory()
  const mine = rail({ sort: 'priority', group: 'project' }, { statuses: ['todo'], priorities: [1], deadline: 'next7', linked: true })
  writeRailDefault(s, mine)
  assert.ok(s.map.has(RAIL_DEFAULT_KEY))
  assert.equal(s.map.has(VIEW_STATE_KEY), false)
  assert.deepEqual(readRailDefault(s), mine)
  writeRailDefault(s, null)
  assert.equal(s.map.has(RAIL_DEFAULT_KEY), false)
  assert.equal(readRailDefault(s), null)
})

test('a missing, broken or unreadable default is no default', () => {
  assert.equal(readRailDefault(null), null)
  assert.equal(readRailDefault(memory()), null)
  assert.equal(readRailDefault(memory({ [RAIL_DEFAULT_KEY]: '{not json' })), null)
  assert.equal(readRailDefault(memory({ [RAIL_DEFAULT_KEY]: '[1,2]' })), null)
  const throwing = { getItem: () => { throw new Error('blocked') } }
  assert.equal(readRailDefault(throwing), null)
  assert.doesNotThrow(() => writeRailDefault({ setItem: () => { throw new Error('full') }, removeItem: () => {} }, FACTORY_RAIL))
})

test('a stored default is checked field by field like the remembered view', () => {
  const raw = JSON.stringify({
    filters: { statuses: ['todo', 'bogus'], priorities: [9, 2], deadline: 'someday', linked: 'yes' },
    sort: 'nope',
    group: 'project',
    statusOrder: ['todo'],
  })
  assert.deepEqual(readRailDefault(memory({ [RAIL_DEFAULT_KEY]: raw })), rail({ group: 'project' }, { statuses: ['todo'], priorities: [2] }))
})

test('defaultButtons: the original default in force', () => {
  const same = (a, b) => a === b
  assert.deepEqual(defaultButtons('f', null, 'f', same), { canReset: false, canSave: false, canForget: false })
  assert.deepEqual(defaultButtons('x', null, 'f', same), { canReset: true, canSave: true, canForget: false })
})

test('defaultButtons: a default of the user\'s own', () => {
  const same = (a, b) => a === b
  // At my default: nothing to reset or save, but my default can be cleared.
  assert.deepEqual(defaultButtons('m', 'm', 'f', same), { canReset: false, canSave: false, canForget: true })
  // At the original while mine differs: Reset goes back to mine.
  assert.deepEqual(defaultButtons('f', 'm', 'f', same), { canReset: true, canSave: true, canForget: true })
  // My default equals the original: no link.
  assert.deepEqual(defaultButtons('x', 'f', 'f', same), { canReset: true, canSave: true, canForget: false })
})

test('defaultButtons works on rail values', () => {
  const mine = rail({ sort: 'priority' })
  assert.deepEqual(defaultButtons(rail({ sort: 'priority' }), mine, FACTORY_RAIL, sameRail), {
    canReset: false,
    canSave: false,
    canForget: true,
  })
})

const ROWS = [
  row('a', { status: 'todo', priority: 1, due_date: '2026-12-01' }), // overdue
  row('b', { status: 'todo', priority: 2, due_date: '2026-12-08' }, 2), // today, linked
  row('c', { status: 'done', priority: 1 }),
  row('d', {}),
  secret('s', { status: 'in_progress', priority: 3, due_date: '2026-12-10' }), // next 7 days
]

test('optionCounts ignores its own group and keeps every other filter', () => {
  const f = { ...EMPTY_FILTERS, statuses: ['todo'], priorities: [1] }
  const c = optionCounts(ROWS, f, '', NOW)
  // Status counts under Priority 1 only.
  assert.deepEqual(c.statuses, { none: 0, todo: 1, in_progress: 0, done: 1 })
  // Priority counts under Todo only.
  assert.deepEqual(c.priorities, { 1: 1, 2: 1, 3: 0, none: 0 })
  // Deadline counts under Todo + Priority 1.
  assert.equal(c.deadline.all, 1)
  assert.equal(c.deadline.overdue, 1)
  assert.equal(c.deadline.today, 0)
  assert.equal(c.linked, 0)
})

test('optionCounts with no filter counts the whole scope, search and project included', () => {
  const c = optionCounts(ROWS, EMPTY_FILTERS, '', NOW)
  assert.deepEqual(c.statuses, { none: 1, todo: 2, in_progress: 1, done: 1 })
  assert.deepEqual(c.priorities, { 1: 2, 2: 1, 3: 1, none: 1 })
  // The Next 7 days filter includes today (filterRows), so its count does too.
  assert.deepEqual(c.deadline, { all: 5, overdue: 1, today: 1, next7: 2, none: 2, range: 5 })
  // Only regular notes link to sessions.
  assert.equal(c.linked, 1)
  assert.equal(optionCounts(ROWS, EMPTY_FILTERS, 'zzz', NOW).deadline.all, 0)
  assert.equal(optionCounts(ROWS, { ...EMPTY_FILTERS, project: 'p1' }, '', NOW).statuses.todo, 0)
})

test('activeChips: one per pick, the deadline once, Linked only where it applies', () => {
  const f = { ...EMPTY_FILTERS, statuses: ['todo', 'none'], priorities: [1, 'none'], deadline: 'overdue', linked: true }
  assert.deepEqual(activeChips(f, true), [
    { group: 'statuses', value: 'todo' },
    { group: 'statuses', value: 'none' },
    { group: 'priorities', value: '1' },
    { group: 'priorities', value: 'none' },
    { group: 'deadline', value: 'overdue' },
    { group: 'linked', value: 'linked' },
  ])
  assert.equal(activeChips(f, false).some((c) => c.group === 'linked'), false)
  assert.deepEqual(activeChips(EMPTY_FILTERS, true), [])
  // A Date range with neither end set filters nothing: no chip.
  assert.deepEqual(activeChips({ ...EMPTY_FILTERS, deadline: 'range', range: null }, true), [])
  assert.deepEqual(activeChips({ ...EMPTY_FILTERS, deadline: 'range', range: { from: '', to: '2026-12-31' } }, true), [
    { group: 'deadline', value: 'range' },
  ])
})

test('dropChip removes exactly the one filter', () => {
  const f = { statuses: ['todo', 'done'], priorities: [1, 2], deadline: 'range', range: { from: '2026-12-01', to: '' }, linked: true }
  assert.deepEqual(dropChip(f, { group: 'statuses', value: 'done' }), { ...f, statuses: ['todo'] })
  assert.deepEqual(dropChip(f, { group: 'priorities', value: '1' }), { ...f, priorities: [2] })
  assert.deepEqual(dropChip(f, { group: 'deadline', value: 'range' }), { ...f, deadline: 'all', range: null })
  assert.deepEqual(dropChip(f, { group: 'linked', value: 'linked' }), { ...f, linked: false })
  // The source is left alone.
  assert.deepEqual(f.statuses, ['todo', 'done'])
})

test('railFilterGroupCount counts filter groups, not picks, and never the project', () => {
  assert.equal(railFilterGroupCount(EMPTY_FILTERS), 0)
  assert.equal(railFilterGroupCount({ ...EMPTY_FILTERS, statuses: ['todo', 'done'], priorities: [1] }), 2)
  assert.equal(railFilterGroupCount({ ...EMPTY_FILTERS, deadline: 'today', linked: true, project: 'p1' }), 2)
  assert.equal(railFilterGroupCount({ ...EMPTY_FILTERS, deadline: 'range', range: null }), 0)
})

test('collapsed sections round-trip; anything unreadable opens them all', () => {
  const s = memory()
  writeRailCollapsed(s, ['filter', 'st'])
  assert.deepEqual(readRailCollapsed(s), ['filter', 'st'])
  assert.deepEqual(readRailCollapsed(memory({ [RAIL_COLLAPSED_KEY]: '["a",1,"a"]' })), ['a'])
  assert.deepEqual(readRailCollapsed(memory({ [RAIL_COLLAPSED_KEY]: '{bad' })), [])
  assert.deepEqual(readRailCollapsed(memory({ [RAIL_COLLAPSED_KEY]: '{"a":1}' })), [])
  assert.deepEqual(readRailCollapsed(null), [])
})
