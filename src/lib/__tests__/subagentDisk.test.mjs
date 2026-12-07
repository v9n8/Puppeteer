// Unit tests for lib/subagentDisk.ts (UX-113): sub-agents read from disk —
// the whole run log's Agent calls for the ones outside the loaded entries,
// and one sub-agent's own transcript for its steps and final answer.
// Run: node --test src/lib/__tests__/subagentDisk.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { withDiskRows, transcriptSteps, transcriptAnswer } = await import('../subagentDisk.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')

const row = (key, extra = {}) => ({ key, type: 'Explore', description: key, state: 'done', background: false, steps: 0, ...extra })

test('agents only the whole log has join the list, with no card to jump to', () => {
  const loaded = [row('b', { card: 4 }), row('c', { card: 9, state: 'running' })]
  const disk = [row('a', { card: 1 }), row('b', { card: 7 }), row('old', { card: 0 })]
  const out = withDiskRows(loaded, disk)
  assert.deepEqual(out.map((r) => r.key), ['c', 'b', 'a', 'old'], 'running first, then loaded, then older ones')
  const a = out.find((r) => r.key === 'a')
  assert.equal(a.card, undefined)
  assert.equal(a.diskCard, 1)
  assert.equal(out.find((r) => r.key === 'b').card, 4, 'a loaded card wins')
})

test('a disk row takes the place of the bare background task of the same id', () => {
  const loaded = [row('task:t1', { state: 'running', background: true, taskId: 't1', startedAt: 5 })]
  const disk = [row('a', { card: 2, state: 'running', background: true, taskId: 't1', startedAt: 5 })]
  const out = withDiskRows(loaded, disk)
  assert.deepEqual(out.map((r) => r.key), ['a'])
})

// UX-118: the log was read as the turn began, before the Agent call was written; that read
// lists the call's live background task as a bare row next to the loaded card.
test('a disk row of a task a loaded card already shows is left out', () => {
  const loaded = [row('call', { card: 3, state: 'running', background: true, taskId: 't1', startedAt: 5 })]
  const disk = [row('task:t1', { state: 'running', background: true, taskId: 't1', startedAt: 5 })]
  const out = withDiskRows(loaded, disk)
  assert.deepEqual(out.map((r) => r.key), ['call'])
})

test('nothing on disk leaves the rows as they are', () => {
  const loaded = [row('x', { card: 0 })]
  assert.equal(withDiskRows(loaded, []), loaded)
})

test('a transcript gives the steps and the last text as the answer', () => {
  const records = [
    { type: 'user', message: { role: 'user', content: 'Find the bug' } },
    { type: 'assistant', message: { content: [{ type: 'thinking', thinking: 'Look at the parser' }] } },
    { type: 'assistant', message: { content: [{ type: 'tool_use', id: 'r1', name: 'Read', input: { file_path: 'a.ts' } }] } },
    { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'r1', content: 'code' }] } },
    { type: 'assistant', message: { content: [{ type: 'text', text: 'Checking one more file.' }] } },
    { type: 'assistant', message: { content: [{ type: 'text', text: '## Report\nThe bug is in a.ts' }] } },
  ].map((r) => JSON.stringify(r))
  const { entries } = parseStreamLogWindow(records)
  const steps = transcriptSteps(entries)
  assert.deepEqual(steps.map((i) => entries[i].kind), ['thinking', 'tool', 'text', 'text'])
  assert.equal(entries[steps[1]].result?.content, 'code')
  assert.equal(transcriptAnswer(entries), '## Report\nThe bug is in a.ts')
  assert.equal(transcriptAnswer([]), '')
})

test('the whole log is read again only while a row only it has is running', async () => {
  const { diskRowsRunning } = await import('../subagentDisk.ts')
  assert.equal(diskRowsRunning([row('a', { card: 1, state: 'running' })]), false, 'a loaded row gets its own progress')
  assert.equal(diskRowsRunning([row('b', { diskCard: 2, state: 'done' })]), false)
  assert.equal(diskRowsRunning([row('c', { diskCard: 3, state: 'running' })]), true)
  assert.equal(diskRowsRunning([row('d', { diskCard: 4, state: 'stale' })]), true)
})
