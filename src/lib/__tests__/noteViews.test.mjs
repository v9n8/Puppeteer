// Unit tests for lib/noteViews.ts (the Notes views: List / Table / Kanban, the table's
// columns and their default, the Kanban columns) and the plain preview of lib/noteListView.ts.
// Run: node --test src/lib/__tests__/noteViews.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { noteListRow } from '../noteListView.ts'
import {
  COLUMNS_DEFAULT_KEY,
  COLUMNS_KEY,
  COLUMN_KEYS,
  FACTORY_COLUMNS,
  VIEW_MODE_KEY,
  kanbanColumns,
  moveColumn,
  normalizeColumns,
  readColumns,
  readViewMode,
  sameColumns,
  setColumnShown,
  settleMove,
  shownColumns,
  writeColumns,
  writeViewMode,
} from '../noteViews.ts'

function memoryStorage(init = {}) {
  const data = new Map(Object.entries(init))
  return {
    data,
    getItem: (k) => (data.has(k) ? data.get(k) : null),
    setItem: (k, v) => data.set(k, String(v)),
    removeItem: (k) => data.delete(k),
  }
}

const throwing = {
  getItem: () => { throw new Error('blocked') },
  setItem: () => { throw new Error('blocked') },
  removeItem: () => { throw new Error('blocked') },
}

const row = (id, fields = {}) =>
  noteListRow({
    id, title: id, content: '', project_id: null, position: 0,
    created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-01T00:00:00Z', linked_run_count: 0, ...fields,
  })

// ── View mode ────────────────────────────────────────────────────────────

test('readViewMode: List first, a stored choice kept, bad values fall back to List', () => {
  assert.equal(readViewMode(memoryStorage()), 'list')
  assert.equal(readViewMode(null), 'list')
  assert.equal(readViewMode(throwing), 'list')
  assert.equal(readViewMode(memoryStorage({ [VIEW_MODE_KEY]: 'kanban' })), 'kanban')
  assert.equal(readViewMode(memoryStorage({ [VIEW_MODE_KEY]: 'board' })), 'list')
  assert.equal(readViewMode(memoryStorage({ [VIEW_MODE_KEY]: '' })), 'list')
})

test('writeViewMode: round trip; a blocked storage does not throw', () => {
  const s = memoryStorage()
  writeViewMode(s, 'table')
  assert.equal(s.data.get(VIEW_MODE_KEY), 'table')
  assert.equal(readViewMode(s), 'table')
  assert.doesNotThrow(() => writeViewMode(throwing, 'kanban'))
})

// ── Table columns ────────────────────────────────────────────────────────

test('FACTORY_COLUMNS: every column in the brief order, Created and Session hidden', () => {
  assert.deepEqual(FACTORY_COLUMNS.order, ['priority', 'title', 'status', 'deadline', 'project', 'updated', 'created', 'session'])
  assert.deepEqual(FACTORY_COLUMNS.hidden, ['created', 'session'])
  assert.deepEqual(shownColumns(FACTORY_COLUMNS), ['priority', 'title', 'status', 'deadline', 'project', 'updated'])
})

test('normalizeColumns: unknown keys and duplicates dropped, missing ones appended, Title never hidden', () => {
  const c = normalizeColumns({ order: ['status', 'nope', 'title', 'status'], hidden: ['title', 'status', 'x'] })
  assert.deepEqual(c.order, ['status', 'title', 'priority', 'deadline', 'project', 'updated', 'created', 'session'])
  assert.deepEqual(c.hidden, ['status'])
  assert.equal(new Set(c.order).size, COLUMN_KEYS.length)
  assert.deepEqual(normalizeColumns(null), FACTORY_COLUMNS)
  assert.deepEqual(normalizeColumns([1, 2]), FACTORY_COLUMNS)
  // No hidden list stored: the original hidden ones.
  assert.deepEqual(normalizeColumns({ order: COLUMN_KEYS }).hidden, ['created', 'session'])
})

test('readColumns / writeColumns: per key, null removes, broken JSON reads as none', () => {
  const s = memoryStorage({ [COLUMNS_DEFAULT_KEY]: '{not json' })
  assert.equal(readColumns(s, COLUMNS_KEY), null)
  assert.equal(readColumns(s, COLUMNS_DEFAULT_KEY), null)
  assert.equal(readColumns(throwing, COLUMNS_KEY), null)
  const mine = { order: [...COLUMN_KEYS].reverse(), hidden: ['priority'] }
  writeColumns(s, COLUMNS_KEY, mine)
  assert.deepEqual(readColumns(s, COLUMNS_KEY), mine)
  writeColumns(s, COLUMNS_KEY, null)
  assert.equal(s.data.has(COLUMNS_KEY), false)
  assert.doesNotThrow(() => writeColumns(throwing, COLUMNS_KEY, mine))
})

