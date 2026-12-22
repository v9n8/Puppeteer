// Unit tests for lib/sessionList.ts (Stats › Sessions tab: sort, paging, selection, target).
// Run: node --test src/lib/__tests__/sessionList.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  DEFAULT_SORT, PAGE_SIZE, SORTS, emptySelection, hasMirrored, listKey, pageCount, pageSelectState, selectAll,
  canMove, selectableOnPage, selectionCount, sessionFilter, sortOf, toggleRow, togglePage, trashTarget,
} from '../sessionList.ts'

const row = (id, extra = {}) => ({
  id, title: null, project_id: 'p1', project_name: 'P', engine: 'claude', run_type: 'session',
  active_at: null, size_bytes: 0, kept_reason: null, mirrored: false, ...extra,
})
const rows = [row('a'), row('b', { kept_reason: 'pinned' }), row('c', { mirrored: true })]
const page = (extra = {}) => ({ rows, total: 3, selectable_total: 2, mirrored_selectable: 1, page: 1, page_size: 50, types: [], ...extra })
const controls = (extra = {}) => ({ engine: '', projectId: '', bucket: 'all', from: '', to: '', runType: '', search: '', ...extra })
const now = new Date(2026, 11, 2, 15, 30)

test('sorts: size, largest first, by default; each id maps to the backend sort', () => {
  assert.equal(DEFAULT_SORT, 'size_desc')
  assert.equal(PAGE_SIZE, 50)
  assert.deepEqual([...SORTS], ['size_desc', 'size_asc', 'activity_desc', 'activity_asc'])
  assert.deepEqual(sortOf('size_desc'), { key: 'size', desc: true })
  assert.deepEqual(sortOf('size_asc'), { key: 'size', desc: false })
  assert.deepEqual(sortOf('activity_desc'), { key: 'activity', desc: true })
  assert.deepEqual(sortOf('activity_asc'), { key: 'activity', desc: false })
})

test('pageCount: at least one page', () => {
  assert.equal(pageCount(0, 50), 1)
  assert.equal(pageCount(50, 50), 1)
  assert.equal(pageCount(51, 50), 2)
  assert.equal(pageCount(781, 50), 16)
})

test('a kept row cannot be picked, alone or with its page', () => {
  assert.deepEqual(selectableOnPage(rows), ['a', 'c'])
  let sel = emptySelection()
  sel = toggleRow(rows[1], sel, true)
  assert.equal(selectionCount(sel, page()), 0)
  sel = toggleRow(rows[0], sel, true)
  assert.equal(selectionCount(sel, page()), 1)
  sel = toggleRow(rows[0], sel, false)
  assert.equal(selectionCount(sel, page()), 0)
})

test('the page checkbox picks every selectable row of the page, then none', () => {
  let sel = emptySelection()
  assert.equal(pageSelectState(rows, sel), 'none')
  sel = togglePage(rows, sel)
  assert.deepEqual([...sel.ids.keys()].sort(), ['a', 'c'])
  assert.equal(pageSelectState(rows, sel), 'all')
  sel = toggleRow(rows[2], sel, false)
  assert.equal(pageSelectState(rows, sel), 'some')
  sel = togglePage(rows, sel)
  assert.equal(pageSelectState(rows, sel), 'all', 'some → all')
  sel = togglePage(rows, sel)
  assert.equal(pageSelectState(rows, sel), 'none')
  assert.equal(pageSelectState([rows[1]], emptySelection()), 'none', 'a page of kept rows only')
})

test('picks on other pages stay when the page changes', () => {
  let sel = togglePage([row('x'), row('y')], emptySelection())
  sel = togglePage(rows, sel)
  assert.equal(selectionCount(sel, page()), 4)
  assert.equal(pageSelectState(rows, sel), 'all')
})

test('"all matching the filter" counts N − K from the backend, on every page', () => {
  const sel = selectAll()
  assert.equal(selectionCount(sel, page({ total: 120, selectable_total: 117 })), 117)
  assert.equal(pageSelectState(rows, sel), 'all')
  assert.equal(selectionCount(sel, null), 0, 'no page read yet')
})

test('trashTarget: the picked ids, or the filter resolved by the backend; both carry the filter', () => {
  const filter = { engine: null, project_id: 'p1', from: null, to: null, run_type: null, search: null }
  assert.equal(trashTarget(emptySelection(), filter), null)
  const sel = togglePage(rows, emptySelection())
  // The backend keeps a picked conductor whose workers this filter does not show.
  assert.deepEqual(trashTarget(sel, filter), { mode: 'ids', ids: ['a', 'c'], filter })
  assert.deepEqual(trashTarget(selectAll(), filter), { mode: 'filter', filter })
})

test('canMove: not while the search box holds a search the list has not read yet', () => {
  const ready = { picked: 3, loading: false, acting: false, listed: true, search: 'foo', searched: 'foo' }
  assert.equal(canMove(ready), true)
  assert.equal(canMove({ ...ready, search: 'foo ', searched: 'foo' }), true, 'trimmed, as the filter is')
  // "Every match" typed over: the old filter would go while the box shows "foob".
  assert.equal(canMove({ ...ready, search: 'foob' }), false)
  assert.equal(canMove({ ...ready, search: '', searched: 'foo' }), false, 'cleared, not read yet')
  assert.equal(canMove({ ...ready, loading: true }), false)
  assert.equal(canMove({ ...ready, acting: true }), false)
  assert.equal(canMove({ ...ready, listed: false }), false)
  assert.equal(canMove({ ...ready, picked: 0 }), false)
})

test('hasMirrored: a picked mirrored row, or a mirrored match in "all" mode', () => {
  assert.equal(hasMirrored(toggleRow(rows[0], emptySelection(), true), page()), false)
  assert.equal(hasMirrored(toggleRow(rows[2], emptySelection(), true), page()), true)
  assert.equal(hasMirrored(selectAll(), page()), true)
  assert.equal(hasMirrored(selectAll(), page({ mirrored_selectable: 0 })), false)
})

test('sessionFilter: blanks are null and the age bucket becomes bounds', () => {
  assert.deepEqual(sessionFilter(controls(), now), { engine: null, project_id: null, from: null, to: null, run_type: null, search: null })
  const f = sessionFilter(controls({ engine: 'codex', projectId: 'p1', bucket: 'within_7', runType: 'review_pr', search: '  login ' }), now)
  assert.equal(f.engine, 'codex')
  assert.equal(f.project_id, 'p1')
  assert.equal(f.run_type, 'review_pr')
  assert.equal(f.search, 'login')
  assert.equal(f.to, null)
  assert.ok(f.from && new Date(f.from) < now)
  assert.equal(sessionFilter(controls({ bucket: 'custom', from: '2026-12-02', to: '2026-12-01' }), now), null, 'from after to')
})

test('listKey: a filter change resets the page and the selection, the clock does not', () => {
  assert.equal(listKey(controls()), listKey(controls()))
  assert.notEqual(listKey(controls()), listKey(controls({ projectId: 'p1' })))
  assert.notEqual(listKey(controls()), listKey(controls({ search: 'x' })))
  assert.notEqual(listKey(controls()), listKey(controls({ runType: 'session' })))
  assert.equal(listKey(controls({ search: 'x' })), listKey(controls({ search: ' x ' })), 'spaces around a search do not count')
  // Custom days only count under "custom".
  assert.equal(listKey(controls({ from: '2026-01-01' })), listKey(controls()))
  assert.notEqual(listKey(controls({ bucket: 'custom', from: '2026-01-01' })), listKey(controls({ bucket: 'custom' })))
})
