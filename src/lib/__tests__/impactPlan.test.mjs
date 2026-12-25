// The impact plan as the UI reads it (src-tauri/src/impact): the shared fixture
// pins the JSON shape and the fingerprint Rust writes; grouping, counting and the
// row cap stay pure here.
// Run: node --test src/lib/__tests__/impactPlan.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import {
  actionKey,
  capItems,
  groupByProject,
  isEmpty,
  isImpactChanged,
  parseAppliedPayload,
  summary,
} from '../impactPlan.ts'

const fixture = JSON.parse(readFileSync(new URL('./fixtures/impact-plan.json', import.meta.url), 'utf8'))

const item = (id, project_id = null, type = 'clear') => ({
  kind: 'run', id, label: id, project_id, action: { type }, detail_key: null, params: {},
})
const plan = (items) => ({ op: 'demo', target_label: 'T', items, blocked: false, fingerprint: 'f', restore_note: false })
const ids = (groups) => groups.map((g) => g.items.map((i) => i.id))

test('the shared fixture: one item per action, counted, grouped and keyed', () => {
  const types = fixture.items.map((i) => i.action.type)
  assert.deepEqual(new Set(types).size, 6)
  assert.deepEqual(summary(fixture), { total: 6, byAction: { move: 1, clear: 1, unbind: 1, pause: 1, refuse: 1, notice: 1 } })
  const names = { 'p-a': 'Project A' }
  const groups = groupByProject(fixture, (id) => names[id])
  assert.deepEqual(groups.map((g) => [g.projectId, g.name]), [[null, null], ['p-a', 'Project A'], ['p-b', null], ['p-c', null]])
  assert.deepEqual(ids(groups), [['default_account', 's-1'], ['p-a', 'r-1'], ['r-live'], ['m-1']])
  assert.deepEqual(fixture.items.map(actionKey), types.map((t) => `impact.action.${t}`))
})

test('the fixture fingerprint is the sorted item JSON hashed with SHA-256, as Rust computes it', () => {
  const lines = fixture.items.map((i) => JSON.stringify(i)).sort()
  assert.equal(createHash('sha256').update(lines.join('\n')).digest('hex'), fixture.fingerprint)
})

test('app-wide group first, projects by name case-insensitively, unnamed after named by id', () => {
  const p = plan([item('1', 'z'), item('2', 'b'), item('3'), item('4', 'a'), item('5', 'y'), item('6', 'b')])
  const names = { a: 'b project', b: 'A project' }
  const groups = groupByProject(p, (id) => names[id])
  assert.deepEqual(groups.map((g) => g.projectId), [null, 'b', 'a', 'y', 'z'])
  assert.deepEqual(ids(groups)[1], ['2', '6'])
})

test('no app-wide group when every item has a project; no resolver keeps groups unnamed by id', () => {
  const groups = groupByProject(plan([item('1', 'b'), item('2', 'a')]))
  assert.deepEqual(groups.map((g) => [g.projectId, g.name]), [['a', null], ['b', null]])
})

test('summary leaves out actions with no item; isEmpty', () => {
  assert.deepEqual(summary(plan([item('1'), item('2'), item('3', null, 'pause')])), { total: 3, byAction: { clear: 2, pause: 1 } })
  assert.deepEqual(summary(plan([])), { total: 0, byAction: {} })
  assert.equal(isEmpty(plan([])), true)
  assert.equal(isEmpty(plan([item('1')])), false)
})

test('capItems keeps the first rows in group order and counts the rest', () => {
  const many = plan([...Array.from({ length: 30 }, (_, i) => item(`a${i}`)), ...Array.from({ length: 30 }, (_, i) => item(`b${i}`, 'p'))])
  const capped = capItems(groupByProject(many), 50)
  assert.equal(capped.hidden, 10)
  assert.deepEqual(capped.groups.map((g) => g.items.length), [30, 20])
  assert.equal(capped.groups[1].items[19].id, 'b19')
  const few = capItems(groupByProject(plan([item('1'), item('2', 'p')])), 50)
  assert.equal(few.hidden, 0)
  assert.equal(few.groups.length, 2)
})

test('capItems drops a group that has no visible row left', () => {
  const capped = capItems(groupByProject(plan([item('1'), item('2'), item('3', 'p')])), 2)
  assert.deepEqual(ids(capped.groups), [['1', '2']])
  assert.equal(capped.hidden, 1)
})

test('parseAppliedPayload accepts the event shape only', () => {
  const ok = { op: 'delete_account', target_label: 'Work', count: 1, items: [item('1')] }
  assert.deepEqual(parseAppliedPayload(ok), ok)
  assert.equal(parseAppliedPayload({ ...ok, items: undefined }), null)
  assert.equal(parseAppliedPayload({ ...ok, count: '1' }), null)
  assert.equal(parseAppliedPayload({ ...ok, op: 1 }), null)
  assert.equal(parseAppliedPayload('x'), null)
  assert.equal(parseAppliedPayload(null), null)
})

test('isImpactChanged reads a rejected invoke string or an Error', () => {
  assert.equal(isImpactChanged('impact_changed: x'), true)
  assert.equal(isImpactChanged(new Error('impact_changed: x')), true)
  assert.equal(isImpactChanged('other: impact_changed:'), false)
  assert.equal(isImpactChanged(undefined), false)
})
