// Unit tests for lib/taskToolCard.ts (which task-tool calls get a card in the
// run log, and what a TaskList result lists).
// Run: node --test src/lib/__tests__/taskToolCard.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isTaskCardTool, parseTaskList } from '../taskToolCard.ts'

test('isTaskCardTool: the four task tools, any case; nothing else', () => {
  for (const name of ['TaskCreate', 'TaskUpdate', 'TaskList', 'taskget']) assert.ok(isTaskCardTool(name), name)
  for (const name of ['Task', 'TaskStop', 'TodoWrite', '', undefined]) assert.ok(!isTaskCardTool(name), String(name))
})

test('parseTaskList: one row per "#id [status] subject" line, as the CLI writes it', () => {
  // The text of a real TaskList result (claude-opus-5-5, bundled CLI).
  const text = '#1 [completed] Add function A\n#2 [in_progress] Add function B\n#3 [pending] Run tests'
  assert.deepEqual(parseTaskList(text), [
    { id: '1', status: 'completed', subject: 'Add function A' },
    { id: '2', status: 'in_progress', subject: 'Add function B' },
    { id: '3', status: 'pending', subject: 'Run tests' },
  ])
})

test('parseTaskList: other lines are skipped, an unknown status reads as pending', () => {
  assert.deepEqual(parseTaskList('Tasks:\r\n#7 [blocked]   Wait  for CI \n\nnote'), [
    { id: '7', status: 'pending', subject: 'Wait for CI' },
  ])
  assert.deepEqual(parseTaskList('No tasks found'), [])
  assert.deepEqual(parseTaskList(''), [])
})
