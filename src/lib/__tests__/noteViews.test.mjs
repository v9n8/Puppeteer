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
  cardSaveQueue,
  kanbanColumns,
  moveColumn,
  normalizeColumns,
  queuedSaveFrom,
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

test('cardSaveQueue: saves of one card run in drop order, each from the last saved state', async () => {
  const enqueue = cardSaveQueue()
  const log = []
  const waits = []
  // A save that answers only when its test says so; `ok` false = not saved.
  const save = (to, ok = true) => (from) => {
    log.push(`start ${from}→${to}`)
    return new Promise((resolve) => waits.push(() => resolve(ok ? to : from)))
  }
  const settled = []
  const a1 = enqueue('a', 'todo', save('done'), (last) => settled.push(['done', last]))
  const a2 = enqueue('a', 'todo', save('in_progress', false), (last) => settled.push(['in_progress', last]))
  const a3 = enqueue('a', 'todo', save('todo'), (last) => settled.push(['todo', last]))
  const b1 = enqueue('b', null, save('done'), () => {})
  await new Promise((r) => setTimeout(r))
  // Card a waits for its first save; card b is not held up by a.
  assert.deepEqual(log, ['start todo→done', 'start null→done'])
  waits[1]()
  await b1
  waits[0]()
  await a1
  await new Promise((r) => setTimeout(r))
  assert.deepEqual(log.slice(2), ['start done→in_progress']) // from what the first save left
  waits[2]() // not saved: the next one starts from `done` again
  await a2
  await new Promise((r) => setTimeout(r))
  assert.deepEqual(log.slice(3), ['start done→todo'])
  waits[3]()
  await a3
  assert.deepEqual(settled, [['done', false], ['in_progress', false], ['todo', true]])
  // Drained: a new drop starts from the row's own status again.
  enqueue('a', 'none-yet', save('done'), () => {})
  await new Promise((r) => setTimeout(r))
  assert.equal(log.at(-1), 'start none-yet→done')
})

test('cardSaveQueue: a failing save rejects to its caller and does not stop the next one', async () => {
  const enqueue = cardSaveQueue()
  const settled = []
  const bad = enqueue('a', 'todo', () => Promise.reject(new Error('ipc')), (last) => settled.push(last))
  const good = enqueue('a', 'todo', async (from) => `${from}+done`, (last) => settled.push(last))
  await assert.rejects(bad, /ipc/)
  await good
  assert.deepEqual(settled, [false, true])
})

test('queuedSaveFrom: a queued save skips only when the queue and the live row both say it is there', () => {
  // The previous save left `done`; another window moved the note to `todo` meanwhile and the
  // board refetched: a drop back on `done` must still be saved.
  assert.equal(queuedSaveFrom('done', 'todo', 'done'), 'todo')
  // Both agree it is already there: skipped (a failed save left it where it was).
  assert.equal(queuedSaveFrom('done', 'done', 'done'), 'done')
  // The queue says it needs saving: saved, whatever the live row (which may still lag) says.
  assert.equal(queuedSaveFrom('todo', 'done', 'done'), 'todo')
  assert.equal(queuedSaveFrom(null, 'in_progress', 'done'), null)
  // Row not on the board (filtered out): the queue's status.
  assert.equal(queuedSaveFrom('done', undefined, 'done'), 'done')
  // No status (`none`) is a status too.
  assert.equal(queuedSaveFrom(null, 'todo', null), 'todo')
})

test('cardSaveQueue + queuedSaveFrom: a drop queued behind another window\'s change still ends saved', async () => {
  const enqueue = cardSaveQueue()
  let live = 'todo' // the board's row
  let stored = 'todo' // the database
  const saves = []
  // What NoteKanban queues: start from queuedSaveFrom, skip when already there; `ok` false = not saved.
  const drop = (to, ok = true) => enqueue('a', live, async (threaded) => {
    const from = queuedSaveFrom(threaded, live, to)
    if (from === to) return to
    saves.push(`${from}→${to}${ok ? '' : ' failed'}`)
    if (!ok) return from
    stored = to
    live = to
    return to
  }, () => {})
  const first = drop('done')
  const failing = drop('in_progress', false)
  const back = drop('done')
  await first
  // Another window moves the note to `todo` and the board refetches, before the queued saves run.
  stored = 'todo'
  live = 'todo'
  await failing
  await back
  // The queue alone still says `done` (the failed save left it), which would skip the last drop.
  assert.deepEqual(saves, ['todo→done', 'done→in_progress failed', 'todo→done'])
  assert.equal(stored, 'done')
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
