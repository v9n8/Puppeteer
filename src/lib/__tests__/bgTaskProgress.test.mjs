// Unit tests for lib/bgTaskProgress.ts: the latest `task_progress` of each
// background task, found by its `task_id` in the stream entries (CA-28).
// Run: node --test src/lib/__tests__/bgTaskProgress.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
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
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')
const { progressByTaskId } = await import('../bgTaskProgress.ts')

const agentCall = (id, description) => ({
  type: 'assistant',
  message: { content: [{ type: 'tool_use', id, name: 'Agent', input: { description, run_in_background: true } }] },
})
// The shape of a real `task_progress` line (run log), trimmed.
const progress = (taskId, toolUseId, toolUses, lastTool) => ({
  type: 'system',
  subtype: 'task_progress',
  task_id: taskId,
  tool_use_id: toolUseId,
  description: `Running ${lastTool}`,
  usage: { total_tokens: 19084, tool_uses: toolUses, duration_ms: 2083 },
  last_tool_name: lastTool,
})

function run(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state.entries
}

test('each task gets the latest progress of the call that started it', () => {
  const entries = run([
    agentCall('toolu_a', 'sweep hints'),
    agentCall('toolu_b', 'sweep widths'),
    progress('task-a', 'toolu_a', 1, 'Bash'),
    progress('task-b', 'toolu_b', 1, 'Read'),
    progress('task-a', 'toolu_a', 12, 'Grep'),
  ])
  const got = progressByTaskId(entries)
  assert.deepEqual([...got.keys()].sort(), ['task-a', 'task-b'])
  assert.equal(got.get('task-a').toolUses, 12)
  assert.equal(got.get('task-a').lastTool, 'Grep')
  assert.equal(got.get('task-b').lastTool, 'Read')
})

test('a task_notification keeps the task id the progress gave', () => {
  const entries = run([
    agentCall('toolu_a', 'sweep hints'),
    progress('task-a', 'toolu_a', 3, 'Bash'),
    { type: 'system', subtype: 'task_notification', tool_use_id: 'toolu_a', status: 'completed', summary: 'done' },
  ])
  const task = progressByTaskId(entries).get('task-a')
  assert.equal(task.done, true)
  assert.equal(task.toolUses, 3)
})

test('no progress, or progress without a task id, maps nothing', () => {
  assert.equal(progressByTaskId([]).size, 0)
  assert.equal(progressByTaskId(run([agentCall('toolu_a', 'x')])).size, 0)
  const { task_id: _, ...noId } = progress('task-a', 'toolu_a', 1, 'Bash')
  assert.equal(progressByTaskId(run([agentCall('toolu_a', 'x'), noId])).size, 0)
})
