// Unit tests for lib/taskOutputBuffer.ts (live Bash output, TR-15).
// Run: node --test src/lib/__tests__/taskOutputBuffer.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  MAX_CHARS, MAX_LINES, SKIPPED_MARK,
  allLines, appendChunk, applyChunk, applyRunEvent, createTaskOutputState, emptyBuffer, lastLines, readTaskOutput,
} from '../taskOutputBuffer.ts'

const feed = (...parts) => parts.reduce((b, [text, skipped]) => appendChunk(b, text, skipped), emptyBuffer())

test('a line cut between two parts is joined', () => {
  assert.deepEqual(allLines(feed(['line 1\nli'], ['ne 2\nli'])), ['line 1', 'line 2', 'li'])
  assert.deepEqual(allLines(feed(['a\r'], ['\nb\n'])), ['a', 'b'], 'a \\r\\n cut between parts is one newline')
})

test('a carriage return overwrites the line, as a terminal shows it', () => {
  assert.deepEqual(allLines(feed(['10%\r20%\r'], ['30%'])), ['30%'])
  assert.deepEqual(allLines(feed(['prog\rline 2\n'])), ['line 2'])
  assert.deepEqual(allLines(feed(['50%\r'])), ['50%'], 'the last progress stays until overwritten')
  assert.equal(feed(['x\r'.repeat(10_000)]).partial, 'x\r', 'progress does not pile up')
})

test('skipped output leaves a mark', () => {
  const b = feed(['a\nhalf'], ['tail\n', true])
  assert.deepEqual(allLines(b), ['a', 'half', SKIPPED_MARK, 'tail'])
})

test('the buffer keeps at most 2,000 lines and 256 KB, the newest', () => {
  const many = feed([Array.from({ length: 2500 }, (_, i) => `l${i}`).join('\n') + '\n'])
  assert.equal(many.lines.length, MAX_LINES)
  assert.equal(many.lines.at(-1), 'l2499')
  const big = feed(['x'.repeat(1000) + '\n'], ['y'.repeat(MAX_CHARS - 10) + '\n'])
  assert.deepEqual(big.lines.map((l) => l[0]), ['y'])
  assert.ok(feed(['z'.repeat(MAX_CHARS * 2)]).partial.length <= MAX_CHARS)
})

test('the compact view shows the last 20 lines', () => {
  const b = feed([Array.from({ length: 30 }, (_, i) => `n${i}`).join('\n')])
  assert.deepEqual(lastLines(b), Array.from({ length: 20 }, (_, i) => `n${i + 10}`))
  assert.deepEqual(lastLines(emptyBuffer()), [])
})

test('payload is read only when well formed', () => {
  assert.deepEqual(readTaskOutput({ task_id: 'b1', tool_use_id: 't1', text: 'x' }), { taskId: 'b1', toolUseId: 't1', text: 'x', skipped: false })
  assert.equal(readTaskOutput({ task_id: 'b1', tool_use_id: 't1', text: 'x', skipped: true }).skipped, true)
  for (const bad of [null, 'x', {}, { task_id: 'b1', tool_use_id: 't1' }, { task_id: 1, tool_use_id: 't1', text: 'x' }]) {
    assert.equal(readTaskOutput(bad), null)
  }
})

const started = (id, background = false) => ({ type: 'system', subtype: 'task_started', task_id: `b${id}`, tool_use_id: `t${id}`, task_type: 'local_bash', is_backgrounded: background })
const part = (id, text) => ({ task_id: `b${id}`, tool_use_id: `t${id}`, text })
const toolResult = (id) => ({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: `t${id}`, content: 'done' }] } })

test('foreground: its tool result removes the live block; a late part stays out', () => {
  const s = createTaskOutputState()
  applyRunEvent(s, started(1))
  applyChunk(s, part(1, '1\n2\n'))
  assert.deepEqual(allLines(s.buffers.get('t1')), ['1', '2'])
  applyRunEvent(s, toolResult(1))
  assert.equal(s.buffers.has('t1'), false)
  applyChunk(s, part(1, '3\n'))
  assert.equal(s.buffers.has('t1'), false)
})

test('foreground: the turn result removes it too', () => {
  const s = createTaskOutputState()
  applyRunEvent(s, started(1))
  applyChunk(s, part(1, 'x'))
  applyChunk(s, part(9, 'no start seen'))
  applyRunEvent(s, { type: 'result', subtype: 'success' })
  assert.equal(s.buffers.size, 0)
})

test('background: its tool result and the turn result keep the block; task_notification removes it', () => {
  const s = createTaskOutputState()
  applyRunEvent(s, started(2, true))
  applyChunk(s, part(2, 'a\n'))
  applyRunEvent(s, toolResult(2))
  applyRunEvent(s, { type: 'result', subtype: 'success' })
  applyChunk(s, part(2, 'b\n'))
  assert.deepEqual(allLines(s.buffers.get('t2')), ['a', 'b'])
  applyRunEvent(s, { type: 'system', subtype: 'task_notification', task_id: 'b2', status: 'completed' })
  assert.equal(s.buffers.has('t2'), false)
  applyChunk(s, part(2, 'c\n'))
  assert.equal(s.buffers.has('t2'), false)
})

test('agents and unrelated events change nothing', () => {
  const s = createTaskOutputState()
  applyRunEvent(s, { ...started(3), task_type: 'local_agent' })
  applyRunEvent(s, { type: 'stream_event' })
  applyRunEvent(s, null)
  assert.equal(s.tasks.size, 0)
  applyRunEvent(s, started(4))
  applyChunk(s, part(4, 'x'))
  applyRunEvent(s, toolResult(5))
  assert.equal(s.buffers.has('t4'), true)
})
