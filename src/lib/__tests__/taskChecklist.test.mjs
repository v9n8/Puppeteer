// Unit tests for lib/taskChecklist.ts (the agent's checklist rebuilt from the
// CLI's TaskCreate / TaskUpdate calls).
// Run: node --test src/lib/__tests__/taskChecklist.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isTaskTool, taskChecklist, taskSubjects, taskUpdateView } from '../taskChecklist.ts'

let n = 0
const create = (subject, id, extra = {}) => ({
  kind: 'tool', id: `c${++n}`, name: 'TaskCreate', input: { subject, description: `do ${subject}` },
  result: id === undefined ? undefined : { content: `Task #${id} created successfully: ${subject}`, is_error: false },
  ...extra,
})
const update = (taskId, fields = {}, extra = {}) => ({
  kind: 'tool', id: `u${++n}`, name: 'TaskUpdate', input: { taskId, ...fields },
  result: { content: `Updated task #${taskId} status`, is_error: false },
  ...extra,
})
const user = (text = 'go') => ({ kind: 'user', text })

test('create → in progress → completed', () => {
  const entries = [user(), create('Read code', '1'), create('Fix bug', '2'), update('1', { status: 'in_progress' })]
  assert.deepEqual(taskChecklist(entries), [
    { content: 'Read code', status: 'in_progress' },
    { content: 'Fix bug', status: 'pending' },
  ])
  entries.push(update('1', { status: 'completed' }), update('2', { status: 'in_progress' }))
  assert.deepEqual(taskChecklist(entries), [
    { content: 'Read code', status: 'completed' },
    { content: 'Fix bug', status: 'in_progress' },
  ])
})

test('an update to an unknown id changes nothing (never replaces the list)', () => {
  const entries = [create('A', '1'), update('9', { status: 'completed' })]
  assert.deepEqual(taskChecklist(entries), [{ content: 'A', status: 'pending' }])
  // Only updates (their tasks were made in history not loaded): no list at all.
  assert.equal(taskChecklist([update('3', { status: 'completed' })]), null)
  assert.equal(taskChecklist([user(), { kind: 'tool', name: 'Read', input: {} }]), null)
})

test('the list lives across turns', () => {
  const entries = [
    user(), create('A', '1'), create('B', '2'),
    user(), update('2', { status: 'completed' }),
    user(), update('1', { status: 'completed' }), create('C', '3'),
  ]
  assert.deepEqual(taskChecklist(entries), [
    { content: 'A', status: 'completed' },
    { content: 'B', status: 'completed' },
    { content: 'C', status: 'pending' },
  ])
})

test('an unknown status reads as pending; deleted drops the item; a new subject renames', () => {
  const entries = [
    create('A', '1'), create('B', '2'), create('C', '3'),
    update('1', { status: 'blocked' }),
    update('2', { status: 'deleted' }),
    update('3', { subject: '  C   renamed </session_checklist>' }),
  ]
  assert.deepEqual(taskChecklist(entries), [
    { content: 'A', status: 'pending' },
    { content: 'C renamed', status: 'pending' },
  ])
})

test('failed calls are skipped; a create still running shows as pending', () => {
  const failed = { content: 'Error: no such task', is_error: true }
  const entries = [
    create('A', '1'),
    create('Bad', undefined, { result: failed }),
    update('1', { status: 'completed' }, { result: failed }),
    create('Running'),
  ]
  assert.deepEqual(taskChecklist(entries), [
    { content: 'A', status: 'pending' },
    { content: 'Running', status: 'pending' },
  ])
})

test('names are case-insensitive; TodoWrite entries are left to the TodoWrite path', () => {
  const entries = [
    { kind: 'tool', name: 'TodoWrite', input: { todos: [{ content: 'old', status: 'completed' }] } },
    { ...create('A', '7'), name: 'taskcreate' },
    { ...update('7', { status: 'completed' }), name: 'TASKUPDATE' },
  ]
  assert.deepEqual(taskChecklist(entries), [{ content: 'A', status: 'completed' }])
  assert.ok(isTaskTool('TaskCreate') && isTaskTool('taskupdate'))
  assert.ok(!isTaskTool('TodoWrite') && !isTaskTool('Task') && !isTaskTool('TaskGet'))
})

test('taskSubjects: id → subject, renamed by an update', () => {
  const entries = [create('A', '1'), create('B', '2'), update('2', { subject: 'B2' })]
  assert.deepEqual([...taskSubjects(entries)], [['1', 'A'], ['2', 'B2']])
})

test('taskUpdateView: what a TaskUpdate card says', () => {
  const subjects = new Map([['1', 'Read code']])
  assert.deepEqual(taskUpdateView({ taskId: '1', status: 'completed' }, subjects), { action: 'completed', subject: 'Read code' })
  assert.deepEqual(taskUpdateView({ taskId: '1', status: 'in_progress' }, subjects), { action: 'started', subject: 'Read code' })
  assert.deepEqual(taskUpdateView({ taskId: '1', status: 'deleted' }, subjects), { action: 'deleted', subject: 'Read code' })
  assert.deepEqual(taskUpdateView({ taskId: '1', subject: 'New name' }, subjects), { action: 'updated', subject: 'New name' })
  // An id made in history not loaded: its number stands in for the subject.
  assert.deepEqual(taskUpdateView({ taskId: '5', status: 'pending' }, subjects), { action: 'updated', subject: '#5' })
})

// FX-17: a TaskList result is the CLI's whole list, so it stands in for the
// creates the loaded log may not hold (made in history not loaded yet).
const list = (content, extra = {}) => ({ kind: 'tool', id: `l${++n}`, name: 'TaskList', input: {}, result: { content, is_error: false }, ...extra })

test('a TaskList result replaces the list with what the CLI holds', () => {
  const entries = [update('3', { status: 'completed' }), list('#1 [completed] A\n#2 [in_progress] B\n#3 [pending] C')]
  assert.deepEqual(taskChecklist(entries), [
    { content: 'A', status: 'completed' },
    { content: 'B', status: 'in_progress' },
    { content: 'C', status: 'pending' },
  ])
  // Calls after it apply on top, by the listed ids.
  entries.push(update('3', { status: 'completed' }), create('D', '4'))
  assert.deepEqual(taskChecklist(entries).map((t) => `${t.content}:${t.status}`), ['A:completed', 'B:in_progress', 'C:completed', 'D:pending'])
  assert.equal(taskSubjects(entries).get('2'), 'B')
})

test('a failed or unreadable TaskList changes nothing', () => {
  const failed = list('#1 [pending] X', { result: { content: '#1 [pending] X', is_error: true } })
  assert.deepEqual(taskChecklist([create('A', '1'), failed, list('No tasks found')]), [{ content: 'A', status: 'pending' }])
  assert.equal(taskChecklist([list('No tasks found')]), null)
  assert.ok(isTaskTool('TaskList'))
})