test('setColumnShown: hides and shows; Title cannot be hidden', () => {
  const off = setColumnShown(FACTORY_COLUMNS, 'project', false)
  assert.deepEqual(off.hidden, ['created', 'session', 'project'])
  assert.deepEqual(setColumnShown(off, 'created', true).hidden, ['session', 'project'])
  assert.deepEqual(setColumnShown(FACTORY_COLUMNS, 'title', false).hidden, ['created', 'session'])
  // The input is not changed.
  assert.deepEqual(FACTORY_COLUMNS.hidden, ['created', 'session'])
})

test('moveColumn: lands in the place of the target, both ways; hidden ones keep their slot', () => {
  assert.deepEqual(moveColumn(FACTORY_COLUMNS, 'priority', 'status').order.slice(0, 4), ['title', 'status', 'priority', 'deadline'])
  assert.deepEqual(moveColumn(FACTORY_COLUMNS, 'updated', 'title').order.slice(0, 4), ['priority', 'updated', 'title', 'status'])
  assert.deepEqual(moveColumn(FACTORY_COLUMNS, 'updated', 'title').order.slice(-2), ['created', 'session'])
  assert.deepEqual(moveColumn(FACTORY_COLUMNS, 'title', 'title'), FACTORY_COLUMNS)
})

test('sameColumns: order matters, hidden is a set', () => {
  assert.equal(sameColumns(FACTORY_COLUMNS, { order: [...COLUMN_KEYS], hidden: ['session', 'created'] }), true)
  assert.equal(sameColumns(FACTORY_COLUMNS, moveColumn(FACTORY_COLUMNS, 'title', 'priority')), false)
  assert.equal(sameColumns(FACTORY_COLUMNS, setColumnShown(FACTORY_COLUMNS, 'created', true)), false)
})

// ── Kanban ───────────────────────────────────────────────────────────────

test('kanbanColumns: always four, in the status order, rows kept in the given order', () => {
  const rows = [row('a', { status: 'done' }), row('b'), row('c', { status: 'todo' }), row('d', { status: 'done' })]
  const cols = kanbanColumns(rows, ['done', 'none', 'todo', 'in_progress'])
  assert.deepEqual(cols.map((c) => c.status), ['done', 'none', 'todo', 'in_progress'])
  assert.deepEqual(cols.map((c) => c.rows.map((r) => r.id)), [['a', 'd'], ['b'], ['c'], []])
  assert.deepEqual(kanbanColumns([], ['todo']).map((c) => c.status), ['todo', 'in_progress', 'done', 'none'])
})

test('kanbanColumns: a move being saved shows the card in its new column', () => {
  const rows = [row('a', { status: 'todo' }), row('b', { status: 'todo' })]
  const cols = kanbanColumns(rows, ['todo', 'in_progress', 'done', 'none'], { 'note:a': 'done' })
  assert.deepEqual(cols.map((c) => c.rows.map((r) => r.id)), [['b'], [], ['a'], []])
})

test('settleMove: a finished save clears only its own move', () => {
  const moved = { 'note:a': 'done', 'note:b': 'todo' }
  assert.deepEqual(settleMove(moved, 'note:a', 'done'), { 'note:b': 'todo' })
  assert.deepEqual(moved, { 'note:a': 'done', 'note:b': 'todo' }) // not mutated
  // Dragged again (to in_progress) before the first save (done) answered: the later move stays.
  const again = { 'note:a': 'in_progress' }
  assert.equal(settleMove(again, 'note:a', 'done'), again)
  assert.deepEqual(settleMove({}, 'note:a', 'done'), {})
})

// ── Plain preview ────────────────────────────────────────────────────────

test('noteListRow preview: inline markdown markers stripped, link text kept', () => {
  const r = row('p', {
    content: 'Plan with **bold**, _it_ and `code`\n1. see [the docs](https://x.y/z) ~~old~~\n```js\nconst snake_case = 1\n```',
  })
  assert.equal(r.preview, 'Plan with bold, it and code see the docs old const snake_case = 1')
  assert.doesNotMatch(r.preview, /\*\*|`|\]\(/)
})

test('noteListRow: a title taken from the body is plain too', () => {
  const r = row('q', { title: '', content: '## **Ship** `v2`\nnext' })
  assert.equal(r.title, 'Ship v2')
  assert.equal(r.preview, 'next')
})
